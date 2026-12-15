//! Messages.app's interface through the Accessibility API: with `system.rs`, the only `unsafe` code
//! in this crate, each block one Accessibility call.

use std::{
    ffi::c_void,
    ptr::{self, NonNull},
};

use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_application_services::{
    AXError, AXIsProcessTrusted, AXIsProcessTrustedWithOptions, AXUIElement, AXValue, AXValueType,
    kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{
    CFArray, CFAttributedString, CFBoolean, CFDictionary, CFNumber, CFRange, CFRetained, CFString,
    CFType, CGPoint, CGSize, ConcreteType,
};
use objc2_core_graphics::{CGEvent, CGEventFlags};
use objc2_foundation::NSString;

const MESSAGES: &str = "com.apple.MobileSMS";
/// The `AXIdentifier` of Messages' transcript, whose rows hold the message bubbles.
const TRANSCRIPT: &str = "TranscriptCollectionView";
/// The `AXIdentifier` of every bubble in a transcript.
const BUBBLE: &str = "Sticker";
/// The `AXIdentifier` of a message of up to three emoji, which Messages draws large in place of a
/// bubble and never highlights.
const BIG_EMOJI: &str = "BigEmojiIdentifier";
/// The `AXIdentifier` of the text field under a transcript, or under a New Message's recipients.
const ENTRY: &str = "messageBodyField";
/// The `AXIdentifier` of the recipients field of a New Message, and of the sheet a group's Add opens.
const TO: &str = "To:";
/// The attribute Messages gives the text of a mention it made in a field: the `@name` it was typed as.
const MENTION: &str = "__kIMMentionOriginalTextMention";
/// The attribute that holds the `@name` of a mention Messages will make on sending: a name the
/// text ends with, left as typed until then. On a mention already made it is empty.
const PENDING: &str = "__kIMMentionAttributeName";
/// The `AXIdentifier` of the button over a transcript that shows its conversation's details, or
/// hides them.
const TITLE: &str = "ConversationTitle";
/// The `AXIdentifier` of the heading of a conversation's details, while they show.
const DETAILS: &str = "DetailsHeaderTitle";
/// The `AXIdentifier` of each member a group's details list; the Add after them opens a sheet.
const MEMBER: &str = "AvatarView-GroupParticipant";
/// The `AXIdentifier` of the button beside a recipients field that shows Messages' contacts.
const CONTACTS: &str = "ComposeRecipientAddButton";
/// The `AXIdentifier` of the list of conversations beside the transcript, whose rows are its
/// conversations and which selects the one the window shows.
const CONVERSATIONS: &str = "ConversationList";
/// A window's place and size, in the order they are set.
const FRAME: [&str; 2] = ["AXPosition", "AXSize"];
/// How far inside the frontmost window's frame Messages' window is put: its smallest (672 wide)
/// then still fits inside Supermessage's smallest (720).
const INSET: f64 = 24.0;
/// Seconds a call on Messages' application element (its windows, its focused element) waits for
/// Messages before failing; calls on the elements under it wait the system's default.
const MESSAGING_TIMEOUT: f32 = 1.0;
/// Virtual key codes.
pub(crate) const RETURN: u16 = 36;
pub(crate) const ESCAPE: u16 = 53;

/// Whether this app may drive other apps' interfaces; `prompt` shows the system prompt once when it
/// may not.
#[allow(unsafe_code)]
pub(crate) fn trusted(prompt: bool) -> bool {
    if !prompt {
        // SAFETY: takes no arguments.
        return unsafe { AXIsProcessTrusted() };
    }
    // SAFETY: the key is the framework's constant for the prompt option.
    let key: &CFString = unsafe { kAXTrustedCheckOptionPrompt };
    let options = CFDictionary::<CFString, CFBoolean>::from_slices(&[key], &[CFBoolean::new(true)]);
    // SAFETY: `options` is a valid dictionary of the documented key and a boolean.
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) }
}

/// One message bubble in Messages' transcript.
pub(crate) struct Bubble(CFRetained<AXUIElement>);

/// How a bubble reads (`Bubble::reading`).
pub(crate) type Reading = [Option<String>; 4];

