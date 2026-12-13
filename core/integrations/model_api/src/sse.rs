//! A streamed completion: server-sent events, each `data:` line one chunk of JSON, until `[DONE]`.

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Lines, Read},
};

use serde::Deserialize;

use crate::{Call, Event, ModelError, Stop, Usage};

#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    choices: Vec<Choice>,
    usage: Option<ChunkUsage>,
    /// Some servers report a failure part way as a chunk of its own.
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Choice {
    #[serde(default)]
    delta: Delta,
    finish_reason: Option<String>,
}

/// Only the text and the calls are read: a model's thinking, which some servers send beside the
/// text (`reasoning`, `reasoning_content`), never becomes part of an answer.
#[derive(Default, Deserialize)]
struct Delta {
    content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<CallDelta>,
}

/// A call arrives as its id and name, then its input as pieces of JSON text.
#[derive(Deserialize)]
struct CallDelta {
    index: Option<u32>,
    id: Option<String>,
    function: Option<FunctionDelta>,
}

#[derive(Deserialize)]
struct FunctionDelta {
    name: Option<String>,
    arguments: Option<String>,
}

#[derive(Deserialize)]
struct ChunkUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
}

/// The events of one completion as they arrive; dropping it closes the connection.
pub struct Completion {
    lines: Lines<BufReader<Box<dyn Read + Send>>>,
    calls: BTreeMap<u32, Call>,
    finish: Option<String>,
    usage: Option<Usage>,
    done: bool,
}

impl Completion {
    pub(crate) fn new(body: Box<dyn Read + Send>) -> Completion {
        Completion {
            lines: BufReader::new(body).lines(),
            calls: BTreeMap::new(),
            finish: None,
            usage: None,
            done: false,
        }
    }

    fn end(&mut self) -> Event {
        self.done = true;
        let calls: Vec<Call> = std::mem::take(&mut self.calls)
            .into_iter()
            .map(|(index, mut call)| {
                // A server that gives no id still needs one, to pair the call with its result.
                if call.id.is_empty() {
                    call.id = format!("call_{index}");
                }
                call
            })
            .collect();
        // Some servers say `stop` after calling tools; a call is what makes the model wait.
        let stop = match self.finish.as_deref() {
            Some("length") => Stop::Length,
            _ if !calls.is_empty() => Stop::Tools,
            _ => Stop::End,
        };
        Event::Done {
            stop,
            calls,
            usage: self.usage,
        }
    }

    /// Folds one chunk in; its text, when it has any.
    fn chunk(&mut self, chunk: Chunk) -> Result<Option<String>, ModelError> {
        if chunk.error.is_some() {
            return Err(ModelError::Malformed);
        }
        if let Some(usage) = chunk.usage {
            self.usage = Some(Usage {
                prompt: usage.prompt_tokens,
                completion: usage.completion_tokens,
            });
        }
        let Some(choice) = chunk.choices.into_iter().next() else {
            return Ok(None);
        };
        for delta in choice.delta.tool_calls {
            let index = delta.index.unwrap_or_else(|| {
                // With no index, a new id is a new call, and anything else adds to the last one.
                let last = self.calls.keys().next_back().copied();
                match (&delta.id, last) {
                    (Some(id), Some(last)) if self.calls[&last].id != *id => last + 1,
                    (_, Some(last)) => last,
                    (_, None) => 0,
                }
            });
            let call = self.calls.entry(index).or_insert_with(|| Call {
                id: String::new(),
                name: String::new(),
                arguments: String::new(),
            });
            if let Some(id) = delta.id.filter(|id| !id.is_empty()) {
                call.id = id;
            }
            if let Some(function) = delta.function {
                if let Some(name) = function.name.filter(|name| !name.is_empty()) {
                    call.name = name;
                }
                call.arguments
                    .push_str(function.arguments.as_deref().unwrap_or_default());
            }
        }
        if let Some(reason) = choice.finish_reason {
            self.finish = Some(reason);
        }
        Ok(choice.delta.content.filter(|text| !text.is_empty()))
    }
}

impl Iterator for Completion {
    type Item = Result<Event, ModelError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        loop {
            let Some(line) = self.lines.next() else {
                // The stream ended without `[DONE]`: whole only when the model said why it stopped.
                if self.finish.is_some() {
                    return Some(Ok(self.end()));
                }
                self.done = true;
                return Some(Err(ModelError::Malformed));
            };
            let Ok(line) = line else {
                self.done = true;
                return Some(Err(ModelError::Offline));
            };
            // Blank lines end an event; `:` lines are comments; `event:` and `id:` say nothing here.
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                return Some(Ok(self.end()));
            }
            let parsed = serde_json::from_str::<Chunk>(data)
                .map_err(|_| ModelError::Malformed)
                .and_then(|chunk| self.chunk(chunk));
            match parsed {
                Ok(Some(text)) => return Some(Ok(Event::Text(text))),
                Ok(None) => {}
                Err(error) => {
                    self.done = true;
                    return Some(Err(error));
                }
            }
        }
    }
}
