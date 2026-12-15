//! A message's own actions in Messages.app (tapbacks, replies, edits, Copy), driven through its
//! interface with nothing of it seen: Messages is started hidden, and opens the message by its
//! link and highlights its bubble for about a second, whose named Accessibility actions are the
//! items of its menu. Opening a message or changing one shows Messages' window, so for each call
//! it sits behind the frontmost window, inside its frame, and is hidden again after. A tapback
//! with one of Messages' recent emoji is an action of the bubble too; with any other emoji it
//! finishes in Messages' own picker, as a reply and an edit do in its reply thread and editor,
//! and a message that mentions people is sent from Messages' own field, which makes the mentions;
//! a conversation starts in its New Message, and a group gets a member from its details.

use std::{
    process::{Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

use crate::accessibility::{self, Bubble, Conversation, ESCAPE, RETURN, Typed};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionError {
    /// Supermessage is not allowed to control the computer (Privacy → Accessibility).
    AccessibilityDenied,
    /// Messages did not show the message in time, or another highlight never cleared.
    NotShown,
    /// Messages offers no such action for the message.
    Unavailable,
    /// A reply's or an edit's Return was pressed and its field then read as neither empty nor
    /// still holding it, or a sheet's Add was pressed and the sheet stayed: the reply or the edit
    /// may or may not have been sent, the person may or may not have been added.
    Unconfirmed,
}

const MESSAGES_BUNDLE: &str = "com.apple.MobileSMS";
/// The most people a conversation can have besides the reader, as in Messages (32 with them).
pub const MAX_RECIPIENTS: usize = 31;
/// The action that opens Messages' emoji picker on the bubble.
const ADD_EMOJI: &str = "Add Emoji as Tapback";
/// The action a reply stands for in the menu; performed, it does nothing, so `reply` is what sends.
const REPLY: &str = "Reply…";
/// The action that turns the bubble into its message's editor, where Messages then waits, so
/// `edit` is what performs it.
const EDIT: &str = "Edit";
/// The action of a conversation's row that clears every unread mark of the conversation.
const MARK_READ: &str = "Mark as Read";
/// The action a row offers in its place while the conversation has no unread mark.
const MARK_UNREAD: &str = "Mark as Unread";
/// How long Messages gets to open and highlight the message.
const SHOW_TIMEOUT: Duration = Duration::from_secs(5);
/// How long of that it gets before the message's thread is asked for it: Messages highlights none
/// for a message it draws without a bubble of text (up to three emoji, a file).
const HIGHLIGHT_TIMEOUT: Duration = Duration::from_secs(1);
/// How long an earlier highlight gets to fade; it lasts about a second.
const CLEAR_TIMEOUT: Duration = Duration::from_secs(2);
/// How long Messages must show no highlight before a link an earlier call gave up on is taken to
/// be spent.
const QUIET: Duration = Duration::from_millis(1500);
/// How long such a link can stay unopened: Messages launching, or paging back to an old message.
const OUTSTANDING: Duration = Duration::from_secs(60);
/// How long Messages gets to show its emoji picker or a reply thread, or to hide.
const STEP_TIMEOUT: Duration = Duration::from_secs(3);
/// How long Messages gets to act on a key before it is pressed again; it ignores one while what it
/// shows is still opening.
const SETTLE: Duration = Duration::from_millis(500);
const POLL: Duration = Duration::from_millis(50);
/// One message is shown at a time, so the highlighted bubble is always the one this call opened.
/// Holds when a call gave up on the link it opened, whose highlight may then still come.
static SHOWING: Mutex<Option<Instant>> = Mutex::new(None);

pub fn trusted(prompt: bool) -> bool {
    accessibility::trusted(prompt)
}

/// The names of the actions Messages offers for the message with `guid`, in its menu's order,
/// without those only Messages' own interface could finish (their names end in "…"; a reply is
/// `reply`'s and an edit is `edit`'s).
pub fn message_actions(guid: &str) -> Result<Vec<String>, ActionError> {
    with_bubble(guid, |bubble| {
        let actions = bubble.actions();
        let offered = actions.iter().filter_map(|raw| label(raw));
        Ok(offered
            .filter(|action| finishes_here(action) || [REPLY, EDIT].contains(action))
            .map(str::to_owned)
            .collect())
    })
}

/// Performs the action named `action` on the message with `guid`; `Unavailable` for one only
/// Messages' own interface could finish.
pub fn perform_message_action(guid: &str, action: &str) -> Result<(), ActionError> {
    if !finishes_here(action) {
        return Err(ActionError::Unavailable);
    }
    with_bubble(guid, |bubble| perform(bubble, action))
}

/// Leaves `emoji` on the message with `guid` as a tapback, with nothing of Messages seen; a
/// message that has it from the reader keeps it. One of Messages' recent emoji is left by the
/// bubble's own action for it (`recent`), in under half the time, and the bubble's description
/// then naming it shows it was left. Any other, or one that did not show, is pressed in Messages'
/// emoji picker, opened on the bubble, once. For an emoji with skin tones and none chosen yet,
/// Messages then shows a chooser of them, where `emoji` itself is pressed. The picker closing
/// shows the tapback was left; `Unavailable` when the picker lists no such emoji, or stays.
pub fn tapback_emoji(guid: &str, emoji: &str) -> Result<(), ActionError> {
    with_bubble(guid, |bubble| {
        let (wanted, exact) = (plain(emoji), emoji.replace('\u{FE0F}', ""));
        let named = || plain(&bubble.description()).contains(&wanted).then_some(());
        let actions = bubble.actions();
        let own = recent(&actions, &bubble.description(), emoji);
        if own.is_some_and(|raw| bubble.perform(raw)) && poll(STEP_TIMEOUT, named).is_some() {
            return Ok(());
        }
        let press = || accessibility::pick_emoji(|listed| plain(listed) == wanted).then_some(());
        let mut toned = false;
        let left = || {
            toned = toned || accessibility::pick_tone(|tone| tone.replace('\u{FE0F}', "") == exact);
            (!accessibility::picking()).then_some(())
        };
        perform(bubble, ADD_EMOJI)
            .and_then(|()| poll(STEP_TIMEOUT, press).ok_or(ActionError::Unavailable))
            .and_then(|()| poll(STEP_TIMEOUT, left).ok_or(ActionError::Unavailable))
            .inspect_err(|_| uncover())
    })
}

/// The bubble's own action that leaves `emoji`, which Messages offers for its recent emoji and
/// which needs no picker. Performed on a bubble that has that tapback from the reader, it takes
/// it off instead, so `None` while the bubble's `description`, which words every tapback on it
/// ("You reacted with 🔥"), has that emoji anywhere, in any skin tone. Messages' other actions
/// are no emoji: their names start with a letter.
fn recent<'a>(actions: &'a [String], description: &str, emoji: &str) -> Option<&'a String> {
    let exact = emoji.replace('\u{FE0F}', "");
    let leaves =
        !emoji.starts_with(char::is_alphabetic) && !plain(description).contains(&plain(emoji));
    let own = |raw: &&String| label(raw).is_some_and(|name| name.replace('\u{FE0F}', "") == exact);
    actions.iter().find(own).filter(|_| leaves)
}

