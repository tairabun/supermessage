//! The loop over a message-store imported from a synthetic `chat.db`, with the reader's model
//! standing in as scripted Chat Completions streams.

use std::{
    collections::VecDeque,
    io::Cursor,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, Sender, bounded};
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use sm_contacts::{Contacts, fake::FakeContacts};
use sm_imessage_db::fixture::{self, guid};
use sm_infra::{Db, Paths};
use sm_message_store::{HistoryProgress, ImportCommand, MessageStore};
use sm_model_api::{Backend, ModelApi, ModelError, Response};
use sm_search::Search;
use sm_source::Source;
use tempfile::TempDir;

use crate::{
    Assistant, AssistantError, AssistantEvent, Chat, KeyStore, ModelSettings, RunState,
    domain::SUMMARIZE_AT_TOKENS,
    items::{Item, ToolFailure, ToolInput, ToolOutput},
    tools,
};

/// The reader's model: each request answers with the next scripted response.
#[derive(Default)]
struct Model {
    /// A status and its body, one per request.
    responses: Mutex<VecDeque<(u16, String)>>,
    /// Every request: its URL, its key, and its body.
    requests: Mutex<Vec<(String, String, Value)>>,
    /// When set, a request waits here before it is answered.
    gate: Mutex<Option<Receiver<()>>>,
}

struct Shared(Arc<Model>);

impl Backend for Shared {
    fn post(&self, url: &str, api_key: &str, body: String) -> Result<Response, ModelError> {
        self.0.requests.lock().unwrap().push((
            url.into(),
            api_key.into(),
            serde_json::from_str(&body).unwrap(),
        ));
        if let Some(gate) = self.0.gate.lock().unwrap().as_ref() {
            gate.recv().unwrap();
        }
        let (status, body) = self
            .0
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("a scripted response");
        Ok(Response {
            status,
            body: Box::new(Cursor::new(body)),
        })
    }
}

/// The key, kept in memory.
#[derive(Clone, Default)]
struct Keys(Arc<Mutex<Option<String>>>);

impl KeyStore for Keys {
    fn load(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
    fn save(&self, key: &str) -> bool {
        *self.0.lock().unwrap() = Some(key.into());
        true
    }
    fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }
}

/// One completion as server-sent events, ending in `[DONE]` when it is whole.
fn stream(chunks: &[Value], done: bool) -> (u16, String) {
    let mut body: String = chunks
        .iter()
        .map(|chunk| format!("data: {chunk}\n\n"))
        .collect();
    if done {
        body.push_str("data: [DONE]\n\n");
    }
    (200, body)
}

fn text(delta: &str) -> Value {
    json!({ "choices": [{ "index": 0, "delta": { "content": delta } }] })
}

fn call(id: &str, name: &str, arguments: Value) -> Value {
    json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [
        { "index": 0, "id": id, "type": "function", "function": { "name": name, "arguments": arguments.to_string() } },
    ] } }] })
}

fn finish(reason: &str) -> Value {
    json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": reason }] })
}

fn usage(tokens: u64) -> Value {
    json!({ "choices": [], "usage": { "prompt_tokens": tokens, "completion_tokens": 0 } })
}

/// A whole answer of this text.
fn answer(text_: &str) -> (u16, String) {
    stream(&[text(text_), finish("stop")], true)
}

fn search() -> Value {
    call(
        "c1",
        "search_messages",
        json!({ "query": "message", "newest_first": false, "limit": 5 }),
    )
}

struct Harness {
    _home: TempDir,
    _messages: TempDir,
    db: Db,
    search: Search,
    store: MessageStore,
    model: Arc<Model>,
    keys: Keys,
    _import: sm_infra::Worker<ImportCommand>,
    assistant: Assistant,
    events: Receiver<AssistantEvent>,
    _worker: sm_infra::Worker<()>,
}

impl Harness {
    /// `count` received messages, "message 1" on, imported, and a model chosen.
    fn new(count: i64) -> Harness {
        let harness = Harness::unconfigured(count);
        harness
            .assistant
            .set_model("https://models.test/v1", "a-model", Some("key"))
            .unwrap();
        harness
    }

