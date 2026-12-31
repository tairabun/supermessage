import { useEffect, useRef, type KeyboardEvent, type ReactNode } from "react";
import { Button, TextArea, TextField } from "react-aria-components";
import type { AttachmentId, GroupEvent_Serialize as GroupEvent, LinkId, MessageView_Serialize as MessageView } from "../../../bindings";
import { marked } from "../../../ui";
import { useTimeZone } from "../../shell";
import { formatAddresses, formatDivider, personName } from "../format";
import { openAttachment, openLink } from "../queries";
import { AttachmentTile } from "./AttachmentTile";
import { AudioMessage, isAudioMessage, toggleAudioMessage } from "./AudioMessage";
import { Avatar } from "./Avatar";
import styles from "./MessageBubble.module.css";
import { ReactionRow } from "./ReactionRow";

/** Messages more than an hour apart get a time between them, as in Messages. */
const DIVIDER_GAP_MS = 3_600_000;

/** Whether a time is shown above `message`: it is the oldest there is, or the previous one is over an hour older. */
export const startsDay = (message: MessageView, previous: MessageView | undefined, oldest = false): boolean =>
  previous ? message.sent_at - previous.sent_at > DIVIDER_GAP_MS : oldest;

/** Whether `message` starts a run of bubbles from one sender, so a group names who sent it. */
export const startsRun = (message: MessageView, previous: MessageView | undefined): boolean =>
  previous === undefined ||
  previous.event != null ||
  previous.from_me !== message.from_me ||
  previous.sender?.participant !== message.sender?.participant ||
  startsDay(message, previous);

/** A part's key within its message (`Part.key`, `data-part`): the text, or an attachment or link by id. */
const KEY = { text: "text", attachment: (id: AttachmentId) => `a${id}`, link: (id: LinkId) => `l${id}` };

/** A part of a message that ↑ and ↓ select on their own; `open` is what ⌘Return opens, if anything. */
export interface Part {
  key: string;
  open?: () => void;
}

/** An edit of a message's text: `save` sends what was typed, `cancel` ends it, and neither happens while it is `saving`. */
interface Edit {
  saving: boolean;
  save: (body: string) => void;
  cancel: () => void;
}

/**
 * A message's text as a field in its bubble's place, between Cancel edit and Send edit, as Messages
 * draws an edit. It takes focus with the caret after the text, a frame late: the menu that opened
 * it keeps focus until it has closed. Return sends the edit and Escape cancels it: plain keys
 * only, never one an input method takes, and never a held one, so the Return that chose Edit
 * sends nothing. While the edit is `saving` the text is read-only and neither key acts.
 */
function Editor({ body, saving, save, cancel }: Edit & { body: string }) {
  const field = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const frame = requestAnimationFrame(() => {
      field.current?.focus();
      field.current?.setSelectionRange(body.length, body.length);
    });
    return () => cancelAnimationFrame(frame);
  }, []);
  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    const { key, nativeEvent } = event;
    if (saving || event.shiftKey || event.altKey || event.metaKey || event.ctrlKey || event.repeat || nativeEvent.isComposing || nativeEvent.keyCode === 229) return;
    if (key === "Enter") save(event.currentTarget.value);
    else if (key === "Escape") cancel();
    else return;
    event.preventDefault();
  };
  return (
    <div className={styles.editor}>
      <Button aria-label="Cancel edit" className={styles.cancel} isDisabled={saving} onPress={cancel}>
        ✕
      </Button>
      <TextField aria-label="Edit message" className={styles.field} defaultValue={body} isReadOnly={saving}>
        <TextArea ref={field} rows={1} data-part={KEY.text} onKeyDown={onKeyDown} />
      </TextField>
      <Button aria-label="Send edit" className={styles.save} isDisabled={saving} onPress={() => save(field.current!.value)}>
        <svg viewBox="0 0 12 12" aria-hidden="true">
          <path d="m2.5 6.5 2.5 2.5 4.5-5.5" />
        </svg>
      </Button>
    </div>
  );
}

