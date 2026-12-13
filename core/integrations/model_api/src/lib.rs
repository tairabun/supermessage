//! The reader's model, behind any HTTPS endpoint that speaks OpenAI's Chat Completions: OpenAI
//! itself, OpenRouter, Gemini, Groq, DeepSeek, and others (specs/systems/assistant/README.md). The only HTTP client that carries message content; it
//! retries nothing and logs nothing.

mod sse;

use std::{io::Read, sync::Arc, time::Duration};

use serde::Serialize;
use serde_json::{Value, json};
use ureq::tls::{TlsConfig, TlsProvider};
use url::Url;

pub use sse::Completion;

/// Where the reader's model is, and what to call it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// Ends before `/chat/completions`, as `https://api.openai.com/v1`.
    pub base_url: String,
    pub model: String,
    /// Sent as a bearer token.
    pub api_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ModelError {
    /// The base URL is not an HTTPS URL.
    #[error("invalid endpoint")]
    InvalidEndpoint,
    /// No connection, or no answer in time.
    #[error("offline")]
    Offline,
    /// 401 or 403: the key is missing, wrong, or not allowed this model.
    #[error("unauthorized")]
    Unauthorized,
    /// 404: no such URL, or no such model there.
    #[error("not found")]
    NotFound,
    /// 429.
    #[error("rate limited")]
    RateLimited,
    /// Any other status outside 2xx.
    #[error("status")]
    Status(u16),
    /// A response that is not a Chat Completions stream, or one that failed part way.
    #[error("malformed")]
    Malformed,
}

/// One message of the chat, as Chat Completions takes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Message {
    System {
        content: String,
    },
    User {
        content: String,
    },
    Assistant {
        /// `None` when the model only called tools.
        content: Option<String>,
        #[serde(skip_serializing_if = "Vec::is_empty", serialize_with = "calls")]
        tool_calls: Vec<Call>,
    },
    Tool {
        tool_call_id: String,
        content: String,
    },
}

/// A tool call as the model made it: its input is JSON text, not yet checked against anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

fn calls<S: serde::Serializer>(calls: &[Call], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(calls.iter().map(|call| {
        json!({
            "id": call.id,
            "type": "function",
            "function": { "name": call.name, "arguments": call.arguments },
        })
    }))
}

/// A tool the model may call: its name, what it is for, and the JSON Schema of its input.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// Why the model stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    End,
    /// It called tools and waits for their results.
    Tools,
    /// It reached its output limit.
    Length,
}

/// Tokens the model counted for one completion, when the server says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub prompt: u64,
    pub completion: u64,
}

/// What a streamed completion yields: its text as it comes, then everything else once it ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Text(String),
    Done {
        stop: Stop,
        /// Given once the completion ends, since a call's input comes in pieces.
        calls: Vec<Call>,
        usage: Option<Usage>,
    },
}

pub struct Response {
    pub status: u16,
    pub body: Box<dyn Read + Send>,
}

/// What [`ModelApi`] calls: HTTP, or a test double. `url` is already checked.
pub trait Backend: Send + Sync {
    fn post(&self, url: &str, api_key: &str, body: String) -> Result<Response, ModelError>;
}

/// A cheap `Clone` handle to whichever endpoint each call names.
#[derive(Clone)]
pub struct ModelApi(Arc<dyn Backend>);

impl ModelApi {
    pub fn system() -> ModelApi {
        ModelApi::new(Http::new())
    }

    pub fn new(backend: impl Backend + 'static) -> ModelApi {
        ModelApi(Arc::new(backend))
    }

    /// Starts one streamed completion. Dropping the [`Completion`] closes the connection.
    pub fn complete(
        &self,
        endpoint: &Endpoint,
        messages: &[Message],
        tools: &[Tool],
    ) -> Result<Completion, ModelError> {
        let url = format!("{}/chat/completions", base_url(&endpoint.base_url)?);
        let mut body = json!({
            "model": endpoint.model,
            "messages": messages,
            "stream": true,
            "stream_options": { "include_usage": true },
        });
        // An empty list of tools is refused by some servers.
        if !tools.is_empty() {
            body["tools"] = tools
                .iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.parameters,
                        },
                    })
                })
                .collect();
        }
        let response = self.0.post(&url, &endpoint.api_key, body.to_string())?;
        match response.status {
            200..=299 => Ok(Completion::new(response.body)),
            401 | 403 => Err(ModelError::Unauthorized),
            404 => Err(ModelError::NotFound),
            429 => Err(ModelError::RateLimited),
            status => Err(ModelError::Status(status)),
        }
    }
}

/// `url` without its trailing slashes, when it is HTTPS with a host and no query, fragment, or
/// credentials. Anything else could send the key and the messages in the clear.
pub fn base_url(url: &str) -> Result<String, ModelError> {
    let trimmed = url.trim().trim_end_matches('/');
    let parsed = Url::parse(trimmed).map_err(|_| ModelError::InvalidEndpoint)?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none_or(str::is_empty)
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(ModelError::InvalidEndpoint);
    }
    Ok(trimmed.to_owned())
}

struct Http(ureq::Agent);

impl Http {
    fn new() -> Http {
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .build(),
            )
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            // A large model may think a while before its first token.
            .timeout_recv_response(Some(Duration::from_secs(300)))
            .timeout_recv_body(Some(Duration::from_secs(600)));
        Http(config.build().into())
    }
}

impl Backend for Http {
    fn post(&self, url: &str, api_key: &str, body: String) -> Result<Response, ModelError> {
        let post = self
            .0
            .post(url)
            .header("authorization", format!("Bearer {api_key}"))
            .header("content-type", "application/json")
            .header("accept", "text/event-stream");
        // Every transport failure is the same to a caller: there was no answer.
        let response = post.send(body).map_err(|_| ModelError::Offline)?;
        Ok(Response {
            status: response.status().as_u16(),
            body: Box::new(response.into_body().into_reader()),
        })
    }
}

#[cfg(test)]
mod tests;
