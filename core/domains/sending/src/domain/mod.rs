//! Pure rules: bodies, state transitions, and replays of an idempotency key.

pub mod observe;

use sm_ids::ConversationKey;
use sm_message_store::{SendTarget, Service};
use sm_messages_automation::{Account, AutomationError, MAX_RECIPIENTS, Recipient, is_address};

use crate::{FailureCode, OperationId, OperationState, SendingError, store::Row};

/// 64 KiB of UTF-8.
pub const MAX_BODY: usize = 64 * 1024;

pub fn check_body(body: &str) -> Result<(), SendingError> {
    if body.trim().is_empty() {
        Err(SendingError::EmptyBody)
    } else if body.len() > MAX_BODY {
        Err(SendingError::BodyTooLong)
    } else {
        Ok(())
    }
}

/// 1 to 31 phone numbers or email addresses: the people of a conversation besides the reader.
pub fn check_recipients(addresses: &[String]) -> Result<(), SendingError> {
    let valid = (1..=MAX_RECIPIENTS).contains(&addresses.len())
        && addresses.iter().all(|address| is_address(address));
    valid.then_some(()).ok_or(SendingError::InvalidRecipients)
}

/// A state change; each is one transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Transition {
    /// The worker took the operation; starts its observation window.
    Attempt,
    /// Back to the queue: the attempt ended before automation ran, so nothing was sent.
    Requeue,
    Fail(FailureCode),
    Unknown,
    /// The matched message's GUID.
    Observe(String),
    Dismiss,
}

impl Transition {
    pub fn to(&self) -> OperationState {
        match self {
            Transition::Attempt => OperationState::Attempting,
            Transition::Requeue => OperationState::Queued,
            Transition::Fail(_) => OperationState::Failed,
            Transition::Unknown => OperationState::Unknown,
            Transition::Observe(_) => OperationState::Observed,
            Transition::Dismiss => OperationState::Dismissed,
        }
    }
}

/// The state diagram in the spec's Db section: `queued` fails only on a replaced source, and
/// `attempting` returns to `queued` only before automation runs (the worker's [`Transition::Requeue`]).
pub fn allowed(from: OperationState, to: OperationState) -> bool {
    use OperationState::*;
    matches!(
        (from, to),
        (Queued, Attempting | Failed)
            | (Attempting, Queued | Observed | Failed | Unknown)
            | (Failed, Dismissed)
            | (Unknown, Observed | Dismissed)
    )
}

/// A `failed` or `unknown` operation that no other operation retries yet: at most one retry each,
/// so two retry actions (say the bubble and ⌘⇧R) never queue two sends.
pub fn retryable(state: OperationState, retried: bool) -> Result<(), SendingError> {
    match state {
        OperationState::Failed | OperationState::Unknown if !retried => Ok(()),
        _ => Err(SendingError::InvalidState),
    }
}

/// What a send or retry action asks for under its idempotency key.
pub enum Intent<'a> {
    /// Of `body`, or of the file staged under the key, whose body is empty.
    Send {
        conversation: &'a ConversationKey,
        body: &'a str,
        attachment: bool,
    },
    Retry(&'a OperationId),
}

/// `Ok` when the existing operation with the action's id is this action replayed: a send (not a
/// retry) of the same body, or of the id's own file, to the same conversation, or a retry of the
/// same operation.
pub fn replayed(existing: &Row, intent: &Intent) -> Result<(), SendingError> {
    let same = match intent {
        Intent::Send {
            conversation,
            body,
            attachment,
        } => {
            existing.retry_of.is_none()
                && existing.conversation == **conversation
                && existing.body == *body
                && existing.attachment.is_some() == *attachment
        }
        Intent::Retry(of) => existing.retry_of.as_ref() == Some(*of),
    };
    same.then_some(()).ok_or(SendingError::InvalidState)
}

/// The transition after an automation error.
pub fn after_automation(error: AutomationError) -> Transition {
    match error {
        AutomationError::Denied => Transition::Fail(FailureCode::AutomationDenied),
        AutomationError::ChatNotFound => Transition::Fail(FailureCode::TargetMissing),
        AutomationError::Script(_) => Transition::Fail(FailureCode::AutomationFailed),
        AutomationError::Timeout => Transition::Unknown,
    }
}