/// Sends `body` as an inline reply to the message with `guid`, with nothing of Messages seen: a
/// second link opens the message's reply thread, which must start with this message's text
/// before `body` goes into its field, and Return sends it; the field emptying shows it was sent,
/// so a second Return finds nothing to send. A reply that was not sent leaves no text behind.
/// `mentions` are the `@name`s in `body` that Messages must have made mentions of, and no others,
/// for Return to be pressed. `Unavailable` when any step fails with the reply not sent;
/// `Unconfirmed` when it may have been.
pub fn reply(guid: &str, body: &str, mentions: &[&str]) -> Result<(), ActionError> {
    with_bubble(guid, |bubble| {
        let text = bubble.text();
        let body = &entered(body, mentions);
        let thread = || accessibility::thread_bubble().filter(|first| first.text() == text);
        let ready = open_thread(guid)
            && poll(STEP_TIMEOUT, thread).is_some()
            && accessibility::set_reply_text(body);
        let read = || mentioning(accessibility::reply_text()?, mentions);
        let press = || accessibility::press(RETURN);
        let sent = if ready {
            submit(body, read, press)
        } else {
            Err(ActionError::Unavailable)
        };
        if sent == Err(ActionError::Unavailable) {
            accessibility::set_reply_text("");
        }
        uncover();
        sent
    })
}

/// Changes the text of the message with `guid` to `body`, with nothing of Messages seen: its
/// `Edit` action turns the bubble into an editor, which must hold this message's text before
/// `body` replaces it, and Return sends the edit; the editor closing shows it was sent. An edit
/// that was not sent leaves the message as it was, and no editor open. `Unavailable` when any
/// step fails with the edit not sent (Messages lets only the reader's own recent messages be
/// edited); `Unconfirmed` when it may have been.
pub fn edit(guid: &str, body: &str) -> Result<(), ActionError> {
    with_bubble(guid, |bubble| {
        let text = bubble.text();
        let editor = || accessibility::edit_text().filter(|shown| text.as_ref() == Some(shown));
        let ready = perform(bubble, EDIT).is_ok()
            && poll(STEP_TIMEOUT, editor).is_some()
            && accessibility::set_edit_text(body);
        let press = || accessibility::press(RETURN);
        let sent = if ready {
            submit(body, accessibility::edit_text, press)
        } else {
            Err(ActionError::Unavailable)
        };
        uncover();
        sent
    })
}

/// Sends `body` into the conversation the message with `guid` is in, from the field under its
/// transcript, in its bubble's own window, with nothing of Messages seen: Messages makes a
/// mention of each `@name` it knows there, and Return is pressed only while that field, focused,
/// holds `body` with exactly `mentions`, the `@name`s meant as mentions, made of it; the field
/// emptying shows it was sent. A draft of text Messages held there is put back. `Unavailable`
/// when any step fails with nothing sent (Messages making other mentions than these, say);
/// `Unconfirmed` when it may have been.
pub fn mention(guid: &str, body: &str, mentions: &[&str]) -> Result<(), ActionError> {
    with_bubble(guid, |bubble| {
        let body = &entered(body, mentions);
        let field = bubble.field().ok_or(ActionError::Unavailable)?;
        // A field that cannot be read is not written to: it may hold a draft. Neither is one
        // that holds a file, which text would not put back.
        let ((draft, _), _) = field.held().ok_or(ActionError::Unavailable)?;
        if draft.contains('\u{FFFC}') {
            return Err(ActionError::Unavailable);
        }
        let read = || {
            let (held, focused) = field.held()?;
            let text = mentioning(held, mentions)?;
            (text.is_empty() || focused).then_some(text)
        };
        let sent = match field.set(body) {
            true => submit(body, read, || accessibility::press(RETURN)),
            false => Err(ActionError::Unavailable),
        };
        let holds = |text: &str| field.held().is_some_and(|((held, _), _)| held == text);
        if sent == Err(ActionError::Unavailable) && holds(body) {
            field.set("");
        }
        // The draft goes back once the field has stayed empty: a Return still on its way would
        // send it, and what the reader has typed there since is theirs.
        let settled = || steady(STEP_TIMEOUT, SETTLE, || holds("")).is_some();
        if sent != Err(ActionError::Unconfirmed) && !draft.is_empty() && settled() {
            field.set(&draft);
        }
        sent
    })
}

/// Marks read, in Messages, the conversation the message with `guid` is in, as its row's own
/// `Mark as Read` does, with nothing of Messages seen: the message's link shows the conversation,
/// and the list of conversations in that window then selects its row. A row that offers
/// `Mark as Unread` is read already, and is left as it is; once `Mark as Read` is performed, the
/// row offering `Mark as Unread` in its place shows the conversation was marked. Messages sends
/// the read receipts it would for the reader opening it there. `Unavailable` when no row is
/// selected (a pinned conversation), or it offers neither action, or is still unread after.
pub fn mark_read(guid: &str) -> Result<(), ActionError> {
    with_bubble(guid, |bubble| {
        let offers =
            |row: &Conversation, action| row.actions().iter().any(|raw| label(raw) == Some(action));
        let row = poll(STEP_TIMEOUT, || bubble.conversation()).ok_or(ActionError::Unavailable)?;
        if offers(&row, MARK_UNREAD) {
            return Ok(());
        }
        let raw = row
            .actions()
            .into_iter()
            .find(|raw| label(raw) == Some(MARK_READ));
        if !raw.is_some_and(|raw| row.perform(&raw)) {
            return Err(ActionError::Unavailable);
        }
        // The row is read anew each time: Messages may draw it again once it is read.
        let read = || bubble.conversation().filter(|row| offers(row, MARK_UNREAD));
        poll(STEP_TIMEOUT, read)
            .map(drop)
            .ok_or(ActionError::Unavailable)
    })
}