impl Bubble {
    /// Its actions' raw names, e.g. `Name:Heart\nTarget:0x0\nSelector:(null)`.
    pub(crate) fn actions(&self) -> Vec<String> {
        actions(&self.0)
    }

    pub(crate) fn perform(&self, raw_name: &str) -> bool {
        perform(&self.0, raw_name)
    }

    /// How Messages describes it: who sent it, its text, each tapback on it, and when.
    pub(crate) fn description(&self) -> String {
        string(&self.0, "AXDescription").unwrap_or_default()
    }

    /// Its text; `None` for a bubble that holds none, such as a photo's.
    pub(crate) fn text(&self) -> Option<String> {
        let parts = children(&self.0, "AXChildren");
        parts.iter().find_map(|part| string(part, "AXValue"))
    }

    /// How it reads: what it is drawn as, its text, and who sent it and when, to the minute. Those
    /// are the ends of its description, whose middle words its tapbacks one way in its thread and
    /// another in its conversation.
    fn reading(&self) -> Reading {
        let description = self.description();
        let (from, at) = (
            description.split(", ").next(),
            description.rsplit(", ").next(),
        );
        let kind = string(&self.0, "AXIdentifier");
        [
            kind,
            self.text(),
            from.map(str::to_owned),
            at.map(str::to_owned),
        ]
    }

    /// The text field under the transcript this bubble is in: its own window's, whatever other
    /// windows Messages has.
    pub(crate) fn field(&self) -> Option<Field> {
        let window = attribute::<AXUIElement>(&self.0, "AXWindow")?;
        find(&window, &has("AXIdentifier", ENTRY)).map(Field)
    }

    /// The row of the conversation this bubble is in: the one row the list of conversations in
    /// its own window selects, which is the conversation that window shows. `None` while that
    /// list selects none of its rows, or Messages does not answer.
    pub(crate) fn conversation(&self) -> Option<Conversation> {
        let window = attribute::<AXUIElement>(&self.0, "AXWindow")?;
        let list = find(&window, &has("AXIdentifier", CONVERSATIONS))?;
        let selected = |row: &CFRetained<AXUIElement>| {
            attribute::<CFBoolean>(row, "AXSelected").is_some_and(|selected| selected.as_bool())
        };
        only(children(&list, "AXChildren").into_iter().filter(selected)).map(Conversation)
    }
}

/// One conversation's row in Messages' list of conversations, whose named actions are the items
/// of its menu there (`Pin`, `Mark as Read` or `Mark as Unread`, `Hide Alerts`, …).
pub(crate) struct Conversation(CFRetained<AXUIElement>);

impl Conversation {
    /// Its actions' raw names, as a bubble's are.
    pub(crate) fn actions(&self) -> Vec<String> {
        actions(&self.0)
    }

    pub(crate) fn perform(&self, raw_name: &str) -> bool {
        perform(&self.0, raw_name)
    }
}

/// An element's actions' raw names.
#[allow(unsafe_code)]
fn actions(element: &AXUIElement) -> Vec<String> {
    let mut names: *const CFArray = ptr::null();
    // SAFETY: `names` is a valid pointer to write the copied array to.
    let error = unsafe { element.copy_action_names(NonNull::from(&mut names)) };
    let Some(names) = NonNull::new(names.cast_mut()).filter(|_| error == AXError::Success) else {
        return Vec::new();
    };
    // SAFETY: the copy rule hands this function the array's single retain, an array of strings.
    let names: CFRetained<CFArray<CFString>> = unsafe { CFRetained::from_raw(names.cast()) };
    names.iter().map(|name| name.to_string()).collect()
}

/// A text field of Messages that a message is typed in.
pub(crate) struct Field(CFRetained<AXUIElement>);

impl Field {
    /// What it holds, and whether it has Messages' keyboard focus; `None` while it cannot be read.
    pub(crate) fn held(&self) -> Option<(Typed, bool)> {
        let focused =
            attribute::<CFBoolean>(&self.0, "AXFocused").is_some_and(|focused| focused.as_bool());
        Some((typed(&self.0)?, focused))
    }

    /// Replaces its text.
    pub(crate) fn set(&self, text: &str) -> bool {
        set(&self.0, "AXValue", &CFString::from_str(text))
    }
}

