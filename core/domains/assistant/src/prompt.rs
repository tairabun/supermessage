//! What the model is given: the system prompt, each tool, and the chat as Chat Completions
//! messages; and its tool calls read back as [`ToolInput`]s.

use jiff::{Timestamp, tz::TimeZone};
use serde_json::{Map, Value};
use sm_model_api::{Call, Message, Tool};

use crate::items::{Item, ToolCall, ToolInput, ToolName};

/// What a step is for: the next part of an answer, or a summary of the chat so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Answer,
    Summarize,
}

fn tool_name(name: ToolName) -> &'static str {
    match name {
        ToolName::SearchMessages => "search_messages",
        ToolName::ListConversations => "list_conversations",
        ToolName::ReadConversation => "read_conversation",
        ToolName::ReadAround => "read_around",
    }
}

/// What each tool is for. Its inputs are described where they are typed, in `items.rs`.
fn description(name: ToolName) -> &'static str {
    match name {
        ToolName::SearchMessages => {
            "Search every message on the reader's Mac. Returns the messages that match, each with its conversation, sender, time, and a snippet. Start here when you do not know where something was said."
        }
        ToolName::ListConversations => {
            "List the reader's conversations, most recently active first, with their ids, titles, and members."
        }
        ToolName::ReadConversation => {
            "Read one conversation's messages between two local dates, oldest first. Returns at most the newest 200 of the range; `more` is true when the range held more, so narrow the dates."
        }
        ToolName::ReadAround => {
            "Read the messages just before and after one message, to see what a search result was part of."
        }
    }
}

/// `format` says how a Rust integer is stored (`uint8`), which some servers refuse to read.
fn without_formats(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("format");
            object.values_mut().for_each(without_formats);
        }
        Value::Array(values) => values.iter_mut().for_each(without_formats),
        _ => {}
    }
}

/// The tools, as the model is given them: each input schema is the generated one, less its tag.
pub fn tools(names: &[ToolName]) -> Vec<Tool> {
    let mut schema = serde_json::to_value(schemars::schema_for!(ToolInput)).expect("a schema");
    without_formats(&mut schema);
    let variants = schema["oneOf"].as_array().cloned().unwrap_or_default();
    names
        .iter()
        .filter_map(|&name| {
            let variant = variants.iter().find(|variant| {
                variant["properties"]["type"]["const"].as_str() == Some(tool_name(name))
            })?;
            let mut properties = variant["properties"].as_object().cloned()?;
            properties.remove("type");
            let required: Vec<Value> = variant["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|key| key.as_str() != Some("type"))
                .cloned()
                .collect();
            Some(Tool {
                name: tool_name(name).into(),
                description: description(name).into(),
                parameters: serde_json::json!({
                    "type": "object",
                    "properties": properties,
                    "required": required,
                }),
            })
        })
        .collect()
}

/// The system prompt. `[m<id>]` is the one thing it and the client agree on outside the types.
pub fn system(purpose: Purpose, zone: &TimeZone, now: Timestamp) -> String {
    if purpose == Purpose::Summarize {
        return [
            "Summarize this conversation for your own later use, in plain text.",
            "Keep what the reader asked, what you found, what you answered, and anything still unfinished.",
            "Keep the id of every message you may need to cite again, written as [m<id>].",
        ]
        .join(" ");
    }
    let today = now.to_zoned(zone.clone()).strftime("%A, %B %-d, %Y");
    let zone = zone.iana_name().unwrap_or("UTC");
    [
        "You are the assistant inside Supermessage, a Mac app for Apple Messages. You answer the reader's questions about their own messages.",
        "Use the tools to find and read messages before you answer, and never guess what a message says. A message from \"me\" was sent by the reader.",
        "When a fact comes from a message, cite it right after the fact as [m<id>], with the id a tool gave you for that message.",
        "Answer the way a text message is written: plain text, brief, no Markdown and no headings. If the tools find nothing, say so.",
        "You can only read. You cannot send a message or change anything.",
        "If asked what you are, say you are Supermessage's assistant.",
        &format!("Today is {today} ({zone})."),
    ]
    .join("\n")
}

/// A call's input as the model writes it: the tool's name apart, and its fields as JSON text.
fn call(call: &ToolCall) -> Call {
    let mut input = serde_json::to_value(&call.input).expect("an input is JSON");
    let name = input
        .as_object_mut()
        .and_then(|input| input.remove("type"))
        .and_then(|name| name.as_str().map(String::from))
        .unwrap_or_default();
    Call {
        id: call.id.clone(),
        name,
        arguments: input.to_string(),
    }
}

/// The chat as Chat Completions takes it: a call's input as JSON text, and each result a message
/// of its own.
pub fn messages(items: &[Item]) -> Vec<Message> {
    items
        .iter()
        .flat_map(|item| match item {
            Item::User { text } => vec![Message::User {
                content: text.clone(),
            }],
            Item::Summary { text } => vec![Message::User {
                content: format!("Summary of the conversation so far:\n{text}"),
            }],
            Item::Results { results } => results
                .iter()
                .map(|result| Message::Tool {
                    tool_call_id: result.call.clone(),
                    content: serde_json::to_string(&result.output).expect("an output is JSON"),
                })
                .collect(),
            Item::Assistant { text, calls } => vec![Message::Assistant {
                content: (!text.is_empty() || calls.is_empty()).then(|| text.clone()),
                tool_calls: calls.iter().map(call).collect(),
            }],
        })
        .collect()
}

/// What a step sends: the system prompt, then the chat. A summary is of the chat as text, with
/// no tools: a model given tool calls must also be given the tools, and could call them.
pub fn request(purpose: Purpose, items: &[Item], zone: &TimeZone, now: Timestamp) -> Vec<Message> {
    let system = Message::System {
        content: system(purpose, zone, now),
    };
    match purpose {
        Purpose::Answer => std::iter::once(system).chain(messages(items)).collect(),
        Purpose::Summarize => {
            let chat = items
                .iter()
                .map(|item| serde_json::to_string(item).expect("an item is JSON"))
                .collect::<Vec<_>>()
                .join("\n");
            vec![system, Message::User { content: chat }]
        }
    }
}

/// A call the model made, as a [`ToolInput`]; `None` when it names no tool or its input does
/// not fit the tool's. The model's output is as untrusted as anything read from the network.
pub fn tool_call(call: &Call) -> Option<ToolCall> {
    let arguments = if call.arguments.trim().is_empty() {
        "{}"
    } else {
        &call.arguments
    };
    let mut input: Map<String, Value> = serde_json::from_str(arguments).ok()?;
    input.insert("type".into(), Value::String(call.name.clone()));
    Some(ToolCall {
        id: call.id.clone(),
        input: serde_json::from_value(Value::Object(input)).ok()?,
    })
}

/// A model's answer without the thinking some models write before it, between `<think>` tags.
pub fn visible(text: &str) -> &str {
    let start = text.trim_start();
    match start.strip_prefix("<think>") {
        Some(thinking) => thinking
            .find("</think>")
            .map_or("", |end| thinking[end + "</think>".len()..].trim_start()),
        None => text,
    }
}