/// What goes into a field to send `body`: Messages makes a mention of a name only once something
/// follows it, so a mention the body ends with gets a space after it.
fn entered(body: &str, mentions: &[&str]) -> String {
    let ends = mentions.last().is_some_and(|last| body.ends_with(last));
    format!("{body}{}", if ends { " " } else { "" })
}

/// The text a field holds, while the mentions Messages made of it, or will on sending, are
/// exactly `mentions`; an empty field mentions no one.
fn mentioning((text, made): Typed, mentions: &[&str]) -> Option<String> {
    (text.is_empty() || made == mentions).then_some(text)
}

/// What the New Message last left waiting showed once it was unchanged for `QUIET`: its
/// recipients and its service. Read and written under the actions' lock.
static PREPARED: Mutex<Option<Compose>> = Mutex::new(None);

/// A New Message's recipients, as Messages describes each, and the line naming its service.
type Compose = (Vec<String>, Option<String>);

/// Opens Messages' New Message to `addresses` ahead of its message, with nothing of Messages
/// seen, and leaves it waiting once it has shown exactly these recipients, and its service,
/// unchanged for `QUIET`: `start_conversation` then sends from it without that wait. Nothing is
/// sent. `Unavailable` when Messages shows no such New Message.
pub fn prepare_conversation(addresses: &[&str]) -> Result<(), ActionError> {
    let link = compose_link(addresses).ok_or(ActionError::Unavailable)?;
    with_messages(|_| match prepared(addresses, &link) {
        true => Ok(()),
        false => Err(ActionError::Unavailable),
    })
}

/// Whether Messages shows a New Message to exactly `addresses` that has shown them, and its
/// service, unchanged for `QUIET`, since Messages decides iMessage or text as it resolves them:
/// the one an earlier call left waiting, while it shows what it did then, else the one `link`
/// opens.
fn prepared(addresses: &[&str], link: &str) -> bool {
    let shown = || accessibility::compose().filter(|(shown, _)| same_people(shown, addresses));
    let mut left = PREPARED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if left.is_some() && *left == shown() {
        return true;
    }
    let mut last = None;
    let unchanged = || {
        let now = shown();
        let same = now.is_some() && now == last;
        last = now;
        same
    };
    let ready = open(&["-g", "-j", link]) && steady(SHOW_TIMEOUT, QUIET, unchanged).is_some();
    *left = last.filter(|_| ready);
    ready
}

/// Starts a conversation with `addresses` (at most [`MAX_RECIPIENTS`]) by sending `body`, as
/// Messages' New Message does, with nothing of Messages seen: its link opens a New Message to
/// them, which must show exactly these recipients, and its service, unchanged for `QUIET`
/// (`prepared`: at once when `prepare_conversation` left it so) before `body` goes into its
/// field, and Return is pressed only while it still shows them with the field holding `body`
/// and focused; the field emptying shows it was sent. A message that was not sent leaves no
/// text behind. `Unavailable` when any step fails with nothing sent (Messages showing a
/// conversation it already has, say); `Unconfirmed` when it may have been.
pub fn start_conversation(addresses: &[&str], body: &str) -> Result<(), ActionError> {
    let link = compose_link(addresses).ok_or(ActionError::Unavailable)?;
    with_messages(|_| {
        let shown = || accessibility::compose().filter(|(shown, _)| same_people(shown, addresses));
        let ready = prepared(addresses, &link) && accessibility::set_entry_text(body);
        // Before a Return, only the field of this New Message, focused, holds `body`, and
        // mentions no one.
        let read = || {
            let (held, focused) = accessibility::entry()?;
            let text = mentioning(held, &[])?;
            (text.is_empty() || focused && shown().is_some()).then_some(text)
        };
        let sent = match ready {
            true => submit(body, read, || accessibility::press(RETURN)),
            false => Err(ActionError::Unavailable),
        };
        if sent == Err(ActionError::Unavailable) && shown().is_some() {
            accessibility::set_entry_text("");
        }
        sent
    })
}

/// Adds the person at `address` to the group the message with `guid` is in, as the Add of the
/// group's details in Messages does, with nothing of Messages seen. Add is pressed only while
/// its sheet shows exactly that person, to be added by iMessage (`member_offered`); the sheet
/// closing over the details shows the person was added. Details the reader had closed are closed
/// again. `Unavailable` when any step fails with no one added (the details of a conversation of
/// two have no Add; someone Messages would reach by text is not added); `Unconfirmed` when Add
/// was pressed and the sheet stayed.
pub fn add_member(guid: &str, address: &str) -> Result<(), ActionError> {
    if !is_address(address) {
        return Err(ActionError::Unavailable);
    }
    with_bubble(guid, |_| {
        let opened = !accessibility::details() && accessibility::toggle_details();
        let added = match member_offered(address) && accessibility::confirm_adding() {
            true => poll(STEP_TIMEOUT, || accessibility::details().then_some(()))
                .ok_or(ActionError::Unconfirmed),
            false => Err(ActionError::Unavailable),
        };
        if added.is_err() {
            uncover();
        }
        if opened && accessibility::details() {
            accessibility::toggle_details();
        }
        added
    })
}