/// The bubble Messages highlights, which it does for about a second after opening a message by
/// its link; `None` while it highlights none, or is not running.
pub(crate) fn highlighted() -> Option<Bubble> {
    let transcripts = windows()
        .into_iter()
        .filter_map(|window| transcript(&window));
    let bubbles = transcripts.flat_map(|transcript| children(&transcript, "AXChildren"));
    let bubbles = bubbles.flat_map(|row| children(&row, "AXChildren"));
    bubbles
        .into_iter()
        .find(|bubble| {
            attribute::<CFBoolean>(bubble, "AXSelected").is_some_and(|selected| selected.as_bool())
        })
        .map(Bubble)
}

/// How the one message of a shown reply thread reads; `None` until a thread shows, and for a
/// thread of several messages.
pub(crate) fn alone() -> Option<Reading> {
    only(bubbles(&thread()?.1)).map(|bubble| bubble.reading())
}

/// The one bubble of the conversation shown that reads as `reading`; `None` when none does, or
/// several do.
pub(crate) fn reads(reading: &Reading) -> Option<Bubble> {
    let shown = windows().iter().find_map(|window| transcript(window));
    let shown = shown.filter(|transcript| !is_thread(transcript))?;
    only(bubbles(&shown).filter(|bubble| bubble.reading() == *reading))
}

/// The item, when there is exactly one.
pub(crate) fn only<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    items.next().filter(|_| items.next().is_none())
}

/// A transcript's messages, in its order: its bubbles and the large emoji drawn in place of one.
fn bubbles(transcript: &AXUIElement) -> impl Iterator<Item = Bubble> {
    let rows = children(transcript, "AXChildren").into_iter();
    let parts = rows.flat_map(|row| children(&row, "AXChildren"));
    let is_message = |part: &CFRetained<AXUIElement>| {
        [BUBBLE, BIG_EMOJI]
            .iter()
            .any(|kind| has("AXIdentifier", kind)(part))
    };
    parts.filter(is_message).map(Bubble)
}

/// Whether Messages answers with a window and highlights no bubble; `false` while it is not
/// running or does not answer, when a highlight may still come.
pub(crate) fn unhighlighted() -> bool {
    has_window() && highlighted().is_none()
}

/// Whether something covers the transcript in Messages' window, or a message in it is being
/// edited: a reply thread, its tapback overlay, its emoji picker, or a message's editor, each of
/// which one Escape closes, or the sheet a group's Add opens, which `cancel_adding` closes.
pub(crate) fn covered() -> bool {
    let windows = windows();
    !windows.is_empty()
        && (sheet().is_some()
            || editor(&beside_transcript()).is_some()
            || !windows.iter().any(|window| {
                transcript(window).is_some_and(|transcript| !is_thread(&transcript))
                    || find(window, &has("AXIdentifier", TO)).is_some()
            }))
}

/// The message a shown reply thread answers, its first bubble; `None` until a thread shows it.
pub(crate) fn thread_bubble() -> Option<Bubble> {
    bubbles(&thread()?.1).next()
}

/// What the field under a shown reply thread holds; `None` while none shows or it cannot be read.
pub(crate) fn reply_text() -> Option<Typed> {
    reply_field().and_then(|field| typed(&field))
}

/// Replaces that field's text.
#[allow(unsafe_code)]
pub(crate) fn set_reply_text(text: &str) -> bool {
    reply_field().is_some_and(|field| set(&field, "AXValue", &CFString::from_str(text)))
}

/// The text in the editor of the message being edited, while its field has Messages' keyboard
/// focus; empty once Messages shows its transcript with no editor, and `None` while an editor is
/// closing (its field loses the focus first, and keeps its text) or Messages does not answer.
pub(crate) fn edit_text() -> Option<String> {
    let beside = beside_transcript();
    let Some(editor) = editor(&beside) else {
        let read = beside
            .iter()
            .any(|element| has("AXIdentifier", TRANSCRIPT)(element));
        return read.then(String::new);
    };
    let field = children(editor, "AXChildren").into_iter().next()?;
    let focused =
        attribute::<CFBoolean>(&field, "AXFocused").is_some_and(|focused| focused.as_bool());
    string(&field, "AXValue").filter(|_| focused)
}

