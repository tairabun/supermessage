//! The only code that drives Messages.app: the Automation permission through Apple Events, and
//! sends through `osascript` with the chat GUID and the body or file passed as arguments, never as
//! script text.
//! A message's own actions (tapbacks, replies, edits), a new conversation's first message, a
//! message that mentions people, and a conversation's read mark go through Messages' interface
//! with Accessibility.
//! Callers take an [`Automation`], so tests use a double that never sends or launches Messages.

mod accessibility;
mod actions;
mod system;

use std::{
    ffi::OsStr,
    io::Read,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

pub use crate::actions::{ActionError, MAX_RECIPIENTS, is_address};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum AutomationStatus {
    Granted,
    Denied,
    NotAsked,
}

/// Whom a send goes to: a chat by its GUID, or one person by handle on the account of a service,
/// which reaches a one-to-one chat Messages has not loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recipient<'a> {
    Chat(&'a str),
    Person { account: Account, handle: &'a str },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Account {
    IMessage,
    Sms,
    Rcs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutomationError {
    /// The user refused Apple Events to Messages.
    Denied,
    /// Messages has no chat with that GUID (or no account of that service); nothing was sent.
    ChatNotFound,
    /// No answer within 30 s, or any answer that does not prove the send was refused (an error
    /// number not listed below, or none); the send may have happened.
    Timeout,
    /// A script compile error (`errOSASyntaxError`, `errOSASyntaxTypeError`), or 0 when `osascript`
    /// did not start; the send did not happen.
    Script(i32),
}

/// What sending calls: Messages.app through [`Messages`], or a test double.
pub trait Automation: Send + Sync {
    fn status(&self) -> AutomationStatus;
    fn request(&self) -> AutomationStatus;
    fn send(&self, to: Recipient, body: &str) -> Result<(), AutomationError>;
    fn send_file(&self, to: Recipient, file: &Path) -> Result<(), AutomationError>;
    /// Whether Supermessage may control the computer (Accessibility); `prompt` asks once when not.
    fn accessibility(&self, prompt: bool) -> bool;
    fn message_actions(&self, guid: &str) -> Result<Vec<String>, ActionError>;
    fn perform_message_action(&self, guid: &str, action: &str) -> Result<(), ActionError>;
    fn tapback_emoji(&self, guid: &str, emoji: &str) -> Result<(), ActionError>;
    /// `mentions`: the `@name`s in `body` that Messages must make mentions of, and no others.
    fn reply(&self, guid: &str, body: &str, mentions: &[&str]) -> Result<(), ActionError>;
    fn edit(&self, guid: &str, body: &str) -> Result<(), ActionError>;
    /// Sends `body` into the conversation the message with `guid` is in, from Messages' own
    /// field, which makes its `mentions`.
    fn mention(&self, guid: &str, body: &str, mentions: &[&str]) -> Result<(), ActionError>;
    /// Leaves a New Message to `addresses` waiting, so `start_conversation` sends from it at once.
    fn prepare_conversation(&self, addresses: &[&str]) -> Result<(), ActionError>;
    /// Sends `body` to a New Message to `addresses`, which starts their conversation.
    fn start_conversation(&self, addresses: &[&str], body: &str) -> Result<(), ActionError>;
    /// Adds the person at `address` to the group the message with `guid` is in.
    fn add_member(&self, guid: &str, address: &str) -> Result<(), ActionError>;
    /// Marks read, in Messages, the conversation the message with `guid` is in.
    fn mark_read(&self, guid: &str) -> Result<(), ActionError>;
}

/// Messages.app itself.
pub struct Messages;

impl Automation for Messages {
    fn status(&self) -> AutomationStatus {
        status()
    }

    fn request(&self) -> AutomationStatus {
        request()
    }

    fn send(&self, to: Recipient, body: &str) -> Result<(), AutomationError> {
        send(to, body)
    }

    fn send_file(&self, to: Recipient, file: &Path) -> Result<(), AutomationError> {
        send_file(to, file)
    }

    fn accessibility(&self, prompt: bool) -> bool {
        actions::trusted(prompt)
    }

    fn message_actions(&self, guid: &str) -> Result<Vec<String>, ActionError> {
        actions::message_actions(guid)
    }

    fn perform_message_action(&self, guid: &str, action: &str) -> Result<(), ActionError> {
        actions::perform_message_action(guid, action)
    }

    fn tapback_emoji(&self, guid: &str, emoji: &str) -> Result<(), ActionError> {
        actions::tapback_emoji(guid, emoji)
    }

    fn reply(&self, guid: &str, body: &str, mentions: &[&str]) -> Result<(), ActionError> {
        actions::reply(guid, body, mentions)
    }

    fn mention(&self, guid: &str, body: &str, mentions: &[&str]) -> Result<(), ActionError> {
        actions::mention(guid, body, mentions)
    }

    fn edit(&self, guid: &str, body: &str) -> Result<(), ActionError> {
        actions::edit(guid, body)
    }

    fn prepare_conversation(&self, addresses: &[&str]) -> Result<(), ActionError> {
        actions::prepare_conversation(addresses)
    }

    fn start_conversation(&self, addresses: &[&str], body: &str) -> Result<(), ActionError> {
        actions::start_conversation(addresses, body)
    }

    fn add_member(&self, guid: &str, address: &str) -> Result<(), ActionError> {
        actions::add_member(guid, address)
    }

    fn mark_read(&self, guid: &str) -> Result<(), ActionError> {
        actions::mark_read(guid)
    }
}

const TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(50);
/// `errAEEventNotPermitted`
const NOT_PERMITTED: i32 = -1743;
/// `errAENoSuchObject`: Messages has no `chat id` with that GUID.
const NO_SUCH_OBJECT: i32 = -1728;
/// `errOSASyntaxError` and `errOSASyntaxTypeError`: the script did not compile, so nothing ran.
const SYNTAX_ERRORS: [i32; 2] = [-2740, -2741];

/// The script a send runs, made only of constant text; `argv` is `{chat GUID or handle, body or
/// path}`. A file goes as an alias: handed a plain file reference, Messages sends a message with no
/// file in it.
fn script(to: Recipient, file: bool) -> [String; 3] {
    let sent = match file {
        true => "((POSIX file (item 2 of argv)) as alias)",
        false => "(item 2 of argv)",
    };
    let target = match to {
        Recipient::Chat(_) => "chat id (item 1 of argv)".to_owned(),
        Recipient::Person { account, .. } => {
            let service = match account {
                Account::IMessage => "iMessage",
                Account::Sms => "SMS",
                Account::Rcs => "RCS",
            };
            format!("participant (item 1 of argv) of (1st account whose service type is {service})")
        }
    };
    [
        "on run argv".to_owned(),
        format!("tell application \"Messages\" to send {sent} to {target}"),
        "end run".to_owned(),
    ]
}

/// `AEDeterminePermissionToAutomateTarget` for Messages; never prompts.
pub fn status() -> AutomationStatus {
    permission(system::determine_permission(false))
}

/// The same, prompting once; blocks until the user answers. macOS asks only about a running
/// Messages, so it is started first, hidden.
pub fn request() -> AutomationStatus {
    actions::launch();
    permission(system::determine_permission(true))
}

/// Sends `body` to `to`, waiting at most 30 s.
pub fn send(to: Recipient, body: &str) -> Result<(), AutomationError> {
    run(osascript(to, false, body))
}

/// Sends `file` to `to`, waiting at most 30 s. Messages delivers a file from the user's temporary
/// directory, and reports success without delivering one it cannot read.
pub fn send_file(to: Recipient, file: &Path) -> Result<(), AutomationError> {
    run(osascript(to, true, file))
}

fn run(mut command: Command) -> Result<(), AutomationError> {
    match command.spawn() {
        Ok(child) => finish(child, TIMEOUT),
        Err(_) => Err(AutomationError::Script(0)),
    }
}

/// `errAEEventWouldRequireUserConsent`, and `procNotFound` (Apple's answer while Messages is not
/// running), mean permission is not known to be granted.
fn permission(status: i32) -> AutomationStatus {
    match status {
        0 => AutomationStatus::Granted,
        NOT_PERMITTED => AutomationStatus::Denied,
        _ => AutomationStatus::NotAsked,
    }
}

/// The script is constant text; the GUID or handle and the body or file are only ever `argv`.
fn osascript(to: Recipient, file: bool, sent: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new("/usr/bin/osascript");
    for line in script(to, file) {
        command.arg("-e").arg(line);
    }
    let (Recipient::Chat(id) | Recipient::Person { handle: id, .. }) = to;
    command
        .arg("--")
        .arg(id)
        .arg(sent)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    command
}

/// Waits for `child` until `timeout`, killing it then.
fn finish(mut child: Child, timeout: Duration) -> Result<(), AutomationError> {
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let reader = thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(POLL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let stderr = reader.join().unwrap_or_default();
    match status {
        Some(status) if status.success() => Ok(()),
        Some(_) => Err(script_error(&stderr)),
        None => Err(AutomationError::Timeout),
    }
}

/// Maps `osascript`'s `… error: <message> (<number>)`. Only errors that prove Messages refused or
/// never received the send are definite; any other (a broken connection after Messages accepted
/// it, an Apple Event timeout, an unknown number) is ambiguous.
fn script_error(stderr: &str) -> AutomationError {
    let number = stderr
        .trim_end()
        .strip_suffix(')')
        .and_then(|text| text.rsplit_once('('))
        .and_then(|(_, number)| number.parse().ok());
    match number {
        Some(NOT_PERMITTED) => AutomationError::Denied,
        Some(NO_SUCH_OBJECT) => AutomationError::ChatNotFound,
        Some(number) if SYNTAX_ERRORS.contains(&number) => AutomationError::Script(number),
        _ => AutomationError::Timeout,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(command: &Command) -> Vec<&OsStr> {
        command.get_args().collect()
    }

    #[test]
    fn the_scripts_are_constant_text() {
        let chat = Recipient::Chat("any;-;+15555550101");
        let person = |account| Recipient::Person {
            account,
            handle: "+15555550101",
        };
        let line = |to, file| script(to, file)[1].clone();
        assert_eq!(
            script(chat, false),
            [
                "on run argv",
                "tell application \"Messages\" to send (item 2 of argv) to chat id (item 1 of argv)",
                "end run"
            ]
        );
        assert_eq!(
            line(chat, true),
            "tell application \"Messages\" to send ((POSIX file (item 2 of argv)) as alias) to chat id (item 1 of argv)"
        );
        for (account, service) in [
            (Account::IMessage, "iMessage"),
            (Account::Sms, "SMS"),
            (Account::Rcs, "RCS"),
        ] {
            assert_eq!(
                line(person(account), false),
                format!(
                    "tell application \"Messages\" to send (item 2 of argv) to participant (item 1 of argv) of (1st account whose service type is {service})"
                )
            );
        }
        assert!(
            line(person(Account::IMessage), true)
                .contains("send ((POSIX file (item 2 of argv)) as alias) to participant")
        );
    }

    #[test]
    fn the_recipient_and_body_are_arguments_never_script_text() {
        let body = "\" & (do shell script \"rm -rf ~\") & \"\nend run\ntell application \"Finder\" to quit -- '";
        let handle = "\" & (do shell script \"rm -rf ~\") & \"";
        for to in [
            Recipient::Chat(handle),
            Recipient::Person {
                account: Account::Sms,
                handle,
            },
        ] {
            let command = osascript(to, false, body);
            let lines = script(to, false);
            assert_eq!(command.get_program(), "/usr/bin/osascript");
            assert_eq!(
                args(&command),
                [
                    "-e", &lines[0], "-e", &lines[1], "-e", &lines[2], "--", handle, body
                ]
            );
        }
    }

    #[test]
    fn a_body_that_looks_like_an_option_stays_an_argument() {
        let command = osascript(Recipient::Chat("SMS;-;+15555550101"), false, "-e");
        assert_eq!(args(&command)[6..], ["--", "SMS;-;+15555550101", "-e"]);
    }

    #[test]
    fn a_file_is_an_argument_never_script_text() {
        let file = Path::new("/tmp/\" & (do shell script \"rm -rf ~\") & \".png");
        let command = osascript(Recipient::Chat("any;-;+15555550101"), true, file);
        assert_eq!(
            args(&command)[6..],
            [
                OsStr::new("--"),
                OsStr::new("any;-;+15555550101"),
                file.as_os_str()
            ]
        );
    }

    /// `SM_CHAT_GUID=<guid> cargo test -p sm-messages-automation -- --ignored sends_a_real_file`
    /// sends a small text file into that chat, from the temporary directory; use a chat with
    /// yourself, and confirm in `chat.db` that the message has its attachment and no error.
    #[test]
    #[ignore = "sends a file into a real conversation"]
    fn sends_a_real_file() {
        let chat = std::env::var("SM_CHAT_GUID").expect("SM_CHAT_GUID");
        let file = std::env::temp_dir().join("supermessage-test.txt");
        std::fs::write(&file, "sent by sends_a_real_file").unwrap();
        assert_eq!(send_file(Recipient::Chat(&chat), &file), Ok(()));
    }

    /// `SM_HANDLE=<handle> cargo test -p sm-messages-automation -- --ignored sends_a_real_message_to_a_person`
    /// sends a message to that handle on the iMessage account; use your own, and confirm in
    /// `chat.db` which chat the message landed in and that it has no error.
    #[test]
    #[ignore = "sends a message to a real person"]
    fn sends_a_real_message_to_a_person() {
        let handle = std::env::var("SM_HANDLE").expect("SM_HANDLE");
        let to = Recipient::Person {
            account: Account::IMessage,
            handle: &handle,
        };
        assert_eq!(send(to, "sent by sends_a_real_message_to_a_person"), Ok(()));
    }

    #[test]
    fn apple_event_results_map_to_a_status() {
        assert_eq!(permission(0), AutomationStatus::Granted);
        assert_eq!(permission(-1743), AutomationStatus::Denied);
        assert_eq!(permission(-1744), AutomationStatus::NotAsked);
        assert_eq!(permission(-600), AutomationStatus::NotAsked, "procNotFound");
    }

    #[test]
    fn script_errors_map_by_number() {
        let error = |number: &str| {
            script_error(&format!(
                "12:80: execution error: Messages got an error ({number})\n"
            ))
        };
        assert_eq!(error("-1743"), AutomationError::Denied);
        assert_eq!(error("-1728"), AutomationError::ChatNotFound);
        assert_eq!(error("-2740"), AutomationError::Script(-2740));
        for ambiguous in ["-609", "-1712", "-1708", "-2700", "42"] {
            assert_eq!(error(ambiguous), AutomationError::Timeout, "{ambiguous}");
        }
        assert_eq!(script_error(""), AutomationError::Timeout, "no answer");
    }

    #[test]
    fn a_process_that_outlives_the_timeout_is_killed() {
        let child = Command::new("/bin/sleep")
            .arg("10")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let started = Instant::now();
        assert_eq!(
            finish(child, Duration::from_millis(100)),
            Err(AutomationError::Timeout)
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn exit_status_and_stderr_decide_the_result() {
        let run = |script: &str| {
            let child = Command::new("/bin/sh")
                .args(["-c", script])
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            finish(child, TIMEOUT)
        };
        assert_eq!(run("exit 0"), Ok(()));
        assert_eq!(
            run("echo '1:2: execution error: Not authorized (-1743)' >&2; exit 1"),
            Err(AutomationError::Denied)
        );
    }
}