/// Opens the sheet people are added from, from the details of the group Messages shows, and
/// waits until it shows exactly the person at `address`, and iMessage as the service, unchanged
/// for `QUIET`. Messages takes no key in that sheet in the background: it makes a recipient of
/// the address set in the field once its contacts are shown, and they close as they opened.
fn member_offered(address: &str) -> bool {
    let shown = || accessibility::adding().filter(|(shown, _)| same_people(shown, &[address]));
    let step = |done: &dyn Fn() -> bool| poll(STEP_TIMEOUT, || done().then_some(())).is_some();
    let mut last = None;
    let unchanged = || {
        let now = shown().filter(|(_, service)| service.as_deref().is_some_and(by_imessage));
        let same = now.is_some() && now == last;
        last = now;
        same
    };
    step(&accessibility::add_member)
        && step(&|| accessibility::adding().is_some_and(|(shown, _)| shown.is_empty()))
        && accessibility::set_member(address)
        && accessibility::toggle_contacts()
        && step(&|| shown().is_some())
        && (poll(SETTLE, || accessibility::contacts().then_some(())).is_none()
            || accessibility::toggle_contacts() && step(&|| !accessibility::contacts()))
        && steady(SHOW_TIMEOUT, QUIET, unchanged).is_some()
}

/// Whether the service a sheet names for the person it adds is iMessage ("iMessage ￼ Encrypted");
/// it names texts for anyone else, and what its Add then does was not found out.
fn by_imessage(service: &str) -> bool {
    service.starts_with("iMessage")
}

/// `sms://open?addresses=<a>,<b>`, the link to a New Message to `addresses`; `None` unless there
/// are 1 to [`MAX_RECIPIENTS`], each a phone number or an email address.
fn compose_link(addresses: &[&str]) -> Option<String> {
    let valid = (1..=MAX_RECIPIENTS).contains(&addresses.len())
        && addresses.iter().all(|address| is_address(address));
    let encoded = addresses
        .iter()
        .map(|a| a.replace('+', "%2B").replace('@', "%40"));
    valid.then(|| {
        format!(
            "sms://open?addresses={}",
            encoded.collect::<Vec<_>>().join(",")
        )
    })
}

/// A phone number (an optional `+` and 3 to 15 digits) or an email address, of characters that
/// need no escaping in a link but `+` and `@`.
pub fn is_address(address: &str) -> bool {
    let digits = address.strip_prefix('+').unwrap_or(address);
    let phone = (3..=15).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit());
    let part = |part: &str, extra: &[u8]| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b) || extra.contains(&b))
    };
    let email = address.len() <= 254
        && address
            .split_once('@')
            .is_some_and(|(user, domain)| part(user, b"_+") && part(domain, b""));
    phone || email
}

/// Whether a New Message's recipients, each described "Name, address" or "address, status", are
/// exactly `addresses`, in any order.
fn same_people(shown: &[String], addresses: &[&str]) -> bool {
    let mut left: Vec<&str> = addresses.to_vec();
    shown.len() == addresses.len()
        && shown.iter().all(|description| {
            let (first, second) = description.rsplit_once(", ").unwrap_or((description, ""));
            let found = left
                .iter()
                .position(|a| same_address(a, first) || same_address(a, second));
            found.map(|index| left.swap_remove(index)).is_some()
        })
}

/// Whether two addresses are one: equal once an email is lowercased and a number reduced to its
/// `+` and digits, or a number without a country code is the end of one with it (seven digits or
/// more, as Contacts matches them).
fn same_address(a: &str, b: &str) -> bool {
    let normal = |address: &str| match address.contains('@') {
        true => address.trim().to_lowercase(),
        false => {
            let plus = address.trim_start().starts_with('+').then_some('+');
            plus.into_iter()
                .chain(address.chars().filter(char::is_ascii_digit))
                .collect()
        }
    };
    let (a, b) = (normal(a), normal(b));
    let national = |full: &str, local: &str| {
        let local = local.trim_start_matches('0');
        full.starts_with('+')
            && !local.starts_with('+')
            && local.len() >= 7
            && full.ends_with(local)
    };
    !a.is_empty() && (a == b || national(&a, &b) || national(&b, &a))
}

/// Presses Return while the field of a reply or an edit reads as holding `body`, up to six
/// times, until it reads as empty, which is Messages having sent it. `Unavailable` when no Return
/// was pressed, or the field still holds `body` after six; `Unconfirmed` when it reads as neither
/// after a Return.
fn submit(
    body: &str,
    read: impl Fn() -> Option<String>,
    press: impl Fn(),
) -> Result<(), ActionError> {
    let mut presses = 0;
    loop {
        let known = || read().filter(|text| text == body || presses > 0 && text.is_empty());
        match poll(SETTLE, known) {
            Some(text) if text.is_empty() && presses > 0 => return Ok(()),
            Some(text) if !text.is_empty() && presses < 6 => {}
            None if presses > 0 => return Err(ActionError::Unconfirmed),
            _ => return Err(ActionError::Unavailable),
        }
        press();
        presses += 1;
        poll(SETTLE, || read().filter(String::is_empty));
    }
}

/// Opens the message in Messages and runs `then` on its bubble, with nothing of Messages seen
/// (`settle`, `shown`). Waits first for any earlier highlight to fade, so a stale one is never
/// taken for this message, and closes whatever an earlier call left over the transcript. For
/// `OUTSTANDING` after a call gave up on its link, Messages must first answer with no highlight
/// for `QUIET`.
fn with_bubble<T>(
    guid: &str,
    then: impl FnOnce(&Bubble) -> Result<T, ActionError>,
) -> Result<T, ActionError> {
    // Without Accessibility, that is the answer (`with_messages`), whatever the GUID.
    if accessibility::trusted(false) && !is_guid(guid) {
        return Err(ActionError::NotShown);
    }
    with_messages(|gave_up| {
        if gave_up.is_some_and(|at| at.elapsed() < OUTSTANDING) {
            let spent = || accessibility::unhighlighted() && !accessibility::covered();
            steady(SHOW_TIMEOUT, QUIET, spent).ok_or(ActionError::NotShown)?;
        }
        poll(CLEAR_TIMEOUT, || {
            accessibility::highlighted().is_none().then_some(())
        })
        .ok_or(ActionError::NotShown)?;
        let highlighted = |timeout| {
            open(&["-g", "-j", &format!("sms://open?message-guid={guid}")])
                .then(|| poll(timeout, accessibility::highlighted))
                .flatten()
        };
        let bubble = highlighted(HIGHLIGHT_TIMEOUT)
            .or_else(|| alone(guid))
            .or_else(|| highlighted(SHOW_TIMEOUT - HIGHLIGHT_TIMEOUT));
        *gave_up = bubble.is_none().then(Instant::now);
        then(&bubble.ok_or(ActionError::NotShown)?)
    })
}

