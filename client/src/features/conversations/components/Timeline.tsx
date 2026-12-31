import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type FocusEvent, type KeyboardEvent, type MouseEvent, type ReactNode } from "react";
import { Button as IconButton } from "react-aria-components";
import { commands, type ConversationId, type MessageId, type MessageView_Serialize as MessageView, type ReactionView_Serialize as ReactionView } from "../../../bindings";
import { Button } from "../../../ui";
import { runCommand, useCommand, useTimeZone } from "../../shell";
import { conversationQuery, showTapback, tapbacksQuery, timelineQuery, withTapback } from "../queries";
import { anchors, closeThread, openThread, resumed, useSelection } from "../selection";
import { scrollAnchor, useTimelineScroll, type TimelineStart } from "../timelineScroll";
import { formatListTime } from "../format";
import { EmojiPicker } from "./EmojiPicker";
import { MessageBubble, partsOf, type Part } from "./MessageBubble";
import { ADD_EMOJI, MessageMenu, tapbackOf } from "./MessageMenu";
import { focusSelectedConversation } from "./Sidebar";
import styles from "./Timeline.module.css";

/** What the mounted timeline does for its keyboard commands; `null` while no conversation is shown. */
export const timelineActions: {
  current: {
    select: (by: 1 | -1 | "latest") => void;
    showActions: () => void;
    open: (() => void) | undefined;
    tapback: ((emoji: string) => void) | undefined;
    thread: (() => void) | undefined;
  } | null;
} = { current: null };

/** Selects the newest message and moves focus to it (the composer's ↑ on an empty draft). */
export const selectLatestMessage = (): void => timelineActions.current?.select("latest");

/** A part of a message that ↑ and ↓ select: the message, and the part (`partsOf`). */
type Stop = { message: MessageView; part: Part };
/** A message's selection: the key of its part, or its first part when none is named. */
type Target = { message: MessageId; part?: string };
/** The part a focus or a click landed on, by its `data-part`; none for the row itself. */
const partAt = (target: EventTarget) => (target as HTMLElement).closest<HTMLElement>("[data-part]")?.dataset.part;

/** The gap between a bubble and what opens beside it. */
const GAP = 4;
/** The room the emoji picker, taller than the menu, takes beside a bubble: its height, the gap, and React Aria's margin from the window's edge. */
const ROOM = 360 + GAP + 12;
/** The least room either is given: the menu's, in which the picker is shorter. */
const LEAST = 300 + GAP + 12;

/** How far above the newest message the reader has scrolled, in px, before the button back to it shows. */
const AWAY = 300;

/**
 * A message of the user's on its way, which shows after the newest as the bubble it will be: `message`
 * as it will look (its id is no message's), under `key`, with `status` under its bubble.
 */
export interface Unsent {
  key: string;
  message: MessageView;
  status?: ReactNode;
}

const NONE: Unsent[] = [];
/** How long after it was sent a message still rises into place, in ms: one shown later, as with its conversation, is just there. */
const JUST_SENT = 1000;
/** How a sent message rises: quick at first, then easing into place. */
const RISE = { duration: 320, easing: "cubic-bezier(0.2, 0.9, 0.3, 1)" };

/** What a failed message action tells the reader, by its error code. */
const ACTION_ERRORS: Record<string, string> = {
  "sending.accessibility_denied": "Turn on Supermessage in System Settings → Privacy & Security → Accessibility to act on messages through Messages.",
  "sending.action_unavailable": "Messages can't do that for this message.",
  "sending.reply_unconfirmed": "This edit may have been sent. Check Messages before sending it again.",
};

/**
 * The selected conversation's messages, newest at the bottom; starts over on each `openAtMessage` or
 * jump. Times beside every message (Show Times) stay on across conversations, as in Messages. A thread
 * shows over its conversation, which stays where it was underneath, blurred. `unsent` gives the user's
 * messages on their way that the conversation's newest `messages` do not hold yet, oldest first; a
 * thread shows those that answer in it.
 */