/// Replaces that editor's text.
pub(crate) fn set_edit_text(text: &str) -> bool {
    let field = editor(&beside_transcript())
        .and_then(|editor| children(editor, "AXChildren").into_iter().next());
    field.is_some_and(|field| set(&field, "AXValue", &CFString::from_str(text)))
}

/// What a New Message shows: each recipient's description, in order ("Name, address", or
/// "address, Not registered"), and the line naming the service it sends with, under its field
/// (beside the recipients in the sheet a group's Add opens, which has no field). `None` while no
/// New Message shows, as when Messages shows an existing conversation instead.
pub(crate) fn compose() -> Option<(Vec<String>, Option<String>)> {
    let to = in_windows(&has("AXIdentifier", TO))?;
    let row = attribute::<AXUIElement>(&to, "AXParent")?;
    let row = children(&row, "AXChildren");
    let described = |role| {
        move |element: &CFRetained<AXUIElement>| {
            string(element, "AXDescription").filter(|_| has("AXRole", role)(element))
        }
    };
    let recipients = row.iter().filter_map(described("AXPopUpButton")).collect();
    let entry = entry_field().and_then(|field| attribute::<AXUIElement>(&field.0, "AXParent"));
    let below = entry.and_then(|view| attribute::<AXUIElement>(&view, "AXParent"));
    let lines = below.map_or(row, |below| children(&below, "AXChildren"));
    let service = lines.iter().find_map(described("AXStaticText"));
    Some((recipients, service))
}

/// Whether Messages shows its conversation's details, beside the transcript.
pub(crate) fn details() -> bool {
    in_windows(&has("AXIdentifier", DETAILS)).is_some()
}

/// Shows the details of the conversation Messages shows, or hides them: its title, pressed.
pub(crate) fn toggle_details() -> bool {
    in_windows(&has("AXIdentifier", TITLE)).is_some_and(|title| perform(&title, "AXPress"))
}

/// Presses the Add after the members a group's details list, which opens the sheet people are
/// added from. `false` while no details list members with one: they do not show yet, or are
/// those of a conversation of two, which have neither.
pub(crate) fn add_member() -> bool {
    let member = in_windows(&has("AXIdentifier", MEMBER));
    let list = member.and_then(|member| attribute::<AXUIElement>(&member, "AXParent"));
    let beside = list.map_or_else(Vec::new, |list| children(&list, "AXChildren"));
    let add = beside.iter().find(|element| button("Add")(element));
    add.is_some_and(|add| perform(add, "AXPress"))
}

/// What that sheet shows, as `compose` reads a New Message; `None` while none shows.
pub(crate) fn adding() -> Option<(Vec<String>, Option<String>)> {
    sheet().and_then(|_| compose())
}

/// Replaces the text typed in that sheet's recipients field. Messages makes a recipient of it
/// once its contacts are shown (`toggle_contacts`); it takes no key there in the background.
pub(crate) fn set_member(address: &str) -> bool {
    let to = sheet().and_then(|sheet| find(&sheet, &has("AXIdentifier", TO)));
    to.is_some_and(|to| set(&to, "AXValue", &CFString::from_str(address)))
}

/// Shows Messages' contacts from that sheet, or closes them: the button beside its recipients.
pub(crate) fn toggle_contacts() -> bool {
    press_in_sheet(&has("AXIdentifier", CONTACTS))
}

/// Whether those contacts show: a popover no window lists, which takes Messages' keyboard focus
/// from the sheet's field.
pub(crate) fn contacts() -> bool {
    sheet().is_some() && !focused().is_some_and(|focused| has("AXIdentifier", TO)(&focused))
}

/// Presses that sheet's Add, which adds the recipients it shows to the group.
pub(crate) fn confirm_adding() -> bool {
    press_in_sheet(&button("Add"))
}

/// Closes that sheet with no one added, a step a call: its contacts while they show, then its
/// Cancel. `false` while no sheet shows.
pub(crate) fn cancel_adding() -> bool {
    match contacts() {
        true => toggle_contacts(),
        false => press_in_sheet(&button("Cancel")),
    }
}