/** The body the bubble shows: none when it is only a link, which shows as its card. */
const shownBody = (message: MessageView): string | null => (message.links.some((link) => link.url === message.body?.trim()) ? null : message.body);

/** The attachments the bubble shows: a link preview's own data file is not one the reader sent or received. */
const shownAttachments = (message: MessageView) => message.attachments.filter((attachment) => !attachment.name?.endsWith(".pluginPayloadAttachment"));

/**
 * What ↑ and ↓ select, one at a time and in order: the text (the body, or the unsent note), then each
 * attachment and each link. Nothing else is a part, so a message showing none of these has none.
 */
export function partsOf(message: MessageView): Part[] {
  if (message.state === "Unsent") return [{ key: KEY.text }];
  return [
    ...(shownBody(message) !== null ? [{ key: KEY.text }] : []),
    ...shownAttachments(message).map((attachment) => ({ key: KEY.attachment(attachment.id), open: () => (isAudioMessage(attachment) ? toggleAudioMessage : openAttachment)(attachment.id) })),
    ...message.links.map((link) => ({ key: KEY.link(link.id), open: () => openLink(link.id) })),
  ];
}

function eventText(event: GroupEvent, actor: string): string {
  if (event === "PhotoChanged") return `${actor} changed the group photo.`;
  if (event.Renamed) return event.Renamed.name ? `${actor} named the conversation “${event.Renamed.name}”.` : `${actor} removed the name from the conversation.`;
  if (event.MemberAdded) return `${actor} added ${formatAddresses(event.MemberAdded.address)} to the conversation.`;
  if (event.MemberRemoved) return `${actor} removed ${formatAddresses(event.MemberRemoved.address)} from the conversation.`;
  return `${formatAddresses(event.MemberLeft.address)} left the conversation.`;
}

/**
 * One timeline entry, drawn as Messages draws it: an optional time above, then a centered notice for
 * a group event, or a bubble on the sender's side (blue for iMessage, green for a text message, gray
 * for a received one) with the reply it answers, its text (or "Unsent message"; each person it
 * mentions in bold), attachments, links,
 * tapbacks on its corner, an edited marker, and `receipt` under the user's latest message. A run of
 * bubbles from one sender ends in a tail; in a group it starts with the sender's name and ends beside
 * their picture. `previous` and `next` are its neighbors in the timeline; `showTime` puts its time at
 * the row's trailing edge (Show Times). `selected` is the key of the one part ↑ and ↓ have selected
 * (`partsOf`), which is shaded here alone. While `edit` is set, its text is a field to change it in. With
 * `onThread`, which shows its thread, the thread's replies are counted in a link.
 */
