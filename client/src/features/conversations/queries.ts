import { infiniteQueryOptions, queryOptions, type InfiniteData } from "@tanstack/react-query";
import { onEvent } from "../../app/events";
import { queryClient } from "../../app/providers";
import {
  commands,
  events,
  type AttachmentId,
  type ConversationId,
  type ConversationSummary_Serialize as ConversationSummary,
  type LinkId,
  type MessageId,
  type ParticipantId,
  type MessageView_Serialize as MessageView,
  type ReactionView_Serialize as ReactionView,
  type Shared,
  type SidebarCursor,
  type ThumbSize,
  type TimelineCursor,
} from "../../bindings";

const SIDEBAR_PAGE = 100;
const TIMELINE_PAGE = 50;
const CONTEXT = 10;
const SHARED_PAGE = 60;
/** Pages a timeline keeps; reading further drops the far end, so a refetch stays bounded. */
const TIMELINE_PAGES = 10;

export const contactDetailsQuery = (participant: ParticipantId) => queryOptions({
  queryKey: ["message_store", "get_contact_details", participant],
  queryFn: () => commands.getContactDetails(participant),
});

/** Every sidebar list's key starts so; `message-store-changed` refetches them all. */
export const SIDEBAR_KEY = ["conversations", "list_conversations"] as const;

/**
 * The conversation list, or with `unread` only its unread conversations (Messages' View > Filter By >
 * Unread) and the one `keep()` names at the time of each read, so the conversation shown stays listed
 * once it has been read. Switching lists, the one shown stays until the other has loaded.
 */
export const sidebarQuery = (unread = false, keep: () => ConversationId | null = () => null) =>
  infiniteQueryOptions({
    queryKey: [...SIDEBAR_KEY, unread ? "unread" : "all"] as const,
    queryFn: ({ pageParam }) => commands.listConversations(pageParam, SIDEBAR_PAGE, unread ? { Unread: { keep: keep() } } : "All"),
    initialPageParam: null as SidebarCursor | null,
    getNextPageParam: (page) => page.next,
    // Only the other list's: a list started over (after a reset) shows nothing until it has loaded.
    placeholderData: (previous, query) => (query?.queryKey[2] !== (unread ? "unread" : "all") ? previous : undefined),
  });

/** The Assistant's chat where a conversation's id goes: its row's key in the list, and what a tab on it holds. */
export const ASSISTANT = "assistant";

/** The Assistant's chat as the list rows it: when it last changed (`null` before its first message), and its latest message. */
export interface Listed {
  at: number | null;
  preview: string;
}

/** A row of the conversation list: a conversation, or the Assistant's chat. */
export type Row = ConversationSummary | { id: typeof ASSISTANT; title: string; last_message_at: number | null; preview: string };

/** A row the list draws at `slot` (or last, when it has fewer rows) rather than where its order puts it. */
export interface Placed {
  key: Row["id"];
  slot: number;
}

/**
 * The list's rows: the loaded conversations as the store orders them, pinned first, with the Assistant's
 * chat among the others where its latest message places it, as a conversation's does, and before them
 * until it has one. A chat older than every loaded conversation waits for the page it belongs to (`more`).
 * The `placed` row is moved to its slot.
 */
export function rows(conversations: ConversationSummary[], listed: Listed | null, more: boolean, placed: Placed | null = null): Row[] {
  return place(withAssistant(conversations, listed, more), placed);
}

function withAssistant(conversations: ConversationSummary[], listed: Listed | null, more: boolean): Row[] {
  if (!listed) return conversations;
  const index = conversations.findIndex(({ pinned, last_message_at }) => !pinned && (last_message_at ?? 0) < (listed.at ?? Infinity));
  if (index < 0 && more) return conversations;
  return (conversations as Row[]).toSpliced(index < 0 ? conversations.length : index, 0, { id: ASSISTANT, title: "Assistant", last_message_at: listed.at, preview: listed.preview });
}

function place(list: Row[], placed: Placed | null): Row[] {
  const index = placed ? list.findIndex(({ id }) => id === placed.key) : -1;
  if (!placed || index < 0) return list;
  const rest = list.toSpliced(index, 1);
  return rest.toSpliced(Math.min(placed.slot, rest.length), 0, list[index]!);
}

export const conversationQuery = (id: ConversationId) =>
  queryOptions({
    queryKey: ["conversations", "get_conversation", id],
    queryFn: () => commands.getConversation(id),
  });

export const contextQuery = (message: MessageId) =>
  queryOptions({
    queryKey: ["conversations", "message_context", message],
    queryFn: () => commands.messageContext(message, CONTEXT, CONTEXT),
  });