fn press_in_sheet(matches: &impl Fn(&AXUIElement) -> bool) -> bool {
    let found = sheet().and_then(|sheet| find(&sheet, matches));
    found.is_some_and(|element| perform(&element, "AXPress"))
}

/// The sheet over Messages' window; what the window itself holds is not listed while one shows.
fn sheet() -> Option<CFRetained<AXUIElement>> {
    let mut over = windows()
        .into_iter()
        .flat_map(|window| children(&window, "AXChildren"));
    over.find(|element| has("AXRole", "AXSheet")(element))
}

/// The first element in Messages' windows that `matches`.
fn in_windows(matches: &impl Fn(&AXUIElement) -> bool) -> Option<CFRetained<AXUIElement>> {
    windows().iter().find_map(|window| find(window, matches))
}

/// Whether an element is the button described `name`, and can be pressed.
fn button<'a>(name: &'a str) -> impl Fn(&AXUIElement) -> bool + 'a {
    move |element| {
        has("AXDescription", name)(element)
            && has("AXRole", "AXButton")(element)
            && attribute::<CFBoolean>(element, "AXEnabled").is_none_or(|enabled| enabled.as_bool())
    }
}

/// What the field of Messages' window holds, under a New Message's recipients or a transcript,
/// and whether it has Messages' keyboard focus; `None` while none shows or it cannot be read.
pub(crate) fn entry() -> Option<(Typed, bool)> {
    entry_field()?.held()
}

/// Replaces that field's text.
pub(crate) fn set_entry_text(text: &str) -> bool {
    entry_field().is_some_and(|field| field.set(text))
}

fn entry_field() -> Option<Field> {
    let windows = windows();
    let mut fields = windows
        .iter()
        .filter_map(|window| find(window, &has("AXIdentifier", ENTRY)));
    fields.next().map(Field)
}

/// What a text field holds, as it was typed: its text, each mention Messages made of it back as
/// the `@name` it was made from, and the `@name`s of its mentions in order, those Messages will
/// make on sending included.
pub(crate) type Typed = (String, Vec<String>);

/// What a text field holds. Messages shows a mention it made as the person's name alone, in runs
/// that carry what was typed, and leaves a name the text ends with as typed, in runs that carry
/// the `@name` it will make a mention of. An empty field has no `AXValue`, so its character count
/// is what tells it from one that does not answer.
#[allow(unsafe_code)]
fn typed(field: &AXUIElement) -> Option<Typed> {
    let length = attribute::<CFNumber>(field, "AXNumberOfCharacters")?.as_i64()?;
    if length == 0 {
        return Some(Typed::default());
    }
    let all = CFRange {
        location: 0,
        length: isize::try_from(length).ok()?,
    };
    // SAFETY: the pointer is to a value of the type named with it.
    let all = unsafe { AXValue::new(AXValueType::CFRange, NonNull::from(&all).cast()) }?;
    let mut value: *const CFType = ptr::null();
    // SAFETY: `value` is a valid pointer to write the copied value to.
    let error = unsafe {
        field.copy_parameterized_attribute_value(
            &CFString::from_str("AXAttributedStringForRange"),
            &all,
            NonNull::from(&mut value),
        )
    };
    let value = NonNull::new(value.cast_mut()).filter(|_| error == AXError::Success)?;
    // SAFETY: the copy rule hands this function the value's single retain.
    let shown = unsafe { CFRetained::<CFType>::from_raw(value) };
    let shown = shown.downcast::<CFAttributedString>().ok()?;
    let units: Vec<u16> = shown.string()?.to_string().encode_utf16().collect();
    let (mut text, mut mentions) = Typed::default();
    // The mention the run before was part of: one mention can come as several runs.
    let mut last = None;
    let mut at = 0;
    while at < shown.length() {
        let mut run = CFRange {
            location: at,
            length: 0,
        };
        // SAFETY: `at` is inside the string, and `run` is a valid pointer to write its range to.
        let attributes = unsafe { shown.attributes(at, &mut run) }?;
        // SAFETY: an attributed string's attributes are named by strings, and are CF objects.
        let attributes = unsafe { attributes.cast_unchecked::<CFString, CFType>() };
        let named = |name| {
            let value = attributes.get(&CFString::from_str(name))?;
            let value = value.downcast::<CFString>().ok()?.to_string();
            (!value.is_empty()).then_some(value)
        };
        let made = named(MENTION);
        let mention = made.clone().or_else(|| named(PENDING));
        let end = usize::try_from(run.location + run.length).ok()?;
        match made {
            Some(typed) if last != mention => text.push_str(&typed),
            Some(_) => {}
            None => text.push_str(&String::from_utf16_lossy(units.get(at as usize..end)?)),
        }
        mentions.extend(mention.clone().filter(|_| last != mention));
        last = mention;
        at = isize::try_from(end).ok().filter(|end| *end > at)?;
    }
    Some((text, mentions))
}

