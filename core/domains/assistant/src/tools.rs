//! Each tool the model can call, run against search and message-store. A tool never fails the
//! run: its failure is the output the model sees.

use crate::items::{ToolConversation, ToolFailure, ToolHit, ToolInput, ToolMessage, ToolOutput};
use jiff::tz::TimeZone;
use sm_message_store::{MessageStore, MessageView, Person, SidebarFilter};
use sm_search::{Search, SearchError, SearchRequest, Sort};

use crate::domain::{MAX_MESSAGES, cut, local_days, local_time};

fn name(person: &Person) -> String {
    person
        .name
        .clone()
        .unwrap_or_else(|| person.address.clone())
}

fn message(view: MessageView, zone: &TimeZone) -> ToolMessage {
    ToolMessage {
        id: view.id,
        conversation: view.conversation,
        sent_at: local_time(view.sent_at, zone),
        from: match &view.sender {
            _ if view.from_me => "me".into(),
            Some(sender) => name(sender),
            None => "unknown".into(),
        },
        text: view.body.as_deref().map(cut),
        attachments: view
            .attachments
            .into_iter()
            .filter_map(|file| file.name)
            .collect(),
        links: view.links.into_iter().map(|link| link.url).collect(),
    }
}

pub fn run(
    input: &ToolInput,
    search: &Search,
    store: &MessageStore,
    zone: &TimeZone,
) -> ToolOutput {
    let failed = |reason| ToolOutput::Failed { reason };
    match input {
        ToolInput::SearchMessages {
            query,
            newest_first,
            limit,
        } => {
            let request = SearchRequest {
                text: query.clone(),
                resolved: Vec::new(),
                sort: if *newest_first {
                    Sort::Newest
                } else {
                    Sort::Relevance
                },
                time_zone: zone.iana_name().unwrap_or("UTC").into(),
            };
            match search.retrieve(&request, u16::from(*limit).clamp(1, 50)) {
                Ok(page) => ToolOutput::Hits {
                    total: page.total,
                    hits: page
                        .hits
                        .into_iter()
                        .map(|hit| ToolHit {
                            message: hit.message,
                            conversation: hit.conversation,
                            conversation_title: hit.conversation_title,
                            from: if hit.from_me {
                                "me".into()
                            } else {
                                hit.sender.unwrap_or_else(|| "unknown".into())
                            },
                            sent_at: local_time(hit.sent_at, zone),
                            snippet: hit.snippet.text,
                        })
                        .collect(),
                },
                Err(SearchError::InvalidQuery(_)) => failed(ToolFailure::InvalidQuery),
                Err(_) => failed(ToolFailure::NotFound),
            }
        }
        ToolInput::ListConversations { limit } => {
            match store.conversations(None, u16::from(*limit).clamp(1, 100), SidebarFilter::All) {
                Ok(page) => ToolOutput::Conversations {
                    conversations: page
                        .items
                        .into_iter()
                        .map(|summary| ToolConversation {
                            id: summary.id,
                            title: summary.title,
                            members: summary.members.iter().map(name).collect(),
                            last_message_at: summary.last_message_at.map(|at| local_time(at, zone)),
                        })
                        .collect(),
                },
                Err(_) => failed(ToolFailure::NotFound),
            }
        }
        ToolInput::ReadConversation {
            conversation,
            from,
            to,
        } => {
            let Some((from, to)) = local_days(from, to, zone) else {
                return failed(ToolFailure::InvalidInput);
            };
            let read = store.conversation(*conversation).and_then(|summary| {
                Ok((summary.title, store.transcript(*conversation, from, to)?))
            });
            match read {
                Ok((title, mut messages)) => {
                    let more = messages.len() > MAX_MESSAGES;
                    messages.drain(..messages.len().saturating_sub(MAX_MESSAGES));
                    ToolOutput::Messages {
                        title,
                        messages: messages
                            .into_iter()
                            .map(|view| message(view, zone))
                            .collect(),
                        more,
                    }
                }
                Err(_) => failed(ToolFailure::NotFound),
            }
        }
        ToolInput::ReadAround {
            message: focus,
            before,
            after,
        } => {
            match store.context(
                *focus,
                u16::from(*before).min(50),
                u16::from(*after).min(50),
            ) {
                Ok(context) => ToolOutput::Messages {
                    title: context.conversation.title,
                    messages: context
                        .messages
                        .into_iter()
                        .map(|view| message(view, zone))
                        .collect(),
                    more: false,
                },
                Err(_) => failed(ToolFailure::NotFound),
            }
        }
    }
}
