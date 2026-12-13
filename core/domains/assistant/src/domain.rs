//! Pure rules: where a turn stands, the reader's local time, and a tool's limits.

use crate::items::{Item, ToolName};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use sm_ids::UnixMs;

/// The tools this client can run.
pub const TOOLS: [ToolName; 4] = [
    ToolName::SearchMessages,
    ToolName::ListConversations,
    ToolName::ReadConversation,
    ToolName::ReadAround,
];

/// A step whose context reaches this many tokens has the chat summarized before the next one.
pub const SUMMARIZE_AT_TOKENS: u64 = 100_000;
/// A run ends after this many model steps, however far it got.
pub const MAX_STEPS: usize = 24;
/// The reader's message may be this long.
pub const MAX_QUESTION: usize = 8_000;
/// A transcript is cut to its newest messages.
pub const MAX_MESSAGES: usize = 200;
/// A message's text is cut here.
pub const MAX_TEXT: usize = 4_000;

/// Whether the chat ends in a turn with no answer: its newest item, summaries aside, is anything
/// but the assistant's text with no tool call left to run.
pub fn unfinished(last_turn: Option<&Item>) -> bool {
    match last_turn {
        None => false,
        Some(Item::Assistant { calls, .. }) => !calls.is_empty(),
        Some(_) => true,
    }
}

/// A Unix time as the reader's local time with its offset: `2026-11-24T19:02:00-08:00`.
pub fn local_time(at: UnixMs, zone: &TimeZone) -> String {
    Timestamp::from_millisecond(at)
        .map(|at| {
            at.to_zoned(zone.clone())
                .strftime("%Y-%m-%dT%H:%M:%S%:z")
                .to_string()
        })
        .unwrap_or_default()
}

/// The Unix times that bound two local days, both inclusive: from the first's start to the
/// start of the day after the last.
pub fn local_days(from: &str, to: &str, zone: &TimeZone) -> Option<(UnixMs, UnixMs)> {
    let start = |day: Date| {
        Some(
            day.to_zoned(zone.clone())
                .ok()?
                .timestamp()
                .as_millisecond(),
        )
    };
    let (from, to) = (from.parse::<Date>().ok()?, to.parse::<Date>().ok()?);
    Some((start(from)?, start(to.tomorrow().ok()?)?))
}

/// `text` cut at [`MAX_TEXT`] characters.
pub fn cut(text: &str) -> String {
    text.chars().take(MAX_TEXT).collect()
}
