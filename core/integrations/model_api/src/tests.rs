use std::sync::Mutex;

use serde_json::{Value, json};

use super::*;

/// Every request: its URL, its key, and its body.
type Sent = Arc<Mutex<Vec<(String, String, Value)>>>;

/// Answers every request with one status and body, and keeps what was sent.
struct Answers {
    status: u16,
    body: String,
    sent: Sent,
}

impl Backend for Answers {
    fn post(&self, url: &str, api_key: &str, body: String) -> Result<Response, ModelError> {
        self.sent.lock().unwrap().push((
            url.into(),
            api_key.into(),
            serde_json::from_str(&body).unwrap(),
        ));
        Ok(Response {
            status: self.status,
            body: Box::new(std::io::Cursor::new(self.body.clone().into_bytes())),
        })
    }
}

fn api(status: u16, body: &str) -> (ModelApi, Sent) {
    let sent = Sent::default();
    let backend = Answers {
        status,
        body: body.into(),
        sent: sent.clone(),
    };
    (ModelApi::new(backend), sent)
}

fn endpoint(base_url: &str) -> Endpoint {
    Endpoint {
        base_url: base_url.into(),
        model: "a-model".into(),
        api_key: "key".into(),
    }
}

/// Server-sent events, one `data:` line per chunk.
fn events(chunks: &[Value], done: bool) -> String {
    let mut body: String = chunks
        .iter()
        .map(|chunk| format!("data: {chunk}\n\n"))
        .collect();
    if done {
        body.push_str("data: [DONE]\n\n");
    }
    body
}

fn delta(delta: Value) -> Value {
    json!({ "choices": [{ "index": 0, "delta": delta, "finish_reason": null }] })
}

fn finish(reason: &str) -> Value {
    json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": reason }] })
}

fn complete(body: &str) -> Vec<Result<Event, ModelError>> {
    let (api, _) = api(200, body);
    api.complete(&endpoint("https://models.test/v1"), &[], &[])
        .unwrap()
        .collect()
}

#[test]
fn a_request_names_the_model_streams_and_carries_the_chat_and_tools() {
    let (api, sent) = api(200, &events(&[finish("stop")], true));
    let messages = [
        Message::System {
            content: "Be brief.".into(),
        },
        Message::User {
            content: "Hi".into(),
        },
        Message::Assistant {
            content: None,
            tool_calls: vec![Call {
                id: "c1".into(),
                name: "look".into(),
                arguments: r#"{"at":1}"#.into(),
            }],
        },
        Message::Tool {
            tool_call_id: "c1".into(),
            content: "found".into(),
        },
        Message::Assistant {
            content: Some("Done.".into()),
            tool_calls: vec![],
        },
    ];
    let tools = [Tool {
        name: "look".into(),
        description: "Looks.".into(),
        parameters: json!({ "type": "object" }),
    }];
    let _ = api
        .complete(&endpoint("https://models.test/v1/"), &messages, &tools)
        .unwrap()
        .count();
    let (url, key, body) = sent.lock().unwrap()[0].clone();
    assert_eq!(
        (url.as_str(), key.as_str()),
        ("https://models.test/v1/chat/completions", "key")
    );
    assert_eq!(
        body,
        json!({
            "model": "a-model",
            "stream": true,
            "stream_options": { "include_usage": true },
            "messages": [
                { "role": "system", "content": "Be brief." },
                { "role": "user", "content": "Hi" },
                { "role": "assistant", "content": null, "tool_calls": [
                    { "id": "c1", "type": "function", "function": { "name": "look", "arguments": "{\"at\":1}" } },
                ] },
                { "role": "tool", "tool_call_id": "c1", "content": "found" },
                { "role": "assistant", "content": "Done." },
            ],
            "tools": [{ "type": "function", "function": { "name": "look", "description": "Looks.", "parameters": { "type": "object" } } }],
        })
    );
}