/// The bubble of a message Messages highlights none for, found through its reply thread: opened
/// by its own link, the thread shows the message alone, and the one bubble of the conversation
/// that reads as it does there is then the message's. `None` for a message in a thread of
/// several, where which is it cannot be told, and when several bubbles read the same.
fn alone(guid: &str) -> Option<Bubble> {
    let alone = || accessibility::alone().is_some();
    let shown = open_thread(guid) && steady(STEP_TIMEOUT, SETTLE, alone).is_some();
    let reading = shown.then(accessibility::alone).flatten();
    uncover();
    accessibility::reads(&reading?)
}

/// Opens the reply thread of the message with `guid` over its conversation.
fn open_thread(guid: &str) -> bool {
    open(&[
        "-g",
        &format!("messages://open?message-guid={guid}&overlay=1"),
    ])
}

/// Runs `act` under the actions' lock, with nothing of Messages seen (`settle`, `shown`), once
/// whatever an earlier call left over the transcript is closed. `act` is handed when a call last
/// gave up on a message's link.
fn with_messages<T>(
    act: impl FnOnce(&mut Option<Instant>) -> Result<T, ActionError>,
) -> Result<T, ActionError> {
    if !accessibility::trusted(false) {
        return Err(ActionError::AccessibilityDenied);
    }
    let mut gave_up = SHOWING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    settle();
    shown(|| {
        if accessibility::covered() {
            uncover();
        }
        act(&mut gave_up)
    })
}

/// Gives Messages a window when it has none, with as little of it seen as can be: a link opened
/// in Messages with no window opens one in view. Not running, Messages starts hidden. Running
/// with its window closed, it opens one in view whatever is asked, so it is hidden the moment it
/// has. Messages with a window is left as it is, hidden or out.
fn settle() {
    if !accessibility::has_window() {
        launch();
        poll(SHOW_TIMEOUT, || accessibility::has_window().then_some(()));
        hide();
    }
}

/// Runs `act`, which opens a message, with nothing of Messages seen. Opening one shows Messages'
/// window unless it was never shown since Messages started, changing one always does, and its
/// emoji picker opens only once it is shown; shown without being brought forward, the window
/// lands right behind the frontmost one. So hidden Messages gets its window put inside that one's
/// frame, before it is shown and again once it is out, and after `act` is hidden again and given
/// its frame back. Messages the reader has out is left as it is.
fn shown<T>(act: impl FnOnce() -> T) -> T {
    let Some(window) = accessibility::tucked() else {
        return act();
    };
    accessibility::set_hidden(false);
    poll(STEP_TIMEOUT, || window.tuck().then_some(()));
    let done = act();
    hide();
    window.restore();
    done
}

/// Hides Messages and waits until it is.
fn hide() {
    accessibility::set_hidden(true);
    poll(STEP_TIMEOUT, || accessibility::hidden().then_some(()));
}

/// Closes what covers Messages' transcript, one Escape each: its emoji picker, the tapback overlay
/// under it, a reply thread, or a message's editor; the sheet a group's Add opens, which no key
/// reaches, by its own Cancel. Done once the transcript stays uncovered, since a cover that is
/// still opening ignores its Escape and hides for a moment.
fn uncover() {
    for _ in 0..6 {
        if poll(SETTLE, || accessibility::covered().then_some(())).is_none() {
            return;
        }
        if !accessibility::cancel_adding() {
            accessibility::press(ESCAPE);
        }
        poll(SETTLE, || (!accessibility::covered()).then_some(()));
    }
}

/// Performs the bubble's action labeled `action`.
fn perform(bubble: &Bubble, action: &str) -> Result<(), ActionError> {
    let raw = bubble
        .actions()
        .into_iter()
        .find(|raw| label(raw) == Some(action));
    if raw.is_some_and(|raw| bubble.perform(&raw)) {
        Ok(())
    } else {
        Err(ActionError::Unavailable)
    }
}

/// An emoji without its presentation selector or skin tone: Messages' picker lists each emoji
/// once, in the tone chosen there.
fn plain(emoji: &str) -> String {
    let extra = |c: &char| *c == '\u{FE0F}' || ('\u{1F3FB}'..='\u{1F3FF}').contains(c);
    emoji.chars().filter(|c| !extra(c)).collect()
}

fn poll<T>(timeout: Duration, mut check: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(found) = check() {
            return Some(found);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(POLL);
    }
}

/// Waits until `check` has held for `quiet` without a break; `None` when it has not by `timeout`.
fn steady(timeout: Duration, quiet: Duration, mut check: impl FnMut() -> bool) -> Option<()> {
    let mut since = None;
    poll(timeout, || {
        if !check() {
            since = None;
            return None;
        }
        (since.get_or_insert_with(Instant::now).elapsed() >= quiet).then_some(())
    })
}

/// Starts Messages when it is not running, hidden and without bringing it forward; running with
/// no window, it opens one.
pub(crate) fn launch() -> bool {
    open(&["-g", "-j", "-b", MESSAGES_BUNDLE])
}

/// Whether Messages finishes the action named `action` with no interface of its own: one whose
/// name ends in "…" opens some, and `Edit` its editor.
fn finishes_here(action: &str) -> bool {
    !action.ends_with('…') && action != EDIT
}