/// The one other person of a one-to-one chat, on the account of its service: what a send reaches
/// when Messages has not loaded the chat. A group has no such person.
pub fn person(target: &SendTarget) -> Option<Recipient<'_>> {
    let account = match target.service {
        Service::IMessage => Account::IMessage,
        Service::Sms => Account::Sms,
        Service::Rcs => Account::Rcs,
        Service::Satellite | Service::Other(_) => return None,
    };
    match (target.is_group, target.recipients.as_slice()) {
        (false, [handle]) => Some(Recipient::Person { account, handle }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATES: [OperationState; 6] = [
        OperationState::Queued,
        OperationState::Attempting,
        OperationState::Observed,
        OperationState::Failed,
        OperationState::Unknown,
        OperationState::Dismissed,
    ];

    #[test]
    fn only_the_diagrams_transitions_are_allowed() {
        use OperationState::*;
        let legal = [
            (Queued, Attempting),
            (Queued, Failed),
            (Attempting, Queued),
            (Attempting, Observed),
            (Attempting, Failed),
            (Attempting, Unknown),
            (Failed, Dismissed),
            (Unknown, Observed),
            (Unknown, Dismissed),
        ];
        for from in STATES {
            for to in STATES {
                assert_eq!(
                    allowed(from, to),
                    legal.contains(&(from, to)),
                    "{from:?} -> {to:?}"
                );
            }
        }
    }

    #[test]
    fn only_failed_and_unknown_operations_are_retried_once() {
        for state in STATES {
            let ok = matches!(state, OperationState::Failed | OperationState::Unknown);
            assert_eq!(retryable(state, false).is_ok(), ok, "{state:?}");
            assert!(retryable(state, true).is_err(), "{state:?} already retried");
        }
    }

    #[test]
    fn bodies_are_non_blank_and_at_most_64_kib() {
        assert!(matches!(check_body(" \n\t"), Err(SendingError::EmptyBody)));
        assert!(check_body(" hi ").is_ok());
        assert!(check_body(&"é".repeat(MAX_BODY / 2)).is_ok());
        assert!(matches!(
            check_body(&"é".repeat(MAX_BODY / 2 + 1)),
            Err(SendingError::BodyTooLong)
        ));
    }

    #[test]
    fn only_a_one_to_one_chat_on_a_known_service_has_a_person() {
        let target = |service, is_group, recipients: &[&str]| SendTarget {
            generation: 1,
            chat_guid: "any;-;+15555550101".into(),
            service,
            is_group,
            recipients: recipients.iter().map(|&address| address.into()).collect(),
        };
        let person = |target: SendTarget| person(&target).map(|to| format!("{to:?}"));
        let handle = "+15555550101";
        for (service, account) in [
            (Service::IMessage, Account::IMessage),
            (Service::Sms, Account::Sms),
            (Service::Rcs, Account::Rcs),
        ] {
            assert_eq!(
                person(target(service, false, &[handle])),
                Some(format!("{:?}", Recipient::Person { account, handle }))
            );
        }
        assert_eq!(
            person(target(Service::IMessage, true, &[handle])),
            None,
            "a group of two"
        );
        assert_eq!(
            person(target(Service::IMessage, false, &[handle, "+15555550102"])),
            None
        );
        assert_eq!(person(target(Service::IMessage, false, &[])), None);
        assert_eq!(person(target(Service::Satellite, false, &[handle])), None);
    }

    #[test]
    fn automation_errors_map_to_failures_or_unknown() {
        assert_eq!(
            after_automation(AutomationError::Denied),
            Transition::Fail(FailureCode::AutomationDenied)
        );
        assert_eq!(
            after_automation(AutomationError::ChatNotFound),
            Transition::Fail(FailureCode::TargetMissing)
        );
        assert_eq!(
            after_automation(AutomationError::Script(-1708)),
            Transition::Fail(FailureCode::AutomationFailed)
        );
        assert_eq!(
            after_automation(AutomationError::Timeout),
            Transition::Unknown
        );
    }
}