#[test]
fn a_completion_is_its_text_then_its_calls_why_it_stopped_and_what_it_used() {
    let body = events(
        &[
            delta(json!({ "role": "assistant", "content": "" })),
            delta(json!({ "content": "Look", "reasoning_content": "thinking" })),
            delta(json!({ "content": "ing." })),
            delta(
                json!({ "tool_calls": [{ "index": 0, "id": "c1", "type": "function", "function": { "name": "search", "arguments": "" } }] }),
            ),
            delta(
                json!({ "tool_calls": [{ "index": 0, "function": { "arguments": "{\"q\":" } }] }),
            ),
            delta(json!({ "tool_calls": [{ "index": 0, "function": { "arguments": "\"x\"}" } }] })),
            delta(
                json!({ "tool_calls": [{ "index": 1, "id": "c2", "function": { "name": "list", "arguments": "{}" } }] }),
            ),
            finish("tool_calls"),
            json!({ "choices": [], "usage": { "prompt_tokens": 120, "completion_tokens": 30, "total_tokens": 150 } }),
        ],
        true,
    );
    assert_eq!(
        complete(&body),
        [
            Ok(Event::Text("Look".into())),
            Ok(Event::Text("ing.".into())),
            Ok(Event::Done {
                stop: Stop::Tools,
                calls: vec![
                    Call {
                        id: "c1".into(),
                        name: "search".into(),
                        arguments: r#"{"q":"x"}"#.into()
                    },
                    Call {
                        id: "c2".into(),
                        name: "list".into(),
                        arguments: "{}".into()
                    },
                ],
                usage: Some(Usage {
                    prompt: 120,
                    completion: 30
                }),
            }),
        ]
    );
}

#[test]
fn a_server_that_says_stop_after_a_call_or_gives_no_id_or_index_still_waits_for_its_result() {
    let body = events(
        &[
            delta(json!({ "tool_calls": [{ "function": { "name": "list", "arguments": "{}" } }] })),
            finish("stop"),
        ],
        false,
    );
    assert_eq!(
        complete(&body),
        [Ok(Event::Done {
            stop: Stop::Tools,
            calls: vec![Call {
                id: "call_0".into(),
                name: "list".into(),
                arguments: "{}".into()
            }],
            usage: None,
        })]
    );
}

#[test]
fn a_completion_cut_off_or_failed_part_way_says_so() {
    assert_eq!(
        complete(&events(
            &[delta(json!({ "content": "Half" })), finish("length")],
            true
        )),
        [
            Ok(Event::Text("Half".into())),
            Ok(Event::Done {
                stop: Stop::Length,
                calls: vec![],
                usage: None
            })
        ]
    );
    // The connection closed before the model said why it stopped.
    assert_eq!(
        complete(&events(&[delta(json!({ "content": "Half" }))], false)),
        [Ok(Event::Text("Half".into())), Err(ModelError::Malformed)]
    );
    assert_eq!(
        complete(&events(
            &[json!({ "error": { "message": "overloaded" } })],
            true
        )),
        [Err(ModelError::Malformed)]
    );
    assert_eq!(complete("<html>"), [Err(ModelError::Malformed)]);
}

#[test]
fn a_refusal_is_its_status() {
    let refused = |status| {
        let (api, _) = api(status, r#"{"error":{"message":"no"}}"#);
        api.complete(&endpoint("https://models.test/v1"), &[], &[])
            .err()
    };
    assert_eq!(refused(401), Some(ModelError::Unauthorized));
    assert_eq!(refused(403), Some(ModelError::Unauthorized));
    assert_eq!(refused(404), Some(ModelError::NotFound));
    assert_eq!(refused(429), Some(ModelError::RateLimited));
    assert_eq!(refused(500), Some(ModelError::Status(500)));
}

#[test]
fn only_https_is_an_endpoint() {
    for url in [
        "https://api.openai.com/v1",
        "https://openrouter.ai/api/v1/",
        "https://generativelanguage.googleapis.com/v1beta/openai",
    ] {
        assert!(base_url(url).is_ok(), "{url}");
    }
    for url in [
        "http://models.example.com/v1",
        "http://localhost:11434/v1",
        "http://127.0.0.1:1234/v1",
        "ftp://models.test",
        "https://user:pass@models.test/v1",
        "https://models.test/v1?key=1",
        "models.test/v1",
        "",
    ] {
        assert_eq!(base_url(url), Err(ModelError::InvalidEndpoint), "{url}");
    }
    assert_eq!(
        base_url(" https://api.openai.com/v1/ ").unwrap(),
        "https://api.openai.com/v1"
    );
    let (api, sent) = api(200, "");
    assert!(matches!(
        api.complete(&endpoint("http://models.example.com/v1"), &[], &[]),
        Err(ModelError::InvalidEndpoint)
    ));
    assert!(
        sent.lock().unwrap().is_empty(),
        "nothing is sent in the clear"
    );
}