export const thumbnailQuery = (attachment: AttachmentId, size: ThumbSize) =>
  queryOptions({
    queryKey: ["conversations", "get_thumbnail", attachment, size],
    queryFn: () => commands.getThumbnail(attachment, size),
  });

/** The bars an audio message's waveform is drawn in. */
const BARS = 50;

/**
 * An audio message's recording: what plays it, its length in seconds, and its waveform, each bar its
 * loudest moment as a share of the recording's. WebKit plays Core Audio Format only when told the
 * type, and decoding takes the bytes, so the blob is made first.
 */
export const audioMessageQuery = (attachment: AttachmentId) =>
  queryOptions({
    queryKey: ["conversations", "read_audio_message", attachment],
    queryFn: async () => {
      const bytes = new Uint8Array(await commands.readAudioMessage(attachment));
      const blob = new Blob([bytes], { type: "audio/x-caf" });
      const audio = await new OfflineAudioContext(1, 1, 8000).decodeAudioData(bytes.buffer);
      const samples = audio.getChannelData(0);
      const size = Math.ceil(samples.length / BARS);
      const peaks = Array.from({ length: BARS }, (_, bar) => samples.subarray(bar * size, (bar + 1) * size).reduce((peak, sample) => Math.max(peak, Math.abs(sample)), 0));
      const loudest = Math.max(...peaks) || 1;
      return { blob, duration: audio.duration, peaks: peaks.map((peak) => peak / loudest) };
    },
  });

/** Where a timeline page starts: the latest messages, older or newer than a cursor, or around a message; or the one page that is a thread, by its original's GUID. */
export type TimelineParam = { before: TimelineCursor | null } | { after: TimelineCursor } | { around: MessageId } | { thread: string };

/** Oldest first; `older` and `newer` are the cursors to page on from, `null` at either end. */
export interface TimelinePage {
  messages: MessageView[];
  older: TimelineCursor | null;
  newer: TimelineCursor | null;
}

const cursor = (message: MessageView | undefined): TimelineCursor | null => (message ? { sent_at: message.sent_at, id: message.id } : null);

async function timelinePage(id: ConversationId, param: TimelineParam): Promise<TimelinePage> {
  if ("thread" in param) return { messages: await commands.loadThread(id, param.thread), older: null, newer: null };
  if ("around" in param) {
    const { messages } = await queryClient.fetchQuery(contextQuery(param.around));
    return { messages, older: cursor(messages[0]), newer: cursor(messages.at(-1)) };
  }
  if ("after" in param) {
    const page = await commands.loadTimelineNewer(id, param.after, TIMELINE_PAGE);
    return { messages: page.messages, older: cursor(page.messages[0]) ?? param.after, newer: page.next };
  }
  const page = await commands.loadTimeline(id, param.before, TIMELINE_PAGE);
  const messages = page.messages.toReversed();
  return { messages, older: page.next, newer: param.before && (cursor(messages.at(-1)) ?? param.before) };
}

export const timelineKey = (id: ConversationId) => ["conversations", "load_timeline", id] as const;

/** The thread's messages among those its conversation has loaded, oldest first: what a thread shows until it is read, so it is there in its first frame. */
function loadedThread(id: ConversationId, thread: string): InfiniteData<TimelinePage, TimelineParam> | undefined {
  const messages = queryClient.getQueryData<InfiniteData<TimelinePage>>(timelineKey(id))?.pages.flatMap((page) => page.messages.filter((message) => message.guid === thread || message.reply_to?.guid === thread));
  return messages?.length ? { pages: [{ messages, older: null, newer: null }], pageParams: [{ thread }] } : undefined;
}

/** Older pages are "previous" (prepended) and newer pages "next" (appended), so messages read oldest to newest. A thread is a timeline of one page. */
export const timelineQuery = (id: ConversationId, start: TimelineParam) =>
  infiniteQueryOptions({
    queryKey: "thread" in start ? (["conversations", "load_thread", id, start.thread] as const) : timelineKey(id),
    queryFn: ({ pageParam }) => timelinePage(id, pageParam),
    placeholderData: "thread" in start ? () => loadedThread(id, start.thread) : undefined,
    initialPageParam: start,
    getPreviousPageParam: (page): TimelineParam | undefined => (page.older ? { before: page.older } : undefined),
    getNextPageParam: (page): TimelineParam | undefined => (page.newer ? { after: page.newer } : undefined),
    maxPages: TIMELINE_PAGES,
  });

/**
 * A tapback the reader has just left on a message, or with no `reaction` taken off it, which shows
 * there at once, in place of their own that the store holds. `id` tells it from a later one on the
 * same message, which takes its place.
 */