export function MessageBubble({
  message,
  previous,
  next,
  group,
  oldest = false,
  receipt,
  selected,
  showTime = false,
  edit,
  onThread,
  text,
}: {
  message: MessageView;
  previous?: MessageView;
  next?: MessageView;
  group: boolean;
  oldest?: boolean;
  receipt?: string;
  selected?: string;
  showTime?: boolean;
  edit?: Edit;
  onThread?: () => void;
  /** The message's text as its bubble shows it, where that is more than its body with its mentions. */
  text?: ReactNode;
}) {
  const sender = message.from_me ? "You" : message.sender ? personName(message.sender) : "Unknown";
  const [day, time] = formatDivider(message.sent_at, useTimeZone());
  const divider = startsDay(message, previous, oldest) && (
    <time className={styles.divider} dateTime={new Date(message.sent_at).toISOString()}>
      <strong>{day}</strong> {time}
    </time>
  );
  if (message.event) {
    return (
      <>
        {divider}
        <p className={styles.notice} role="note">
          {eventText(message.event, sender)}
        </p>
      </>
    );
  }
  const unsent = message.state === "Unsent";
  // As Messages shows them: a reply names what it answers once, not on every bubble of the thread; a
  // thread's replies are counted under its original, and under that quote once there are several; a
  // message that is only a link shows its card, which then carries the whole URL so it can still be
  // read and copied; a link preview's own data file is not an attachment the reader sent or received.
  const reply = message.reply_to && previous?.guid !== message.reply_to.guid && previous?.reply_to?.guid !== message.reply_to.guid ? message.reply_to : null;
  const thread = onThread && (
    <button type="button" className={styles.replies} tabIndex={-1} onClick={onThread}>
      {message.replies === 1 ? "1 Reply" : `${message.replies} Replies`}
    </button>
  );
  const body = shownBody(message);
  const attachments = shownAttachments(message);
  // A part takes focus as ↑ and ↓ move it, and is shaded when it is the selected one.
  const part = (key: string) => ({ tabIndex: -1, "data-part": key, "data-focused": selected === key || undefined });
  const starts = startsRun(message, previous);
  const ends = next === undefined || next.event != null || startsRun(next, message);
  const received = !message.from_me;
  return (
    <>
      {divider}
      <div
        className={styles.message}
        data-from-me={message.from_me || undefined}
        data-service={message.service === "IMessage" ? undefined : "text"}
        data-starts={starts || undefined}
        data-tail={ends || undefined}
      >
        {group && received && <span className={styles.picture}>{ends && message.sender && <Avatar members={[message.sender]} size={28} />}</span>}
        <div className={styles.stack}>
          {group && received && starts && <span className={styles.sender}>{sender}</span>}
          {reply && <blockquote className={styles.reply}>{reply.preview ?? "Original message"}</blockquote>}
          {reply && message.replies > 1 && thread}
          <div className={styles.content} data-bubble data-reactions={message.reactions.length > 0 || undefined}>
            {unsent ? (
              <p className={styles.unsent} {...part(KEY.text)}>
                Unsent message
              </p>
            ) : (
              <>
                {edit ? (
                  <Editor body={message.body ?? ""} {...edit} />
                ) : (
                  body !== null && (
                    <p className={styles.bubble} {...part(KEY.text)}>
                      {/* Each person the text mentions is in bold, as Messages shows a mention. */}
                      {text ?? marked(body, message.mentions.map(({ start, end }) => [start, end]), "strong")}
                    </p>
                  )
                )}
                {attachments.map((attachment) => {
                  const tile = { attachment, part: KEY.attachment(attachment.id), selected: selected === KEY.attachment(attachment.id) };
                  return isAudioMessage(attachment) ? <AudioMessage key={attachment.id} className={styles.bubble} {...tile} /> : <AttachmentTile key={attachment.id} {...tile} />;
                })}
                {message.links.map((link) => (
                  // A click opens the link, as in Messages; one that ends a text selection only selects.
                  <p key={link.id} role="link" className={styles.link} {...part(KEY.link(link.id))} onClick={() => getSelection()?.isCollapsed !== false && openLink(link.id)}>
                    <strong>{link.title ?? link.site_name ?? link.domain}</strong>
                    <span>{body === null ? link.url : link.domain}</span>
                  </p>
                ))}
              </>
            )}
            <ReactionRow reactions={message.reactions} side={received ? "right" : "left"} />
          </div>
          {!message.reply_to && message.replies > 0 && thread}
          {(message.edited_at !== null || message.state === "RecentlyDeleted" || receipt) && (
            <span className={styles.meta}>
              {[message.state === "RecentlyDeleted" && "Recently deleted in Messages", message.edited_at !== null && "Edited", receipt].filter(Boolean).join(" · ")}
            </span>
          )}
        </div>
        {showTime && (
          <time className={styles.time} dateTime={new Date(message.sent_at).toISOString()}>
            {time}
          </time>
        )}
      </div>
    </>
  );
}