    /// As [`Harness::new`], with no model chosen.
    fn unconfigured(count: i64) -> Harness {
        let messages = tempfile::tempdir().unwrap();
        let chat = fixture::create(&messages.path().join("chat.db"));
        for rowid in 1..=count {
            fixture::message(&chat, rowid, &guid(rowid));
        }
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::resolve_in(home.path(), "app.test").unwrap();
        let db = Db::open(&paths).unwrap();
        let search = Search::new(db.clone());
        let store = MessageStore::new(
            db.clone(),
            Source::open(messages.path().join("chat.db")),
            search.clone(),
            Contacts::new(FakeContacts::default()),
        );
        let model = Arc::new(Model::default());
        let keys = Keys::default();
        let assistant = Assistant::with_keys(
            db.clone(),
            search.clone(),
            store.clone(),
            ModelApi::new(Shared(model.clone())),
            keys.clone(),
        );
        let events = assistant.events();
        let worker = assistant.start();
        let import = store.start();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !matches!(
            store.coverage().map(|c| c.history),
            Ok(HistoryProgress::Complete { .. })
        ) {
            assert!(Instant::now() < deadline, "import timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
        Harness {
            _home: home,
            _messages: messages,
            db,
            search,
            store,
            model,
            keys,
            _import: import,
            assistant,
            events,
            _worker: worker,
        }
    }

    fn script(&self, responses: Vec<(u16, String)>) {
        self.model.responses.lock().unwrap().extend(responses);
    }

    /// Makes each request wait until the returned sender is sent to or dropped.
    fn gate(&self) -> Sender<()> {
        let (open, gate) = bounded(0);
        *self.model.gate.lock().unwrap() = Some(gate);
        open
    }

    fn chat(&self) -> Chat {
        self.assistant.chat(None, 200).unwrap()
    }

    /// Waits for the run in progress to end, and returns the chat and every delta it emitted.
    fn settle(&self) -> (Chat, Vec<String>) {
        let mut deltas = Vec::new();
        loop {
            match self
                .events
                .recv_timeout(Duration::from_secs(10))
                .expect("the run ends")
            {
                AssistantEvent::Delta { text } => deltas.push(text),
                AssistantEvent::ModelChanged => {}
                AssistantEvent::Changed => {
                    let chat = self.chat();
                    if chat.state != RunState::Running {
                        return (chat, deltas);
                    }
                }
            }
        }
    }

    fn items(&self) -> Vec<Item> {
        self.chat()
            .items
            .into_iter()
            .map(|item| item.item)
            .collect()
    }

    /// The body of the request with this index.
    fn request(&self, request: usize) -> Value {
        self.model.requests.lock().unwrap()[request].2.clone()
    }

    /// The messages of the request with this index, less the system prompt.
    fn sent(&self, request: usize) -> Value {
        let messages = self.request(request)["messages"].clone();
        assert_eq!(messages[0]["role"], "system");
        Value::Array(messages.as_array().unwrap()[1..].to_vec())
    }

    fn run(&self, input: ToolInput) -> ToolOutput {
        tools::run(&input, &self.search, &self.store, &TimeZone::UTC)
    }
}

#[test]
fn nothing_is_requested_without_the_readers_message() {
    let harness = Harness::new(1);
    assert!(matches!(
        harness.assistant.ask("  ".into()),
        Err(AssistantError::InvalidArgument)
    ));
    assert!(matches!(
        harness.assistant.retry(),
        Err(AssistantError::InvalidArgument)
    ));
    assert!(harness.model.requests.lock().unwrap().is_empty());
    assert_eq!(harness.items(), []);
}

#[test]
fn without_a_model_a_question_waits_for_one_and_nothing_is_sent() {
    let harness = Harness::unconfigured(1);
    assert_eq!(harness.assistant.model().unwrap(), None);
    harness.assistant.ask("What does it say?".into()).unwrap();
    assert_eq!(
        harness.settle().0.state,
        RunState::Unfinished {
            code: Some("assistant.not_configured".into())
        }
    );
    assert!(harness.model.requests.lock().unwrap().is_empty());

    harness
        .assistant
        .set_model(
            "https://openrouter.ai/api/v1/",
            " openai/gpt-4.1 ",
            Some("sk-or"),
        )
        .unwrap();
    assert_eq!(
        harness.assistant.model().unwrap(),
        Some(ModelSettings {
            base_url: "https://openrouter.ai/api/v1".into(),
            model: "openai/gpt-4.1".into(),
            has_key: true
        })
    );
    harness.script(vec![answer("It says message 1.")]);
    harness.assistant.retry().unwrap();
    assert_eq!(harness.settle().0.state, RunState::Idle);
    let (url, key, body) = harness.model.requests.lock().unwrap()[0].clone();
    assert_eq!(
        (url.as_str(), key.as_str(), &body["model"]),
        (
            "https://openrouter.ai/api/v1/chat/completions",
            "sk-or",
            &json!("openai/gpt-4.1")
        )
    );
}

#[test]
fn a_model_is_https_with_a_key_and_the_key_stays_in_the_keychain() {
    let harness = Harness::unconfigured(1);
    for (url, model, key) in [
        ("http://models.example.com/v1", "a-model", Some("key")),
        ("http://localhost:11434/v1", "a-model", Some("key")),
        ("not a url", "a-model", Some("key")),
        ("https://models.test/v1", "  ", Some("key")),
        // A model needs a key, and there is none stored yet.
        ("https://models.test/v1", "a-model", None),
        ("https://models.test/v1", "a-model", Some("  ")),
    ] {
        assert!(matches!(
            harness.assistant.set_model(url, model, key),
            Err(AssistantError::InvalidArgument)
        ));
    }
    assert_eq!(harness.assistant.model().unwrap(), None);
    assert_eq!(harness.keys.load(), None, "nothing is kept of a refusal");

    harness
        .assistant
        .set_model("https://models.test/v1", "a-model", Some(" secret "))
        .unwrap();
    assert_eq!(harness.keys.load().as_deref(), Some("secret"));
    // Choosing another model keeps the key unless another is given.
    harness
        .assistant
        .set_model("https://models.test/v1", "another-model", None)
        .unwrap();
    let settings = harness.assistant.model().unwrap().unwrap();
    assert_eq!(
        (settings.model.as_str(), settings.has_key),
        ("another-model", true)
    );
    harness.script(vec![answer("Hi.")]);
    harness.assistant.ask("Hello".into()).unwrap();
    harness.settle();
    assert_eq!(harness.model.requests.lock().unwrap()[0].1, "secret");

    // As Delete Local Data does: with no key, nothing more is sent.
    harness.assistant.forget_api_key();
    assert_eq!(
        (
            harness.keys.load(),
            harness.assistant.model().unwrap().unwrap().has_key
        ),
        (None, false)
    );
    harness.assistant.ask("Hello again".into()).unwrap();
    assert_eq!(
        harness.settle().0.state,
        RunState::Unfinished {
            code: Some("assistant.not_configured".into())
        }
    );
    assert_eq!(harness.model.requests.lock().unwrap().len(), 1);
}

#[test]
fn a_question_runs_tools_until_the_model_ends() {
    let harness = Harness::new(3);
    harness.script(vec![
        stream(
            &[text("Look"), text("ing."), search(), finish("tool_calls")],
            true,
        ),
        answer("It says message 3 [m3]."),
    ]);
    harness.assistant.ask(" What does it say? ".into()).unwrap();
    let (chat, deltas) = harness.settle();
    assert_eq!(chat.state, RunState::Idle);
    assert_eq!(deltas, ["Look", "Looking.", "It says message 3 [m3]."]);

    let items = harness.items();
    assert!(matches!(&items[0], Item::User { text } if text == "What does it say?"));
    assert!(
        matches!(&items[1], Item::Assistant { text, calls } if text == "Looking." && calls.len() == 1)
    );
    let Item::Results { results } = &items[2] else {
        panic!("the step's results follow it")
    };
    let ToolOutput::Hits { hits, total } = &results[0].output else {
        panic!("a search returns hits")
    };
    assert_eq!((results[0].call.as_str(), *total, hits.len()), ("c1", 3, 3));
    assert!(
        matches!(&items[3], Item::Assistant { text, calls } if text == "It says message 3 [m3]." && calls.is_empty())
    );
    assert_eq!(items.len(), 4);
}

#[test]
fn a_request_holds_exactly_the_stored_items_and_the_tools() {
    let harness = Harness::new(3);
    harness.script(vec![
        stream(&[search(), finish("tool_calls")], true),
        answer("Done."),
    ]);
    harness.assistant.ask("What does it say?".into()).unwrap();
    harness.settle();
    let items = harness.items();
    let Item::Results { results } = &items[2] else {
        panic!("the step's results follow it")
    };
    assert_eq!(
        harness.sent(0),
        json!([{ "role": "user", "content": "What does it say?" }])
    );
    assert_eq!(
        harness.sent(1),
        json!([
            { "role": "user", "content": "What does it say?" },
            { "role": "assistant", "content": null, "tool_calls": [{ "id": "c1", "type": "function", "function": {
                "name": "search_messages",
                "arguments": json!({ "query": "message", "newest_first": false, "limit": 5 }).to_string(),
            } }] },
            { "role": "tool", "tool_call_id": "c1", "content": serde_json::to_string(&results[0].output).unwrap() },
        ])
    );
    let request = harness.request(0);
    assert_eq!(request["model"], "a-model");
    let tools: Vec<&str> = request["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        [
            "search_messages",
            "list_conversations",
            "read_conversation",
            "read_around"
        ]
    );
    // Each tool's input is its generated schema less its tag, with what each field is for.
    assert_eq!(
        request["tools"][0]["function"]["parameters"]["required"],
        json!(["query", "newest_first", "limit"])
    );
    let query = &request["tools"][0]["function"]["parameters"]["properties"]["query"];
    assert!(query["description"].as_str().unwrap().contains("from:Name"));
    assert!(
        !request["tools"].to_string().contains("\"format\""),
        "no server is given a format it may refuse"
    );
}

#[test]
fn a_models_thinking_is_never_part_of_its_answer() {
    let harness = Harness::new(1);
    harness.script(vec![stream(
        &[
            text("<think>The reader wants"),
            text(" a greeting.</think>"),
            text("\n\nHello."),
            finish("stop"),
        ],
        true,
    )]);
    harness.assistant.ask("Hi".into()).unwrap();
    let (_, deltas) = harness.settle();
    assert_eq!(deltas, ["Hello."]);
    assert!(
        matches!(harness.items().as_slice(), [_, Item::Assistant { text, .. }] if text == "Hello.")
    );
}

#[test]
fn a_stopped_step_leaves_the_chat_as_it_was() {
    let harness = Harness::new(1);
    harness.script(vec![answer("Half an ans"), answer("A whole answer.")]);
    let open = harness.gate();
    harness.assistant.ask("Tell me".into()).unwrap();
    assert!(matches!(
        harness.assistant.ask("And again".into()),
        Err(AssistantError::Busy)
    ));
    harness.assistant.stop();
    open.send(()).unwrap();
    let (chat, deltas) = harness.settle();
    assert_eq!(
        (chat.state, deltas),
        (RunState::Unfinished { code: None }, vec![])
    );
    assert!(matches!(harness.items().as_slice(), [Item::User { .. }]));

    drop(open);
    *harness.model.gate.lock().unwrap() = None;
    harness.assistant.retry().unwrap();
    assert_eq!(harness.settle().0.state, RunState::Idle);
    assert!(
        matches!(harness.items().as_slice(), [Item::User { .. }, Item::Assistant { text, .. }] if text == "A whole answer.")
    );
}

#[test]
fn a_long_context_is_summarized_before_the_next_step() {
    let harness = Harness::new(1);
    harness.script(vec![
        stream(
            &[
                text("An answer."),
                finish("stop"),
                usage(SUMMARIZE_AT_TOKENS),
            ],
            true,
        ),
        answer("The reader asked; I answered."),
        answer("Another."),
    ]);
    harness.assistant.ask("First".into()).unwrap();
    let (chat, deltas) = harness.settle();
    // The summary is not shown as an answer being written, and the turn it follows is answered.
    assert_eq!(
        (chat.state, deltas),
        (RunState::Idle, vec!["An answer.".to_owned()])
    );
    assert!(
        matches!(harness.items().as_slice(), [Item::User { .. }, Item::Assistant { .. }, Item::Summary { text }] if text == "The reader asked; I answered.")
    );
    // The summary is asked of the chat as text, with no tools to call.
    let summarize = harness.request(1);
    assert_eq!(summarize.get("tools"), None);
    assert!(
        summarize["messages"][0]["content"]
            .as_str()
            .unwrap()
            .starts_with("Summarize")
    );
    // Each item as it is stored.
    let chat = concat!(
        r#"{"type":"user","text":"First"}"#,
        "\n",
        r#"{"type":"assistant","text":"An answer.","calls":[]}"#
    );
    assert_eq!(
        harness.sent(1),
        json!([{ "role": "user", "content": chat }])
    );

    harness.assistant.ask("Second".into()).unwrap();
    harness.settle();
    assert_eq!(
        harness.sent(2),
        json!([
            { "role": "user", "content": "Summary of the conversation so far:\nThe reader asked; I answered." },
            { "role": "user", "content": "Second" },
        ])
    );
}

#[test]
fn a_server_that_counts_no_tokens_is_summarized_by_the_length_of_the_chat() {
    let harness = Harness::new(1);
    let long = "word ".repeat(SUMMARIZE_AT_TOKENS as usize);
    harness.script(vec![answer(&long), answer("A summary.")]);
    harness.assistant.ask("Tell me everything".into()).unwrap();
    harness.settle();
    assert!(matches!(harness.items().last(), Some(Item::Summary { text }) if text == "A summary."));
}

#[test]
fn items_from_an_earlier_generation_are_not_sent() {
    let harness = Harness::new(1);
    harness.script(vec![answer("Old [m1]."), answer("New.")]);
    harness.assistant.ask("Before".into()).unwrap();
    harness.settle();
    // As after a replaced chat.db: what was stored belongs to a generation that is gone.
    harness
        .db
        .write(|tx| {
            Ok::<_, sm_infra::InfraError>(
                tx.execute("UPDATE assistant_item SET generation = -1", [])
                    .map(|_| ())?,
            )
        })
        .unwrap();
    let chat = harness.chat();
    assert_eq!(
        (
            chat.state,
            chat.items.iter().map(|item| item.stale).collect::<Vec<_>>()
        ),
        (RunState::Idle, vec![true, true])
    );

    harness.assistant.ask("After".into()).unwrap();
    harness.settle();
    assert_eq!(
        harness.sent(1),
        json!([{ "role": "user", "content": "After" }])
    );
    assert_eq!(
        harness
            .chat()
            .items
            .iter()
            .map(|item| item.stale)
            .collect::<Vec<_>>(),
        [true, true, false, false]
    );
}

#[test]
fn a_failed_run_says_why_and_can_be_retried() {
    let harness = Harness::new(1);
    harness.script(vec![
        (429, r#"{"error":{"message":"slow down"}}"#.into()),
        (401, r#"{"error":{"message":"bad key"}}"#.into()),
        (404, r#"{"error":{"message":"no such model"}}"#.into()),
        stream(&[json!({ "error": { "message": "overloaded" } })], true),
        stream(&[text("Half")], false),
        stream(
            &[
                call("c1", "send_message", json!({ "to": "Alex" })),
                finish("tool_calls"),
            ],
            true,
        ),
        stream(
            &[
                call("c1", "search_messages", json!({ "query": 5 })),
                finish("tool_calls"),
            ],
            true,
        ),
        answer("At last."),
    ]);
    harness.assistant.ask("Tell me".into()).unwrap();
    let code = |harness: &Harness| match harness.settle().0.state {
        RunState::Unfinished { code } => code,
        state => panic!("{state:?}"),
    };
    assert_eq!(code(&harness).as_deref(), Some("assistant.rate_limited"));
    for expected in [
        "assistant.unauthorized",
        "assistant.not_found",
        "assistant.model",
        "assistant.model",
        // A call of a tool that does not exist, or with an input that does not fit it.
        "assistant.model",
        "assistant.model",
    ] {
        harness.assistant.retry().unwrap();
        assert_eq!(code(&harness).as_deref(), Some(expected));
        assert!(matches!(harness.items().as_slice(), [Item::User { .. }]));
    }
    harness.assistant.retry().unwrap();
    assert_eq!(harness.settle().0.state, RunState::Idle);
    assert!(matches!(
        harness.assistant.retry(),
        Err(AssistantError::InvalidArgument)
    ));
}

#[test]
fn the_chat_pages_from_its_newest_items() {
    let harness = Harness::new(1);
    harness.script((0..3).map(|n| answer(&format!("Answer {n}."))).collect());
    for n in 0..3 {
        harness.assistant.ask(format!("Question {n}")).unwrap();
        harness.settle();
    }
    let newest = harness.assistant.chat(None, 4).unwrap();
    assert_eq!(newest.items.len(), 4);
    assert!(matches!(&newest.items[3].item, Item::Assistant { text, .. } if text == "Answer 2."));
    let older = harness.assistant.chat(newest.older, 4).unwrap();
    assert_eq!((older.items.len(), older.older), (2, None));
    assert!(matches!(&older.items[0].item, Item::User { text } if text == "Question 0"));
    assert!(matches!(
        harness.assistant.chat(None, 0),
        Err(AssistantError::InvalidArgument)
    ));
}

#[test]
fn each_tool_reads_through_its_owner_and_a_failure_is_its_output() {
    let harness = Harness::new(3);
    let ToolOutput::Conversations { conversations } =
        harness.run(ToolInput::ListConversations { limit: 10 })
    else {
        panic!()
    };
    let conversation = conversations[0].id;
    assert_eq!(
        (conversations.len(), conversations[0].members.len()),
        (1, 1)
    );
    assert!(
        conversations[0]
            .last_message_at
            .as_deref()
            .is_some_and(|at| at.starts_with("2025-11-13T02:13:23"))
    );

    let read = |from: &str, to: &str| {
        harness.run(ToolInput::ReadConversation {
            conversation,
            from: from.into(),
            to: to.into(),
        })
    };
    let ToolOutput::Messages { messages, more, .. } = read("2025-11-13", "2025-11-13") else {
        panic!()
    };
    assert_eq!((messages.len(), more), (3, false));
    assert_eq!(
        (messages[0].text.as_deref(), messages[0].sent_at.as_str()),
        (Some("message 1"), "2025-11-13T02:13:21+00:00")
    );
    assert_ne!(messages[0].from, "me");
    assert!(
        matches!(read("2025-11-14", "2025-11-20"), ToolOutput::Messages { messages, .. } if messages.is_empty())
    );
    assert!(matches!(
        read("yesterday", "2025-11-13"),
        ToolOutput::Failed {
            reason: ToolFailure::InvalidInput
        }
    ));

    let ToolOutput::Messages {
        messages: around, ..
    } = harness.run(ToolInput::ReadAround {
        message: messages[1].id,
        before: 1,
        after: 200,
    })
    else {
        panic!()
    };
    assert_eq!(
        around
            .iter()
            .map(|message| message.text.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["message 1", "message 2", "message 3"]
    );

    let search = |query: &str| {
        harness.run(ToolInput::SearchMessages {
            query: query.into(),
            newest_first: true,
            limit: 2,
        })
    };
    let ToolOutput::Hits { hits, total } = search("message") else {
        panic!()
    };
    assert_eq!((hits.len(), total, hits[0].message), (2, 3, messages[2].id));
    assert!(matches!(
        search("after:sometime"),
        ToolOutput::Failed {
            reason: ToolFailure::InvalidQuery
        }
    ));

    let missing = sm_ids::MessageId(9_999);
    assert!(matches!(
        harness.run(ToolInput::ReadAround {
            message: missing,
            before: 1,
            after: 1
        }),
        ToolOutput::Failed {
            reason: ToolFailure::NotFound
        }
    ));
    let nowhere = sm_ids::ConversationId(9_999);
    let unknown = ToolInput::ReadConversation {
        conversation: nowhere,
        from: "2025-11-13".into(),
        to: "2025-11-13".into(),
    };
    assert!(matches!(
        harness.run(unknown),
        ToolOutput::Failed {
            reason: ToolFailure::NotFound
        }
    ));
}

#[test]
fn a_range_over_the_limit_reports_more() {
    let harness = Harness::new(203);
    let ToolOutput::Conversations { conversations } =
        harness.run(ToolInput::ListConversations { limit: 1 })
    else {
        panic!()
    };
    let read = ToolInput::ReadConversation {
        conversation: conversations[0].id,
        from: "2025-11-13".into(),
        to: "2025-11-13".into(),
    };
    let ToolOutput::Messages { messages, more, .. } = harness.run(read) else {
        panic!()
    };
    assert_eq!((messages.len(), more), (200, true));
    assert_eq!(
        (messages[0].text.as_deref(), messages[199].text.as_deref()),
        (Some("message 4"), Some("message 203"))
    );
}