/// `/usr/bin/open` with constant flags and one checked argument.
fn open(args: &[&str]) -> bool {
    Command::new("/usr/bin/open")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// A Messages GUID (a UUID, or a few letters and digits), so it is safe in a URL's query.
fn is_guid(guid: &str) -> bool {
    (1..=64).contains(&guid.len())
        && guid
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// `Name:Heart\nTarget:0x0\nSelector:(null)` → `Heart`; `None` for a standard action such as `AXPress`.
fn label(raw: &str) -> Option<&str> {
    raw.strip_prefix("Name:")?.split('\n').next()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn only_named_actions_have_labels() {
        assert_eq!(
            label("Name:Heart\nTarget:0x0\nSelector:(null)"),
            Some("Heart")
        );
        assert_eq!(
            label("Name:Delete…\nTarget:0x0\nSelector:(null)"),
            Some("Delete…")
        );
        assert_eq!(label("Name:🫡\nTarget:0x0\nSelector:(null)"), Some("🫡"));
        assert_eq!(label("AXShowMenu"), None);
        assert_eq!(label("AXScrollToVisible"), None);
    }

    #[test]
    fn an_edit_is_listed_but_never_performed_on_its_own() {
        assert!(finishes_here("Heart") && !finishes_here("Delete…"));
        let alone = perform_message_action("6A78FAD9-36D5-4C89-8C4F-0FB1B6B720A2", EDIT);
        assert_eq!(alone, Err(ActionError::Unavailable));
    }

    #[test]
    fn an_emoji_matches_whatever_its_presentation_or_skin_tone() {
        assert_eq!(plain("❤\u{FE0F}"), "❤");
        assert_eq!(plain("👍🏽"), plain("👍"));
        assert_eq!(plain("👩🏽\u{200D}🚀"), plain("👩\u{200D}🚀"));
        assert_ne!(plain("👍"), plain("👎"));
    }

    #[test]
    fn a_recent_emoji_is_left_by_its_own_action_only_where_that_cannot_take_it_off() {
        let raw = |name: &str| format!("Name:{name}\nTarget:0x0\nSelector:(null)");
        let actions = ["Heart", "❤\u{FE0F}", "👍🏽", "Delete…"].map(raw);
        let bare = "Your iMessage, hi, 8:13 PM";
        assert_eq!(recent(&actions, bare, "❤"), Some(&actions[1]));
        assert_eq!(recent(&actions, bare, "👍🏽"), Some(&actions[2]));
        assert_eq!(recent(&actions, bare, "👍"), None, "the picker's tone");
        assert_eq!(recent(&actions, bare, "🎉"), None, "not a recent one");
        for has_it in [
            "Your iMessage, hi, You reacted with ❤\u{FE0F}, 8:13 PM",
            "Sam, ❤, 8:13 PM",
        ] {
            assert_eq!(recent(&actions, has_it, "❤\u{FE0F}"), None, "{has_it}");
        }
        let toned = "Your iMessage, hi, You and Sam reacted with 👍🏻, 8:13 PM";
        assert_eq!(recent(&actions, toned, "👍🏽"), None, "in any tone");
        for other in ["Heart", "Delete…"] {
            assert_eq!(recent(&actions, bare, other), None, "{other}");
        }
    }

    #[test]
    fn a_message_is_found_only_when_one_bubble_reads_as_it_does() {
        assert_eq!(accessibility::only(["🍯"].into_iter()), Some("🍯"));
        assert_eq!(accessibility::only(["🍯", "🍯"].into_iter()), None);
        assert_eq!(accessibility::only(std::iter::empty::<&str>()), None);
    }

    #[test]
    fn a_link_is_spent_once_no_highlight_shows_for_the_whole_quiet() {
        let quiet = Duration::from_millis(150);
        let started = Instant::now();
        let mut checks = 0;
        let broken_once = || {
            checks += 1;
            checks != 3
        };
        assert!(steady(Duration::from_secs(5), quiet, broken_once).is_some());
        assert!(
            started.elapsed() >= 3 * POLL + quiet,
            "the break starts it again"
        );
        assert!(steady(quiet / 2, quiet, || true).is_none());
        assert!(steady(quiet * 2, quiet, || false).is_none());
    }

    /// `submit("hi", …)` into a field that reads as `field` gives for the Returns pressed so
    /// far, with how many were pressed.
    fn reply_into(field: impl Fn(u32) -> Option<&'static str>) -> (Result<(), ActionError>, u32) {
        let presses = Cell::new(0);
        let read = || field(presses.get()).map(str::to_owned);
        let sent = submit("hi", read, || presses.set(presses.get() + 1));
        (sent, presses.get())
    }

    #[test]
    fn a_reply_is_sent_once_its_field_empties_after_a_return() {
        let ignored_once = |presses| Some(if presses < 2 { "hi" } else { "" });
        assert_eq!(reply_into(ignored_once), (Ok(()), 2));
    }

    #[test]
    fn return_is_pressed_only_while_the_field_holds_the_reply() {
        for never_took_it in [Some(""), Some("other"), None] {
            let unavailable = (Err(ActionError::Unavailable), 0);
            assert_eq!(reply_into(|_| never_took_it), unavailable);
        }
    }

    #[test]
    fn a_reply_six_returns_do_not_send_is_not_sent() {
        let unsent = (Err(ActionError::Unavailable), 6);
        assert_eq!(reply_into(|_| Some("hi")), unsent);
    }

    #[test]
    fn a_reply_that_reads_as_neither_sent_nor_held_after_a_return_is_unconfirmed() {
        for then in [None, Some("other")] {
            let lost = |presses| if presses == 0 { Some("hi") } else { then };
            assert_eq!(reply_into(lost), (Err(ActionError::Unconfirmed), 1));
        }
    }

    #[test]
    fn a_field_holds_the_text_only_with_exactly_the_mentions_meant() {
        let held = |made: &[&str]| {
            (
                "@alex hi @sam".to_owned(),
                made.iter().map(|m| m.to_string()).collect(),
            )
        };
        assert_eq!(
            mentioning(held(&["@alex", "@sam"]), &["@alex", "@sam"]).as_deref(),
            Some("@alex hi @sam")
        );
        for other in [
            &["@alex"][..],
            &["@sam", "@alex"],
            &["@alex", "@sam", "@sam"],
            &[],
        ] {
            assert_eq!(
                mentioning(held(other), &["@alex", "@sam"]),
                None,
                "{other:?}"
            );
        }
        assert_eq!(
            mentioning(held(&["@alex"]), &[]),
            None,
            "a mention no one meant"
        );
        assert_eq!(
            mentioning(Typed::default(), &["@alex"]).as_deref(),
            Some(""),
            "sent"
        );
        // Messages makes the mention a body ends with only once something follows it.
        assert_eq!(entered("hi @alex", &["@alex"]), "hi @alex ");
        assert_eq!(entered("@alex hi", &["@alex"]), "@alex hi");
        assert_eq!(entered("hi", &[]), "hi");
    }

    #[test]
    fn only_phone_numbers_and_email_addresses_reach_a_new_message() {
        assert_eq!(
            compose_link(&["+15555550101", "sam.k+x@example.com", "64013"]).as_deref(),
            Some("sms://open?addresses=%2B15555550101,sam.k%2Bx%40example.com,64013")
        );
        for bad in [
            "",
            "12",
            "+1 555 0101",
            "a,b@x.com",
            "a@b&c=d",
            "x@",
            "@x",
            "1234567890123456",
            "é@x.com",
        ] {
            assert!(!is_address(bad), "{bad:?}");
            assert_eq!(compose_link(&[bad]), None, "{bad:?}");
        }
        assert_eq!(compose_link(&[]), None);
        assert!(compose_link(&["+15555550101"; MAX_RECIPIENTS]).is_some());
        assert_eq!(
            compose_link(&["+15555550101"; MAX_RECIPIENTS + 1]),
            None,
            "32 with the reader"
        );
    }

    #[test]
    fn a_new_message_shows_exactly_the_people_asked_for() {
        let shown = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let two = shown(&["Alex Kim, +15555550101", "sam@example.com, Not registered"]);
        assert!(same_people(&two, &["SAM@example.com", "+1 (555) 555-0101"]));
        assert!(
            same_people(&two, &["5555550101", "sam@example.com"]),
            "a national number"
        );
        assert!(
            same_people(&shown(&["Kim, Alex, +15555550101"]), &["+15555550101"]),
            "a comma in a name"
        );
        assert!(!same_people(&two, &["+15555550101"]), "one more");
        assert!(
            !same_people(&two, &["+15555550101", "sam@example.com", "x@example.com"]),
            "one fewer"
        );
        assert!(
            !same_people(&two, &["+15555550101", "+15555550101"]),
            "each once"
        );
        assert!(!same_people(
            &shown(&["+15555550199, +15555550199"]),
            &["+15555550101"]
        ));
        assert!(
            !same_address("+4915555550101", "+15555550101"),
            "another country code"
        );
        assert!(!same_address("+15550101", "550101"), "too few digits");
    }

    #[test]
    fn a_member_is_added_only_by_imessage() {
        assert!(by_imessage("iMessage \u{FFFC} Encrypted"));
        assert!(!by_imessage("Text Message • SMS Not Encrypted"));
        let nobody = add_member("6A78FAD9-36D5-4C89-8C4F-0FB1B6B720A2", "not an address");
        assert_eq!(nobody, Err(ActionError::Unavailable), "nothing is opened");
    }

    #[test]
    fn only_a_guid_reaches_the_link() {
        assert!(is_guid("6A78FAD9-36D5-4C89-8C4F-0FB1B6B720A2"));
        for bad in ["", "a&b=c", "x/../y", "a b", "a\nb", "é", &"A".repeat(65)] {
            assert!(!is_guid(bad), "{bad:?}");
        }
    }
}

/// These drive the real Messages.app, each named on its own after `-- --ignored`:
/// `SM_MESSAGE_GUID=<guid> cargo test -p sm-messages-automation -- --ignored lists_a_real_messages_actions`
/// lists that message's actions and performs none.
#[cfg(test)]
#[test]
#[ignore = "opens a message in the real Messages.app"]
fn lists_a_real_messages_actions() {
    let guid = std::env::var("SM_MESSAGE_GUID").expect("SM_MESSAGE_GUID");
    let first = message_actions(&guid).unwrap();
    assert!(first.iter().any(|action| action == "Copy"), "{first:?}");
    let opens_messages = |action: &String| action.ends_with('…') && action != REPLY;
    assert!(!first.iter().any(opens_messages), "{first:?}");
    assert_eq!(
        message_actions(&guid).unwrap(),
        first,
        "a second call waits out the first highlight"
    );
    println!("{first:?}");
}

/// With `SM_ACTION=<name>` as well (`Heart`, say), performs that action on the message, and is
/// refused one that would open Messages' own interface; use a message of your own. Like the two
/// below, it must leave Messages as it found it, hidden when it was.
#[cfg(test)]
#[test]
#[ignore = "performs an action on a real message"]
fn performs_a_real_messages_action() {
    let guid = std::env::var("SM_MESSAGE_GUID").expect("SM_MESSAGE_GUID");
    let out = accessibility::has_window() && !accessibility::hidden();
    perform_message_action(&guid, &std::env::var("SM_ACTION").expect("SM_ACTION")).unwrap();
    assert_eq!(
        perform_message_action(&guid, "Delete…"),
        Err(ActionError::Unavailable)
    );
    assert_eq!(accessibility::hidden(), !out);
}

/// With `SM_EMOJI=<emoji>` as well, leaves that tapback on the message, twice, and it is still on;
/// use a message of your own. One of Messages' recent emoji is left by the bubble's own action,
/// and an emoji with skin tones never chosen in Messages (a hand, say) goes through its chooser.
#[cfg(test)]
#[test]
#[ignore = "leaves a tapback on a real message"]
fn leaves_an_emoji_on_a_real_message() {
    let guid = std::env::var("SM_MESSAGE_GUID").expect("SM_MESSAGE_GUID");
    let emoji = std::env::var("SM_EMOJI").expect("SM_EMOJI");
    for _ in 0..2 {
        tapback_emoji(&guid, &emoji).unwrap();
    }
    let named = |bubble: &Bubble| Ok(plain(&bubble.description()).contains(&plain(&emoji)));
    assert_eq!(with_bubble(&guid, named), Ok(true), "left twice, it is on");
    assert_eq!(
        tapback_emoji(&guid, "no such emoji"),
        Err(ActionError::Unavailable)
    );
    assert!(!accessibility::covered(), "the picker is closed again");
}

/// With `SM_REPLY=<text>` as well, sends that reply to the message; use a conversation with
/// yourself. `SM_MENTIONS=<@name>,<@name>` names the mentions Messages must make of it.
#[cfg(test)]
#[test]
#[ignore = "sends a reply to a real message"]
fn replies_to_a_real_message() {
    let guid = std::env::var("SM_MESSAGE_GUID").expect("SM_MESSAGE_GUID");
    let mentions = std::env::var("SM_MENTIONS").unwrap_or_default();
    let mentions: Vec<&str> = mentions.split(',').filter(|m| !m.is_empty()).collect();
    reply(
        &guid,
        &std::env::var("SM_REPLY").expect("SM_REPLY"),
        &mentions,
    )
    .unwrap();
    assert!(
        !accessibility::covered(),
        "the reply thread is closed again"
    );
}

/// `SM_MESSAGE_GUID=<guid> SM_BODY=<text> SM_MENTIONS=<@name>,<@name> cargo test -p sm-messages-automation -- --ignored mentions_people_in_a_real_message`
/// sends that text into the message's conversation with those mentions, and is refused a mention
/// Messages does not make, and one no one meant; use a conversation with yourself. A draft left
/// in that conversation's field in Messages must be there again after.
#[cfg(test)]
#[test]
#[ignore = "sends a real message that mentions people"]
fn mentions_people_in_a_real_message() {
    let guid = std::env::var("SM_MESSAGE_GUID").expect("SM_MESSAGE_GUID");
    let mentions = std::env::var("SM_MENTIONS").expect("SM_MENTIONS");
    let mentions: Vec<&str> = mentions.split(',').collect();
    let draft = with_bubble(&guid, |bubble| {
        Ok(bubble.field().and_then(|field| field.held()))
    });
    let draft = draft.unwrap().expect("the conversation's field").0;
    let unmarked = format!("unmarked {}", mentions[0]);
    for (body, meant) in [
        ("@no-such-person-here hi", &["@no-such-person-here"][..]),
        // A name the text ends with, which Messages would make a mention of only on sending.
        (&unmarked, &[]),
    ] {
        assert_eq!(mention(&guid, body, meant), Err(ActionError::Unavailable));
        assert_eq!(
            accessibility::entry().map(|(held, _)| held).as_ref(),
            Some(&draft),
            "the field is as it was"
        );
    }
    mention(
        &guid,
        &std::env::var("SM_BODY").expect("SM_BODY"),
        &mentions,
    )
    .unwrap();
}

/// `SM_ADDRESSES=<a>,<b> SM_BODY=<text> cargo test -p sm-messages-automation -- --ignored starts_a_real_conversation`
/// leaves a New Message to those addresses waiting, twice, the second time without the wait, and
/// sends that text from it; with `SM_DRY=1`, it stops before sending. Use addresses of your own.
#[cfg(test)]
#[test]
#[ignore = "starts a real conversation"]
fn starts_a_real_conversation() {
    let addresses = std::env::var("SM_ADDRESSES").expect("SM_ADDRESSES");
    let addresses: Vec<&str> = addresses.split(',').collect();
    let waited = Instant::now();
    prepare_conversation(&addresses).unwrap();
    assert!(waited.elapsed() >= QUIET, "a New Message is waited on");
    let again = Instant::now();
    prepare_conversation(&addresses).unwrap();
    assert!(again.elapsed() < QUIET, "one left waiting is not");
    if std::env::var("SM_DRY").is_ok() {
        return;
    }
    start_conversation(&addresses, &std::env::var("SM_BODY").expect("SM_BODY")).unwrap();
}

/// `SM_MESSAGE_GUID=<guid> SM_ADDRESS=<address> cargo test -p sm-messages-automation -- --ignored adds_a_real_member`
/// adds that person to the group the message is in, which everyone in it is told; with
/// `SM_DRY=1`, it waits for Messages' sheet to show them and cancels it, adding no one.
#[cfg(test)]
#[test]
#[ignore = "adds a member to a real group"]
fn adds_a_real_member() {
    let guid = std::env::var("SM_MESSAGE_GUID").expect("SM_MESSAGE_GUID");
    let address = std::env::var("SM_ADDRESS").expect("SM_ADDRESS");
    let out = accessibility::has_window() && !accessibility::hidden();
    let details = accessibility::details();
    if std::env::var("SM_DRY").is_ok() {
        let offered = with_bubble(&guid, |_| {
            let opened = !accessibility::details() && accessibility::toggle_details();
            let offered = member_offered(&address);
            uncover();
            if opened {
                accessibility::toggle_details();
            }
            Ok(offered)
        });
        assert_eq!(offered, Ok(true));
    } else {
        add_member(&guid, &address).unwrap();
    }
    assert!(!accessibility::covered(), "the sheet is closed again");
    assert_eq!(accessibility::hidden(), !out);
    assert!(!out || accessibility::details() == details, "as they were");
}

/// `SM_MESSAGE_GUID=<guid> cargo test -p sm-messages-automation -- --ignored marks_a_real_conversation_read`
/// marks read, in Messages, the conversation that message is in, twice: the second finds it read
/// already. Messages must be left as it was found, hidden when it was.
#[cfg(test)]
#[test]
#[ignore = "marks a real conversation read"]
fn marks_a_real_conversation_read() {
    let guid = std::env::var("SM_MESSAGE_GUID").expect("SM_MESSAGE_GUID");
    let out = accessibility::has_window() && !accessibility::hidden();
    let started = Instant::now();
    mark_read(&guid).unwrap();
    println!("marked in {:?}", started.elapsed());
    let started = Instant::now();
    mark_read(&guid).unwrap();
    println!("found read in {:?}", started.elapsed());
    assert_eq!(accessibility::hidden(), !out);
}

/// With `SM_EDIT=<text>` as well, changes the message's text to that; use a message you sent
/// yourself in the last fifteen minutes, which is how long Messages lets one be edited.
#[cfg(test)]
#[test]
#[ignore = "edits a real message"]
fn edits_a_real_message() {
    let guid = std::env::var("SM_MESSAGE_GUID").expect("SM_MESSAGE_GUID");
    edit(&guid, &std::env::var("SM_EDIT").expect("SM_EDIT")).unwrap();
    assert!(!accessibility::covered(), "the editor is closed again");
}
