//! The worker: one run at a time, one model step at a time.

use std::sync::{PoisonError, atomic::Ordering};

use crossbeam_channel::{Receiver, select};
use jiff::{Timestamp, tz::TimeZone};
use sm_infra::{Worker, spawn_worker};
use sm_model_api::{Endpoint, Event, Stop};

use crate::{
    Assistant, AssistantError, AssistantEvent,
    api::now,
    domain::{MAX_STEPS, SUMMARIZE_AT_TOKENS, TOOLS},
    items::{Item, ToolCall, ToolResult},
    prompt::{self, Purpose},
    store, tools,
};

/// A model step that ran to its end.
struct Step {
    text: String,
    calls: Vec<ToolCall>,
    stop: Stop,
    /// The context is near what a model can hold: summarize it before the next step.
    summarize: bool,
}

impl Assistant {
    /// Runs a model step only when `ask` or `retry` wakes it.
    pub fn start(&self) -> Worker<()> {
        let assistant = self.clone();
        spawn_worker("sm-assistant", move |commands: Receiver<()>, stop| {
            while !stop.is_stopped() {
                select! {
                    recv(commands) -> command => if command.is_err() { break },
                    recv(assistant.wake.1) -> _ => assistant.run(),
                }
            }
        })
    }

    fn run(&self) {
        let failure = self.steps().err().map(|error| {
            tracing::warn!(code = error.code(), "assistant run failed");
            error.code()
        });
        *self
            .shared
            .failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = failure;
        self.shared.running.store(false, Ordering::Release);
        self.bus.emit(AssistantEvent::Changed);
    }

    fn stopped(&self) -> bool {
        self.shared.stop.load(Ordering::Acquire)
    }

    /// Model steps until the model ends its turn, the reader stops it, or [`MAX_STEPS`] have run.
    fn steps(&self) -> Result<(), AssistantError> {
        let endpoint = self.endpoint()?;
        let zone = TimeZone::system();
        for _ in 0..MAX_STEPS {
            let generation = self.store.generation()?;
            let context = self.db.read(|tx| store::context(tx, generation))?;
            let Some(step) = self.step(&endpoint, Purpose::Answer, &context, &zone)? else {
                return Ok(());
            };
            // Tools read the local index, so they run before anything is stored: the step and
            // its results are written together, and the context is never half a turn.
            let results: Vec<ToolResult> = step
                .calls
                .iter()
                .map(|call| ToolResult {
                    call: call.id.clone(),
                    output: tools::run(&call.input, &self.search, &self.store, &zone),
                })
                .collect();
            let more = step.stop == Stop::Tools && !results.is_empty();
            let assistant = Item::Assistant {
                text: step.text,
                calls: step.calls,
            };
            let at = now();
            self.db.write(move |tx| {
                store::append(tx, generation, at, &assistant)?;
                if !results.is_empty() {
                    store::append(tx, generation, at, &Item::Results { results })?;
                }
                Ok::<_, sm_infra::InfraError>(())
            })?;
            self.bus.emit(AssistantEvent::Changed);
            if step.summarize {
                self.summarize(&endpoint, generation, &zone);
            }
            if !more {
                return Ok(());
            }
        }
        Ok(())
    }

    /// One model step; `None` when the reader stopped it.
    fn step(
        &self,
        endpoint: &Endpoint,
        purpose: Purpose,
        items: &[Item],
        zone: &TimeZone,
    ) -> Result<Option<Step>, AssistantError> {
        let messages = prompt::request(purpose, items, zone, Timestamp::now());
        let tools = match purpose {
            Purpose::Answer => prompt::tools(&TOOLS),
            Purpose::Summarize => Vec::new(),
        };
        let completion = self.api.complete(endpoint, &messages, &tools)?;
        let mut text = String::new();
        for event in completion {
            if self.stopped() {
                return Ok(None);
            }
            match event? {
                Event::Text(delta) => {
                    text.push_str(&delta);
                    let shown = prompt::visible(&text);
                    if purpose == Purpose::Answer && !shown.is_empty() {
                        self.bus.emit(AssistantEvent::Delta { text: shown.into() });
                    }
                }
                Event::Done { stop, calls, usage } => {
                    let calls = calls
                        .iter()
                        .map(prompt::tool_call)
                        .collect::<Option<Vec<_>>>()
                        .ok_or(AssistantError::Model)?;
                    // A server that counts no tokens is estimated at four characters a token.
                    let tokens = usage.map_or_else(
                        || {
                            let sent =
                                serde_json::to_string(&messages).map_or(0, |json| json.len());
                            (sent + text.len()) as u64 / 4
                        },
                        |usage| usage.prompt + usage.completion,
                    );
                    return Ok(Some(Step {
                        text: prompt::visible(&text).to_owned(),
                        calls,
                        stop,
                        summarize: tokens >= SUMMARIZE_AT_TOKENS,
                    }));
                }
            }
        }
        // A completion always ends in `Done` or an error.
        Err(AssistantError::Model)
    }

    /// Replaces what later requests hold with the model's summary of it. A summary that fails
    /// changes nothing: the next step that nears the limit asks for one again.
    fn summarize(&self, endpoint: &Endpoint, generation: Option<i64>, zone: &TimeZone) {
        let summary = self
            .db
            .read(|tx| store::context(tx, generation))
            .map_err(AssistantError::from)
            .and_then(|context| self.step(endpoint, Purpose::Summarize, &context, zone));
        if let Ok(Some(Step { text, .. })) = summary
            && !text.is_empty()
        {
            let at = now();
            let _ = self
                .db
                .write(move |tx| store::append(tx, generation, at, &Item::Summary { text }));
        }
    }
}