/// Messages' window, the frame it had, and the one that keeps it behind the frontmost window.
pub(crate) struct Tucked {
    window: CFRetained<AXUIElement>,
    was: [Option<CFRetained<AXValue>>; 2],
    behind: Option<[CFRetained<AXValue>; 2]>,
}

impl Tucked {
    /// Puts the window inside the frame of the frontmost window, the one it lands right behind
    /// once shown, so that nothing of it is seen. `true` once Messages has the window out: one
    /// never shown since Messages started comes out in its own frame whatever it was given
    /// before, so it needs this once more then.
    pub(crate) fn tuck(&self) -> bool {
        let out = has("AXSubrole", "AXStandardWindow")(&self.window);
        for (name, value) in FRAME.iter().zip(self.behind.iter().flatten()) {
            set(&self.window, name, value);
        }
        out
    }

    /// Gives the window the frame it had.
    pub(crate) fn restore(&self) {
        for (name, value) in FRAME.iter().zip(self.was.iter().flatten()) {
            set(&self.window, name, value);
        }
    }
}

/// Hidden Messages' window, tucked behind the frontmost one. `None` when Messages is not hidden
/// or has no window: one the reader has out is theirs to place.
pub(crate) fn tucked() -> Option<Tucked> {
    let window = windows().into_iter().next().filter(|_| hidden())?;
    let was = FRAME.map(|name| attribute::<AXValue>(&window, name));
    let behind = front_frame();
    let tucked = Tucked {
        window,
        was,
        behind,
    };
    tucked.tuck();
    Some(tucked)
}

/// Whether Messages has a window, out or hidden; it runs with none once its window is closed.
pub(crate) fn has_window() -> bool {
    !windows().is_empty()
}

/// Whether Messages runs hidden, as after its Hide command: its window is then not on screen.
pub(crate) fn hidden() -> bool {
    app(NSRunningApplication::isHidden) == Some(true)
}

/// Hides Messages, or shows it again without bringing it forward.
pub(crate) fn set_hidden(hidden: bool) {
    app(|app| if hidden { app.hide() } else { app.unhide() });
}

/// The place and size of the frontmost app's focused window, `INSET` in from each edge.
#[allow(unsafe_code)]
fn front_frame() -> Option<[CFRetained<AXValue>; 2]> {
    let front = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    // SAFETY: any pid is valid to ask about; a stale one only fails the next call.
    let app = unsafe { AXUIElement::new_application(front.processIdentifier()) };
    let window = attribute::<AXUIElement>(&app, "AXFocusedWindow")?;
    let (mut origin, mut size) = (CGPoint::ZERO, CGSize::ZERO);
    let read = |name, kind, to: NonNull<c_void>| {
        // SAFETY: `to` points to a value of the type `kind` names.
        attribute::<AXValue>(&window, name).is_some_and(|value| unsafe { value.value(kind, to) })
    };
    if !(read(
        FRAME[0],
        AXValueType::CGPoint,
        NonNull::from(&mut origin).cast(),
    ) && read(
        FRAME[1],
        AXValueType::CGSize,
        NonNull::from(&mut size).cast(),
    )) {
        return None;
    }
    origin = CGPoint::new(origin.x + INSET, origin.y + INSET);
    size = CGSize::new(size.width - 2.0 * INSET, size.height - 2.0 * INSET);
    // SAFETY: each pointer is to a value of the type named with it.
    let origin = unsafe { AXValue::new(AXValueType::CGPoint, NonNull::from(&origin).cast()) };
    // SAFETY: as above.
    let size = unsafe { AXValue::new(AXValueType::CGSize, NonNull::from(&size).cast()) };
    Some([origin?, size?])
}