export function Timeline({ unsent }: { unsent?: (messages: MessageView[]) => Unsent[] }) {
  const { conversation, focus, opened, thread } = useSelection();
  const [showTimes, setShowTimes] = useState(false);
  if (conversation === null) return <p className={styles.empty}>No conversation selected</p>;
  const shared = { id: conversation, unsent, showTimes, onToggleTimes: () => setShowTimes((shown) => !shown) };
  return (
    <div className={styles.timeline}>
      <ConversationTimeline key={`${conversation}:${opened}`} {...shared} focus={focus} under={thread ?? undefined} />
      {thread !== null && <ConversationTimeline key={thread} {...shared} focus={null} thread={thread} />}
    </div>
  );
}

/** "Read" with its time, or "Delivered", under the user's latest message once the latest page is loaded. */
function receipt(messages: MessageView[], latest: boolean, zone: string): [MessageId, string] | undefined {
  const mine = latest ? messages.findLast((message) => message.from_me && !message.event) : undefined;
  const status = mine?.read_at != null ? `Read ${formatListTime(mine.read_at, zone)}` : mine?.delivered_at != null ? "Delivered" : undefined;
  return mine && status ? [mine.id, status] : undefined;
}

/** A conversation's messages, or with `thread` (its original's GUID) that thread's alone; `under` is the thread that shows over it. */
function ConversationTimeline({
  id,
  focus,
  thread,
  under,
  unsent,
  showTimes,
  onToggleTimes,
}: {
  id: ConversationId;
  focus: MessageId | null;
  thread?: string;
  under?: string;
  unsent?: (messages: MessageView[]) => Unsent[];
  showTimes: boolean;
  onToggleTimes: () => void;
}) {
  const covered = under !== undefined;
  const zone = useTimeZone();
  const [start] = useState<TimelineStart>(() => (focus !== null ? { focus } : ((thread === undefined ? anchors.get(id) : undefined) ?? "end")));
  const { data: summary } = useQuery(conversationQuery(id));
  const timeline = useInfiniteQuery(timelineQuery(id, thread !== undefined ? { thread } : focus === null ? { before: null } : { around: focus }));
  const { hasPreviousPage, hasNextPage, isFetching, isError, fetchPreviousPage, fetchNextPage, refetch } = timeline;
  // The messages the store holds, each with the reader's tapback on its way, if any.
  const { data: tapbacks } = useQuery(tapbacksQuery);
  const messages = useMemo(() => timeline.data?.pages.flatMap((page) => page.messages.map((message) => withTapback(message, tapbacks?.[message.guid]))) ?? [], [timeline.data, tapbacks]);
  // The newest page is loaded, and stays so while all that is still to load is what arrived since: a
  // refetch reads as many pages as before, so a new message comes as one page more, a moment later.
  // Paging far back drops the newest pages, and with them the message the timeline ended with.
  const end = useRef<MessageId>(undefined);
  if (timeline.data !== undefined && !hasNextPage) end.current = messages.at(-1)?.id;
  const latest = timeline.data !== undefined && (!hasNextPage || (messages.length > 0 && messages.at(-1)!.id === end.current));
  // The user's messages on their way follow the newest one.
  const waiting = useMemo(() => unsent?.(messages).filter((send) => thread === undefined || send.message.reply_to?.guid === thread) ?? NONE, [unsent, messages]);
  const sends = latest ? waiting : NONE;
  const rows = useMemo(() => [...messages, ...sends.map((send) => send.message)], [messages, sends]);
  const keys = useMemo(() => [...messages.map((message) => message.id), ...sends.map((send) => send.key)], [messages, sends]);
  const scrollRef = useRef<HTMLDivElement>(null);
  const [selected, setSelected] = useState<Target | null>(null);
  const target = selected ?? (focus === null ? null : { message: focus });
  // The message whose text is being edited in place, and whether its edit is being sent.
  const [editing, setEditing] = useState<MessageId | null>(null);
  const [saving, setSaving] = useState(false);
  const virtualizer = useTimelineScroll(scrollRef, keys, latest, start, editing ?? target?.message ?? null);
  // The reader is away from the newest message while its page is not loaded or it is scrolled out of
  // reach, read once each render's rows and scroll position are in place; a button then leads back to it.
  const jump = useCommand("conversations.jump_latest");
  const [away, setAway] = useState(false);
  useLayoutEffect(() => {
    const scroller = scrollRef.current!;
    setAway(timeline.data !== undefined && (!latest || scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight > AWAY));
  });

  // A message just sent rises into place from the composer's edge, as in Messages: the timeline goes to
  // its end (starting over there when its newest page is not loaded), where a reader already there
  // sees every row slide up from where it was by the new row's height, and the bubble grows from its
  // corner. Each row slides on its own: moving their list would lengthen what the timeline scrolls.
  // A reply rises so into its thread, which stays at mid-height while it fits: its rows then give up
  // half the room there was, and the new one grows where it is. The conversation under a thread
  // stays where the reader left it, and at its end makes room the same way.
  const sending = waiting.at(-1);
  const risen = useRef(sending?.key);
  useLayoutEffect(() => {
    const was = risen.current;
    risen.current = sending?.key;
    if (!sending || sending.key === was || Date.now() - sending.message.sent_at > JUST_SENT) return;
    if (!latest) return void (covered || jump.run());
    const scroller = scrollRef.current!;
    const row = scroller.querySelector<HTMLElement>(`[data-send="${sending.key}"]`);
    const atEnd = row !== null && scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight <= row.offsetHeight + 2;
    if (!covered) virtualizer.scrollToIndex(keys.length - 1, { align: "end" });
    if (!row || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    // The end moved by the new row's height, less what the row above gave up with its receipt.
    const above = row.previousElementSibling;
    const rise = row.offsetHeight - (above ? row.getBoundingClientRect().top - above.getBoundingClientRect().bottom : 0);
    const room = thread === undefined ? 0 : Math.max(0, scroller.clientHeight - (row.getBoundingClientRect().top - row.parentElement!.getBoundingClientRect().top));
    const slide = { transform: [`translateY(${rise - Math.min(rise, room) / 2}px)`, "none"] };
    if (atEnd) for (const item of row.parentElement!.children) if (item !== row || !room) item.animate?.(slide, { ...RISE, composite: "add" });
    row.querySelector("[data-bubble]")?.animate?.({ transform: ["scale(0.6)", "none"], opacity: [0, 1], transformOrigin: ["100% 100%", "100% 100%"] }, RISE);
  }, [sending?.key]);

  // A thread rises out of its conversation and settles back into it, as in Messages: each of its
  // messages the conversation shows too glides from where it is there, and back once the thread
  // closes, over whatever it passes; one that starts out of view, or that only the thread shows,
  // fades in, as does a time only the thread shows. Their lists clip nothing meanwhile. Each is where
  // it starts from until it moves: WebKit starts an animation made as a scroll is handled a few
  // milliseconds on, and would show it where it ends for a frame.
  const shows = ({ top, bottom }: DOMRect) => bottom >= scrollRef.current!.getBoundingClientRect().top && top <= scrollRef.current!.getBoundingClientRect().bottom;
  const fly = (back: boolean) => {
    if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    const glide = { ...RISE, fill: "backwards" } as const;
    for (const row of scrollRef.current?.querySelectorAll<HTMLElement>("[data-message], [data-send]") ?? []) {
      const { message, send } = row.dataset;
      const twin = scrollRef.current!.previousElementSibling?.querySelector<HTMLElement>(message ? `[data-message="${message}"]` : `[data-send="${send}"]`);
      const [moved, still] = back ? [twin, row] : [row, twin];
      const [to, from] = [moved, still].map((item) => item?.querySelector("[data-bubble]")?.getBoundingClientRect());
      if (to && from && shows(from)) moved!.animate?.({ transform: [`translate(${from.x - to.x}px, ${from.y - to.y}px)`, "none"], zIndex: [1, 1] }, { ...glide, composite: "add" });
      else moved?.animate?.({ opacity: [0, 1] }, glide);
      if (!back && !twin?.querySelector(":scope > time")) row.querySelector(":scope > time")?.animate?.({ opacity: [0, 1] }, glide);
      moved?.parentElement!.animate?.({ overflow: ["visible", "visible"] }, glide);
    }
  };
  // It rises once its rows are where they stay, measured and in view (a long thread's are a frame
  // after it scrolls to its end); the conversation shows those messages itself until then.
  const total = virtualizer.getTotalSize();
  const [raised, setRaised] = useState(false);
  useLayoutEffect(() => {
    if (thread === undefined || raised || virtualizer.getTotalSize() !== total) return;
    if (![...scrollRef.current!.querySelectorAll("[data-message]")].some((row) => shows(row.getBoundingClientRect()))) return;
    fly(false);
    setRaised(true);
  });
  useLayoutEffect(() => () => void (thread !== undefined && fly(true)), []);

  // Remembers the reader's place for when this conversation is selected again.
  const current = useRef({ virtualizer, latest });
  current.current = { virtualizer, latest };
  useEffect(
    () => () => {
      if (thread === undefined) anchors.set(id, scrollAnchor(current.current.virtualizer, current.current.latest));
    },
    [id],
  );
  // A thread whose messages are all gone closes.
  const gone = thread !== undefined && timeline.data !== undefined && messages.length === 0;
  useEffect(() => {
    if (gone) closeThread();
  }, [gone]);

  // Messages may send a receipt. Count only the latest message in view, not overscan,
  // an older page, or the timeline behind a thread.
  const virtualItems = virtualizer.getVirtualItems();
  const { startIndex, endIndex } = virtualizer.range ?? { startIndex: -1, endIndex: -1 };
  const newest = messages.length - 1;
  const inView = !hasNextPage && startIndex <= newest && newest <= endIndex;
  const through = thread === undefined && !covered && inView ? messages.at(-1)?.sent_at : undefined;
  const unread = summary?.unread === true ? summary.key : null;
  useEffect(() => {
    if (unread === null || through === undefined) return;
    const read = () => document.hasFocus() && void commands.markConversationRead(unread, through);
    read();
    window.addEventListener("focus", read);
    return () => window.removeEventListener("focus", read);
  }, [unread, through]);

  // One page at a time, since starting a fetch would cancel one in flight on the same query; a
  // failed load stops paging until the reader retries.
  useEffect(() => {
    if (isFetching || isError) return;
    if (startIndex === 0 && hasPreviousPage) void fetchPreviousPage();
    else if (endIndex >= 0 && endIndex === keys.length - 1 && hasNextPage) void fetchNextPage();
  }, [startIndex, endIndex, keys.length, isFetching, isError, hasPreviousPage, hasNextPage, fetchPreviousPage, fetchNextPage]);

  // The selection is one part of a message: its text, an attachment, or a link. The one opened at comes
  // first, and ↑ and ↓ move it over every part but group events'; it takes focus once rendered, and so
  // does a part clicked or focused. Return or a secondary click opens its message's menu, and ⌘Return
  // opens its link or attachment.
  const [menuOpen, setMenuOpen] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [beside, setBeside] = useState<["bottom" | "top", number]>(["bottom", GAP]);
  const [actionError, setActionError] = useState<string>();
  const pendingFocus = useRef<Target | null>(target);
  const anchor = useRef<HTMLElement | null>(null);
  const elementOf = ({ message, part }: Target) =>
    scrollRef.current?.querySelector<HTMLElement>(`[data-message="${message}"]${part === undefined ? "" : ` [data-part="${part}"]`}`) ?? null;
  const select = (next: Target) => {
    setSelected(next);
    setActionError(undefined);
    pendingFocus.current = next;
    virtualizer.scrollToIndex(keys.indexOf(next.message), { align: "auto" });
  };
  useLayoutEffect(() => {
    const element = pendingFocus.current === null ? null : elementOf(pendingFocus.current);
    if (element) {
      pendingFocus.current = null;
      element.focus({ preventScroll: true });
    }
  });
  // Opened at a message, the timeline takes focus as it mounts, ahead of the message's row: the search
  // palette then closes with focus already here, so it never returns it to the conversation list,
  // whose row would take it back from the message a moment after.
  useEffect(() => {
    if (focus !== null) scrollRef.current?.focus({ preventScroll: true });
  }, [focus]);
  // A tab shown again that the reader left here gives the timeline the keyboard back, and then the part
  // that had it, which takes focus as one opened at does; the thread over a timeline takes it instead.
  const { resume } = useSelection();
  useEffect(() => {
    if (covered || resume?.region !== "timeline") return;
    scrollRef.current?.focus({ preventScroll: true });
    if (resume.message !== undefined) setSelected((pendingFocus.current = { message: resume.message, part: resume.part }));
    resumed();
  }, [resume, covered]);
  // Every part of every message but group events, in the order ↑ and ↓ move over them.
  const stops = useMemo(() => messages.filter((message) => !message.event).flatMap((message) => partsOf(message).map((part) => ({ message, part }))), [messages]);
  const chosen = target ? stops.find((stop) => stop.message.id === target.message && (target.part === undefined || stop.part.key === target.part)) : undefined;
  const at = (stop: Stop): Target => ({ message: stop.message.id, part: stop.part.key });
  // The menu opens beside the message's bubble: under it or above it, wherever the emoji picker fits
  // too, so the picker takes the menu's place; where it fits neither, on the roomier side, and over
  // the bubble by what that side lacks of the least room.
  const showMenu = (target: Target) => {
    anchor.current = elementOf({ message: target.message })?.querySelector<HTMLElement>("[data-bubble]") ?? null;
    if (!anchor.current) return;
    const { top, bottom } = anchor.current.getBoundingClientRect();
    const below = window.innerHeight - bottom;
    const side = below >= ROOM || below >= top ? "bottom" : "top";
    setBeside([side, Math.min(GAP, (side === "bottom" ? below : top) - LEAST + GAP)]);
    setSelected(target);
    setMenuOpen(true);
  };
  // What closes takes its focus with it, which goes back to the message for ↑ and ↓.
  const refocus = () => chosen && elementOf(at(chosen))?.focus({ preventScroll: true });
  // A thread that closes with the focus in it gives focus back to the message it was opened from.
  useEffect(() => {
    if (!covered && document.activeElement === document.body) refocus();
  }, [covered]);
  useEffect(() => {
    // The thread over this timeline answers the keyboard commands in its place.
    if (covered) return;
    // The composer's ↑ selects the newest message's first part.
    const newest = stops.find((stop) => stop.message.id === stops.at(-1)?.message.id);
    timelineActions.current = {
      select: (by) => {
        const index = by === "latest" || !chosen ? -1 : stops.indexOf(chosen);
        const next = by === "latest" || index < 0 ? newest : stops[index + by];
        if (next !== undefined) select(at(next));
        else if (by === 1) runCommand("composer.focus");
      },
      // Return brings the selected part back into view first, so its menu never opens outside the window.
      showActions: () => {
        if (!chosen) return;
        elementOf(at(chosen))?.scrollIntoView({ block: "nearest" });
        showMenu(at(chosen));
      },
      open: chosen?.part.open,
      tapback: chosen && ((emoji) => leaveEmoji(chosen.message, emoji)),
      // → shows the thread the selected message is in, unless this is it.
      thread: thread === undefined && chosen && chosen.message.replies > 0 ? () => openThread(chosen.message) : undefined,
    };
    return () => {
      timelineActions.current = null;
    };
  });

  // A failure is explained in a line under the messages, which stay at the bottom they were at, above
  // it: the newest message, or its editor, is never left behind the line.
  const alert = useRef<HTMLParagraphElement>(null);
  useLayoutEffect(() => {
    const scroller = scrollRef.current;
    if (scroller && alert.current && scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight <= alert.current.offsetHeight + 2) scroller.scrollTop = scroller.scrollHeight;
  }, [actionError]);
  // What runs in Messages reports a failure under the timeline.
  const run = (action: Promise<unknown>) => {
    setActionError(undefined);
    action.catch((error: { code?: string }) => {
      if (error.code === "sending.accessibility_denied") void commands.requestAccessibility();
      setActionError(ACTION_ERRORS[error.code ?? ""] ?? "Messages didn't open this message. Please try again.");
    });
  };
  // A tapback shows on its bubble at once, as in Messages, which leaves it a moment later; one
  // Messages did not leave is taken off again. An emoji the message has from the reader stays, as
  // Messages' picker leaves it, where Messages' own action for a tapback (`toggles`) takes it off.
  const leave = (message: MessageView, tapback: Pick<ReactionView, "kind" | "emoji">, toggles: boolean, action: Promise<unknown>) => {
    const has = message.reactions.some((reaction) => reaction.from_me && reaction.kind === tapback.kind && reaction.emoji === tapback.emoji);
    if (!has || toggles) showTapback(message.guid, has ? null : { ...tapback, part: 0, from_me: true, sender: null, fresh: true }, action);
    run(action);
  };
  const leaveEmoji = (message: MessageView, emoji: string) => leave(message, { kind: "Emoji", emoji }, false, commands.tapbackEmoji(message.guid, emoji));
  // An edit ends with its field gone, so focus goes back to its message, unless the reader has moved
  // it elsewhere meanwhile.
  const endEdit = (message: MessageId) => {
    setEditing((current) => (current === message ? null : current));
    if (elementOf({ message })?.contains(document.activeElement)) pendingFocus.current = { message };
  };
  // An edit reaches Messages only once it is sent, and then all at once; one that fails stays in its
  // field to be sent again, and one that changes nothing ends there.
  const saveEdit = (message: MessageView, body: string) => {
    if (!body.trim()) return;
    if (body === message.body) return endEdit(message.id);
    setSaving(true);
    run(
      commands
        .editMessage(message.guid, body)
        .then(() => endEdit(message.id))
        .finally(() => setSaving(false)),
    );
  };
  // Times, Copy, the emoji picker, replying, and editing happen here; every other action runs in Messages.
  // Reply… shows the message's thread, as in Messages, where the composer answers it.
  const act = (message: MessageView, action: string) => {
    setActionError(undefined);
    if (action === "Show Times" || action === "Hide Times") return onToggleTimes();
    if (action === "Copy" && message.body) return void navigator.clipboard.writeText(message.body);
    if (action === ADD_EMOJI) return setPickerOpen(true);
    if (action === "Edit" && message.body) return setEditing(message.id);
    // The menu keeps focus from the rest of the window until it has closed, so the composer takes it a frame later.
    if (action === "Reply…") return void requestAnimationFrame(() => openThread(message));
    const tapback = tapbackOf(action);
    // The menu's emoji are not all ones Messages offers for this message, so one is left as the picker's
    // is; one the message has from the reader is taken off by Messages' own action for it, which it offers.
    if (tapback?.emoji && !message.reactions.some((reaction) => reaction.from_me && reaction.emoji === tapback.emoji)) return leaveEmoji(message, tapback.emoji);
    const performed = commands.performMessageAction(message.guid, action);
    if (tapback) leave(message, tapback, true, performed);
    else run(performed);
  };
  // Escape closes a thread, else leaves for the composer, and ← leaves for the conversation list, as
  // from the composer; keys from the menu, which renders elsewhere, and from a message's editor are their own.
  const onKeyDown = (event: KeyboardEvent) => {
    if (!event.currentTarget.contains(event.target as Node) || event.target instanceof HTMLTextAreaElement) return;
    if (event.key === "Escape" && !event.repeat) {
      if (thread === undefined) runCommand("composer.focus");
      else closeThread();
    } else if (event.key === "ArrowLeft" && !(event.shiftKey || event.altKey || event.metaKey || event.ctrlKey)) focusSelectedConversation();
  };
  // The selection ends once focus leaves the timeline for anything but the menu or the emoji picker,
  // and with it a message still waiting for its row, which never takes focus back from where the reader went.
  // Under a thread it stays, for the focus to come back to.
  const onBlur = (event: FocusEvent) => {
    if (covered || menuOpen || pickerOpen || event.currentTarget.contains(event.relatedTarget)) return;
    setSelected(null);
    pendingFocus.current = null;
  };
  // A click beside a thread's bubbles closes it, as in Messages, unless it ends a text selection or
  // lands on a failure's line; the menu's clicks, like its keys, are its own.
  const onClick = (event: MouseEvent) => {
    const target = event.target as Element;
    if (event.currentTarget.contains(target) && !target.closest('[data-bubble], button, [role="alert"]') && window.getSelection()?.isCollapsed !== false) closeThread();
  };

  // A send that follows the user's latest message takes its receipt's place, as in Messages.
  const status = receipt(messages, latest && sends.length === 0, zone);
  const popover = { triggerRef: anchor, placement: `${beside[0]} ${chosen?.message.from_me ? "end" : "start"}`, offset: beside[1] } as const;
  return (
    <div
      ref={scrollRef}
      className={styles.scroller}
      data-thread={thread === undefined ? undefined : raised ? "raised" : ""}
      inert={covered}
      tabIndex={-1}
      onKeyDown={onKeyDown}
      onBlur={onBlur}
      onClick={thread === undefined ? undefined : onClick}
    >
      <div className={styles.list} role="list" aria-label={summary ? `Messages with ${summary.title}` : "Messages"} style={{ height: virtualizer.getTotalSize() }}>
        {virtualItems.map(({ index, key, start: top }) => {
          const message = rows[index]!;
          // A message on its way is a row after the newest; nothing selects it or acts on it, as with a group event.
          const send = sends[index - messages.length];
          const selectable = !message.event && !send;
          return (
            <div
              key={key}
              ref={virtualizer.measureElement}
              data-index={index}
              data-message={selectable ? message.id : undefined}
              data-send={send?.key}
              data-lifted={(under !== undefined && (message.guid === under || message.reply_to?.guid === under)) || undefined}
              tabIndex={selectable ? -1 : undefined}
              role="listitem"
              aria-current={message.id === chosen?.message.id || undefined}
              className={styles.item}
              style={{ transform: `translateY(${top}px)` }}
              onFocus={(event) => {
                if (selectable) setSelected({ message: message.id, part: partAt(event.target) });
              }}
              onContextMenu={(event) => {
                if (!selectable || message.id === editing) return;
                event.preventDefault();
                showMenu({ message: message.id, part: partAt(event.target) });
              }}
            >
              <MessageBubble
                message={message}
                previous={rows[index - 1]}
                next={rows[index + 1]}
                group={summary?.is_group === true}
                oldest={index === 0 && timeline.data !== undefined && !hasPreviousPage}
                receipt={status?.[0] === message.id ? status[1] : undefined}
                selected={chosen?.message.id === message.id ? chosen.part.key : undefined}
                showTime={showTimes}
                edit={message.id === editing ? { saving, save: (body) => saveEdit(message, body), cancel: () => endEdit(message.id) } : undefined}
                onThread={thread === undefined ? () => openThread(message) : undefined}
              />
              {send?.status}
            </div>
          );
        })}
      </div>
      {chosen && (
        <MessageMenu
          message={chosen.message}
          {...popover}
          isOpen={menuOpen}
          onOpenChange={setMenuOpen}
          showTimes={showTimes}
          onAction={(action) => {
            refocus();
            act(chosen.message, action);
          }}
        />
      )}
      {chosen && (
        <EmojiPicker
          {...popover}
          isOpen={pickerOpen}
          onOpenChange={(open) => {
            setPickerOpen(open);
            if (!open) refocus();
          }}
          onChoose={(emoji) => leaveEmoji(chosen.message, emoji)}
        />
      )}
      {actionError && (
        <p ref={alert} className={styles.error} role="alert">
          {actionError}
        </p>
      )}
      {isError && (
        <p className={styles.error} role="alert">
          Messages did not load. <Button onPress={() => void refetch()}>Retry</Button>
        </p>
      )}
      {away && !covered && thread === undefined && (
        <IconButton className={styles.latest} aria-label="Jump to latest message" onPress={jump.run}>
          <svg viewBox="0 0 12 12" aria-hidden="true">
            <path d="M6 1.5v9M2.25 6.75 6 10.5l3.75-3.75" />
          </svg>
        </IconButton>
      )}
    </div>
  );
}