export interface Tapback {
  id: number;
  reaction: (ReactionView & { fresh: true }) | null;
}

/** The tapbacks on their way, by their message's GUID. No command returns them: the timeline writes them. */
export const tapbacksQuery = queryOptions({ queryKey: ["conversations", "tapbacks"], queryFn: (): Record<string, Tapback | undefined> => ({}), gcTime: Infinity });

/** How long a tapback Messages has left stays held, in ms: the store has it by then, and the timeline moments later. */
const LANDS_WITHIN = 10_000;
let tapbacks = 0;

/**
 * Shows the reader's tapback on the message with `guid` as `reaction` at once, as in Messages, while
 * Messages leaves it (`left`): it stays for `LANDS_WITHIN` after Messages has, and goes at once when
 * Messages has not.
 */
export function showTapback(guid: string, reaction: Tapback["reaction"], left: Promise<unknown>): void {
  const { queryKey } = tapbacksQuery;
  const id = ++tapbacks;
  const put = (tapback?: Tapback) => queryClient.setQueryData(queryKey, (all) => ({ ...all, [guid]: tapback }));
  const end = () => queryClient.getQueryData(queryKey)?.[guid]?.id === id && put();
  put({ id, reaction });
  left.then(() => setTimeout(end, LANDS_WITHIN), end);
}

/** `message` as the timeline shows it: with the reader's `tapback` on its way in place of their own, until the store holds that very one. */
export function withTapback(message: MessageView, tapback?: Tapback): MessageView {
  if (!tapback) return message;
  const { reaction } = tapback;
  const mine = message.reactions.filter(({ from_me }) => from_me);
  if (mine.length === (reaction ? 1 : 0) && mine.every(({ kind, emoji }) => kind === reaction?.kind && emoji === reaction.emoji)) return message;
  return { ...message, reactions: [...message.reactions.filter(({ from_me }) => !from_me), ...(reaction ? [reaction] : [])] };
}

/** The conversation's messages that carry `kind`, newest first; a photo page holds only their photos and videos. */
export const sharedQuery = (id: ConversationId, kind: Shared) =>
  infiniteQueryOptions({
    queryKey: ["conversations", "load_shared", id, kind],
    queryFn: ({ pageParam }) => commands.loadShared(id, kind, pageParam, SHARED_PAGE),
    initialPageParam: null as TimelineCursor | null,
    getNextPageParam: (page) => page.next,
  });

/** Reads the conversation's newest messages ahead of showing it, and holds `summary`, so the first frame of it is whole. */
export async function preload(summary: ConversationSummary): Promise<void> {
  queryClient.setQueryData(conversationQuery(summary.id).queryKey, summary);
  await queryClient.prefetchInfiniteQuery(timelineQuery(summary.id, { before: null }));
}

/** Opens the link in the default browser; a link that is not http(s) or has gone stale does nothing. */
export function openLink(link: LinkId): void {
  commands.openLink(link).catch(() => {});
}

export function openAttachment(attachment: AttachmentId): void {
  // An unavailable file needs no message here: refreshing its availability emits
  // `message-store-changed`, and the tile then shows "Not downloaded" or "Missing".
  commands.openAttachment(attachment).catch(() => {});
}

onEvent(events.messageStoreChanged, ({ conversations }) => {
  void queryClient.invalidateQueries({ queryKey: ["message_store", "get_contact_details"] });
  void queryClient.invalidateQueries({ queryKey: SIDEBAR_KEY });
  void queryClient.invalidateQueries({ queryKey: ["conversations", "message_context"] });
  conversations.forEach((id) => {
    void queryClient.invalidateQueries({ queryKey: conversationQuery(id).queryKey });
    void queryClient.invalidateQueries({ queryKey: timelineKey(id) });
    void queryClient.invalidateQueries({ queryKey: ["conversations", "load_thread", id] });
    void queryClient.invalidateQueries({ queryKey: ["conversations", "load_shared", id] });
  });
});

// Every id is stale after a reset, including the attachment ids thumbnails are keyed by.
onEvent(events.messageStoreReset, () => {
  queryClient.removeQueries({ queryKey: ["conversations"] });
  queryClient.removeQueries({ queryKey: ["message_store", "get_contact_details"] });
});

onEvent(events.messageStoreCoverageChanged, () => {
  void queryClient.invalidateQueries({ queryKey: ["message_store", "get_contact_details"] });
});

onEvent(events.thumbnailReady, ({ attachment, size }) => void queryClient.invalidateQueries({ queryKey: thumbnailQuery(attachment, size).queryKey }));