/// Presses the emoji `is_wanted` accepts in Messages' emoji picker; `false` while the picker does
/// not show, or lists no such emoji. The press itself reports a failure when it opens the chooser
/// of skin tones, where Messages then waits, so what it reports is not passed on.
pub(crate) fn pick_emoji(is_wanted: impl Fn(&str) -> bool) -> bool {
    let button = picker().and_then(|picker| find(&picker, &emoji_button(is_wanted)));
    button.is_some_and(|button| {
        perform(&button, "AXPress");
        true
    })
}

/// Presses the emoji `is_wanted` accepts in the chooser of skin tones, which Messages shows for
/// an emoji pressed in its picker that has tones and none chosen yet: a window of its own whose
/// children are the emoji in each tone. `false` while none shows.
pub(crate) fn pick_tone(is_wanted: impl Fn(&str) -> bool) -> bool {
    let is_wanted = emoji_button(is_wanted);
    let mut tones = windows()
        .into_iter()
        .flat_map(|window| children(&window, "AXChildren"));
    tones
        .find(|tone| is_wanted(tone))
        .is_some_and(|tone| perform(&tone, "AXPress"))
}

/// Whether Messages' emoji picker shows; it closes once an emoji is left as a tapback.
pub(crate) fn picking() -> bool {
    picker().is_some()
}

/// Whether an element is a button for an emoji `is_wanted` accepts.
fn emoji_button(is_wanted: impl Fn(&str) -> bool) -> impl Fn(&AXUIElement) -> bool {
    move |element| {
        string(element, "AXDescription").is_some_and(|emoji| is_wanted(&emoji))
            && has("AXRole", "AXButton")(element)
    }
}

/// Presses a key in Messages, which takes Return and Escape (but no typing) in the background,
/// without the modifiers held at the keyboard.
pub(crate) fn press(key: u16) {
    let Some(pid) = pid() else { return };
    for down in [true, false] {
        let event = CGEvent::new_keyboard_event(None, key, down);
        CGEvent::set_flags(event.as_deref(), CGEventFlags::empty());
        CGEvent::post_to_pid(pid, event.as_deref());
    }
}

/// Messages' emoji picker: the popover that holds the keyboard focus while it shows.
fn picker() -> Option<CFRetained<AXUIElement>> {
    let mut element = focused()?;
    while !has("AXRole", "AXPopover")(&element) {
        element = attribute::<AXUIElement>(&element, "AXParent")?;
    }
    Some(element)
}

/// The element with Messages' keyboard focus.
fn focused() -> Option<CFRetained<AXUIElement>> {
    messages().and_then(|app| attribute::<AXUIElement>(&app, "AXFocusedUIElement"))
}

/// A window showing a reply thread, with the thread's transcript.
fn thread() -> Option<(CFRetained<AXUIElement>, CFRetained<AXUIElement>)> {
    windows().into_iter().find_map(|window| {
        let transcript = transcript(&window).filter(|transcript| is_thread(transcript))?;
        Some((window, transcript))
    })
}

/// A reply thread's transcript starts with the button that dismisses it; a conversation's, with a row.
fn is_thread(transcript: &AXUIElement) -> bool {
    children(transcript, "AXChildren")
        .first()
        .is_some_and(|first| has("AXRole", "AXButton")(first))
}

fn reply_field() -> Option<CFRetained<AXUIElement>> {
    find(&thread()?.0, &has("AXIdentifier", ENTRY))
}

/// What Messages shows in one group with its transcript: the transcript, the field under it,
/// and a message's editor while one is being edited. Empty while Messages does not answer.
fn beside_transcript() -> Vec<CFRetained<AXUIElement>> {
    let transcript = windows().iter().find_map(|window| transcript(window));
    let group = transcript.and_then(|transcript| attribute::<AXUIElement>(&transcript, "AXParent"));
    group.map_or_else(Vec::new, |group| children(&group, "AXChildren"))
}

/// The editor among `beside_transcript`: the bubble of the message being edited, which Messages
/// lifts out of the transcript to beside it, its one child the field holding the text.
fn editor(beside: &[CFRetained<AXUIElement>]) -> Option<&CFRetained<AXUIElement>> {
    beside
        .iter()
        .find(|element| has("AXIdentifier", BUBBLE)(element))
}

fn transcript(window: &AXUIElement) -> Option<CFRetained<AXUIElement>> {
    find(window, &has("AXIdentifier", TRANSCRIPT))
}

/// Messages' windows. While the screen is locked it lists itself as its one window, a child of
/// itself that a walk would never get out of, so only real windows count.
fn windows() -> Vec<CFRetained<AXUIElement>> {
    let mut windows = messages().map_or_else(Vec::new, |app| children(&app, "AXWindows"));
    windows.retain(|window| has("AXRole", "AXWindow")(window));
    windows
}

#[allow(unsafe_code)]
fn messages() -> Option<CFRetained<AXUIElement>> {
    // SAFETY: any pid is valid to ask about; a stale one only fails later calls.
    let app = unsafe { AXUIElement::new_application(pid()?) };
    // SAFETY: `app` is a valid element; a failure leaves the default timeout.
    unsafe { app.set_messaging_timeout(MESSAGING_TIMEOUT) };
    Some(app)
}

/// Messages' process, while it runs.
fn pid() -> Option<i32> {
    app(NSRunningApplication::processIdentifier)
}

/// Asks Messages' process `what` while it runs, found anew each time: what one found earlier
/// reports is brought up to date only as the main run loop runs.
fn app<T>(what: impl FnOnce(&NSRunningApplication) -> T) -> Option<T> {
    let name = NSString::from_str(MESSAGES);
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&name);
    running.firstObject().map(|app| what(&app))
}

/// Sets an element's attribute; `false` when the app it belongs to refuses.
#[allow(unsafe_code)]
fn set(element: &AXUIElement, name: &str, value: &CFType) -> bool {
    // SAFETY: the name and the value are valid; the app decides whether it takes the value.
    unsafe { element.set_attribute_value(&CFString::from_str(name), value) == AXError::Success }
}

#[allow(unsafe_code)]
fn perform(element: &AXUIElement, action: &str) -> bool {
    // SAFETY: the action is a valid string; Messages decides what it does.
    unsafe { element.perform_action(&CFString::from_str(action)) == AXError::Success }
}

/// The first element under `element`, depth first, that `matches`.
fn find(
    element: &AXUIElement,
    matches: &impl Fn(&AXUIElement) -> bool,
) -> Option<CFRetained<AXUIElement>> {
    children(element, "AXChildren")
        .into_iter()
        .find_map(|child| {
            if matches(&child) {
                Some(child)
            } else {
                find(&child, matches)
            }
        })
}

/// Whether an element's string attribute `name` is `value`.
fn has<'a>(name: &'a str, value: &'a str) -> impl Fn(&AXUIElement) -> bool + 'a {
    move |element| string(element, name).as_deref() == Some(value)
}

fn string(element: &AXUIElement, name: &str) -> Option<String> {
    attribute::<CFString>(element, name).map(|value| value.to_string())
}

#[allow(unsafe_code)]
fn children(element: &AXUIElement, name: &str) -> Vec<CFRetained<AXUIElement>> {
    let Some(array) = attribute::<CFArray>(element, name) else {
        return Vec::new();
    };
    // SAFETY: every element of a CFArray is a CF object.
    let array = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(array) };
    array
        .iter()
        .filter_map(|child| child.downcast::<AXUIElement>().ok())
        .collect()
}

/// The attribute's value when it is a `T`.
#[allow(unsafe_code)]
fn attribute<T: ConcreteType>(element: &AXUIElement, name: &str) -> Option<CFRetained<T>> {
    let mut value: *const CFType = ptr::null();
    // SAFETY: `value` is a valid pointer to write the copied value to.
    let error = unsafe {
        element.copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut value))
    };
    let value = NonNull::new(value.cast_mut()).filter(|_| error == AXError::Success)?;
    // SAFETY: the copy rule hands this function the value's single retain.
    let value: CFRetained<CFType> = unsafe { CFRetained::from_raw(value) };
    value.downcast::<T>().ok()
}
