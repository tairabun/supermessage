import { useInfiniteQuery, useQuery, type InfiniteData } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { onEvent } from "../../app/events";
import { queryClient } from "../../app/providers";
import {
  events,
  type ConversationId,
  type ConversationSummary_Serialize as ConversationSummary,
  type MessageId,
  type MessageView_Serialize as MessageView,
  type RecipientSuggestion_Serialize as Recipient,
} from "../../bindings";
import { ASSISTANT, conversationQuery, sidebarQuery, timelineKey, timelineQuery, type Listed, type Placed, type TimelinePage } from "./queries";

/** Where a reader left a timeline: a message and the scroll offset past its top, or the bottom. */
export type ScrollAnchor = { key: MessageId; delta: number } | "end";

/** Where the keyboard is: the conversation list, the composer, or the timeline, there at a part of a message once one is selected. */
export interface Place {
  region: "sidebar" | "timeline" | "composer";
  message?: MessageId;
  part?: string;
}

/**
 * Client-only UI state. `focus` is the message `openAtMessage` opened at; `opened` changes on each
 * open or jump, which starts the timeline over. `tabs` holds each open tab's conversation, or
 * `ASSISTANT` for the Assistant's chat; the active one's, `tabs[tab]`, is always what is shown. `compose`
 * asks the composer to take focus once it shows. `thread` is the GUID of the original message of the
 * thread shown over the timeline, which the composer's sends answer in. Showing another conversation ends both.
 * `newMessage` shows a New Message in place of a conversation, until one is shown, to the people `to`
 * names as it starts. `adding` shows Add People over the conversation, a group, until another is shown.
 * `resume` asks the conversation list or the timeline to take the keyboard back once it shows, as
 * `compose` asks the composer. `assistant` shows the Assistant's chat in place of a conversation, until
 * one is shown or a New Message starts; `listed` is that chat as the conversation list rows it, `null`
 * while there is none to list. `unread` lists only unread conversations, and the one shown, for every
 * tab, until it is turned off; `slot` is where that list draws the row selected as it turned on, until
 * another is selected, so the row stays where it was drawn.
 */
export interface Selection {
  conversation: ConversationId | null;
  focus: MessageId | null;
  opened: number;
  tabs: (ConversationId | typeof ASSISTANT | null)[];
  tab: number;
  compose: boolean;
  thread: string | null;
  newMessage: boolean;
  to: Recipient[];
  adding: boolean;
  resume: Place | null;
  assistant: boolean;
  listed: Listed | null;
  unread: boolean;
  slot: number | null;
}

let selection: Selection = { conversation: null, focus: null, opened: 0, tabs: [null], tab: 0, compose: false, thread: null, newMessage: false, to: [], adding: false, resume: null, assistant: false, listed: null, unread: false, slot: null };
/** What was shown before a New Message, shown again when it is cancelled. */
let beforeNewMessage: ConversationId | typeof ASSISTANT | null = null;
const listeners = new Set<() => void>();
/** Each conversation's scroll anchor, kept while the reader is in another conversation. */
export const anchors = new Map<ConversationId, ScrollAnchor>();
/** Each tab's place, by its index in `tabs`: where focus last went in the window's three panes while the tab was shown. */
const places: (Place | undefined)[] = [];
document.addEventListener("focusin", ({ target }) => {
  const at = (name: string) => (target as Element).closest<HTMLElement>(`[data-${name}]`)?.dataset[name];
  const region = at("region");
  if (region === "sidebar" || region === "timeline" || region === "composer") places[selection.tab] = { region, message: Number(at("message")) || undefined, part: at("part") };
});

function update(next: Partial<Selection>): void {
  const previous = selection;
  const merged = { ...selection, ...next };
  const same = merged.conversation === selection.conversation;
  const assistant = merged.conversation === null && !merged.newMessage && merged.assistant;
  selection = {
    ...merged,
    compose: same && merged.compose,
    thread: same ? merged.thread : null,
    newMessage: merged.conversation === null && merged.newMessage,
    assistant,
    adding: same && merged.adding,
    resume: same ? merged.resume : null,
    tabs: merged.tabs.with(merged.tab, assistant ? ASSISTANT : merged.conversation),
  };
  if (!selection.unread || selectedRow(selection) !== selectedRow(previous)) selection.slot = null;
  // The unread list keeps the conversation shown: another shown takes its place there. Turned on, it is
  // read afresh, so a list kept from before, with another kept, is never shown.
  if (selection.unread && !previous.unread) queryClient.removeQueries({ queryKey: sidebarQuery(true).queryKey });
  else if (selection.unread && merged.conversation !== previous.conversation) void queryClient.invalidateQueries({ queryKey: sidebarQuery(true).queryKey });
  listeners.forEach((listener) => listener());
}

export const getSelection = (): Selection => selection;

export function useSelection(): Selection {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    () => selection,
  );
}

/** The selected conversation's summary, once loaded; the shell hands it to the composer. */
export function useSelectedConversation(): ConversationSummary | undefined {
  const { conversation } = useSelection();
  return useQuery({ ...conversationQuery(conversation ?? 0), enabled: conversation !== null }).data;
}

/** Shows the thread `message` is in over the timeline, and moves focus to the composer, which answers in it. */
export const openThread = (message: MessageView): void => update({ thread: message.reply_to?.guid ?? message.guid, compose: true });

/** Closes the thread shown. */
export const closeThread = (): void => update({ thread: null });

/**
 * The message the composer's next send answers: the original of the thread shown, or its first reply
 * when the original is gone, which Messages answers in the same thread.
 */
export function useReply(): MessageView | null {
  const { conversation, thread } = useSelection();
  const { data } = useInfiniteQuery({ ...timelineQuery(conversation ?? 0, { thread: thread ?? "" }), enabled: thread !== null });
  const messages = data?.pages[0]?.messages;
  return messages?.find((message) => message.guid === thread) ?? messages?.[0] ?? null;
}

/** Moves focus to the selected conversation's composer once it shows (`true`); the composer ends that (`false`). */
export const focusComposer = (compose: boolean): void => update({ compose });

/** Ends `resume`, once the place it asked has taken the keyboard. */
export const resumed = (): void => update({ resume: null });

/** Shows a New Message in place of the selected conversation, to `to` as it starts. */
export function startNewMessage(to: Recipient[] = []): void {
  if (!selection.newMessage) beforeNewMessage = selectedRow(selection);
  update({ conversation: null, focus: null, newMessage: true, to });
}

/** Shows the Assistant's chat in place of the selected conversation. */
export const showAssistant = (): void => update({ conversation: null, focus: null, newMessage: false, assistant: true });

/** Lists the Assistant's chat among the conversations as `listed` has it; `null` lists none. */
export const listAssistant = (listed: Listed | null): void => update({ listed });

/** The Assistant's chat as the list rows it: the unread list has it only while it shows, as it keeps a conversation shown. */
export const listedAssistant = ({ unread, assistant, listed }: Selection): Listed | null => (unread && !assistant ? null : listed);

/** The key of the list's selected row: the conversation shown, or the Assistant's chat. */
export const selectedRow = ({ assistant, conversation }: Selection): ConversationId | typeof ASSISTANT | null => (assistant ? ASSISTANT : conversation);

/** Shows what the list's row under `key` is of, as a click on it does. */
export const selectRow = (key: ConversationId | typeof ASSISTANT): void => (key === ASSISTANT ? showAssistant() : selectConversation(key));

/**
 * Lists only unread conversations, and the one shown (`true`), or every conversation; Messages' View >
 * Filter By > Unread. Turning it on, the selected row is drawn at `slot` of the unread list.
 */
export const showUnreadOnly = (unread: boolean, slot: number | null = null): void => update({ unread, slot: unread ? slot : null });

/** Where the list draws its selected row out of order: in the unread list, at the slot it turned on with. */
export const placedRow = (selection: Selection): Placed | null => {
  const key = selectedRow(selection);
  return selection.unread && selection.slot !== null && key !== null ? { key, slot: selection.slot } : null;
};

/** Shows Add People over the selected conversation (`true`), or ends it. */
export const showAddPeople = (adding: boolean): void => update({ adding });

/**
 * Adds people to the selected conversation, once it has loaded: a group gets them in Add People. A
 * conversation with one person gets no one, as in Messages, so a New Message starts to that person, for
 * the group of them and whoever is chosen next.
 */
export function addPeople(): void {
  const summary = queryClient.getQueryData(conversationQuery(selection.conversation ?? 0).queryKey);
  if (summary?.is_group) showAddPeople(true);
  else if (summary) startNewMessage(summary.members.map(({ address, name }) => ({ address, name })));
}

/** Ends a New Message, showing what was shown before it. */
export const cancelNewMessage = (): void =>
  update(beforeNewMessage === ASSISTANT ? { newMessage: false, assistant: true } : { conversation: beforeNewMessage, focus: null, newMessage: false });

export function selectConversation(conversation: ConversationId): void {
  if (conversation !== selection.conversation) update({ conversation, focus: null });
}

/** Starts the timeline over at `focus`, or at the bottom when `null`, with no thread over it. */
function startOver(conversation: ConversationId, focus: MessageId | null): void {
  anchors.delete(conversation);
  update({ conversation, focus, opened: selection.opened + 1, thread: null });
}

/** Selects the conversation, loads `messageContext` around the message, and pages both ways from there. */
export function openAtMessage(conversation: ConversationId, message: MessageId): void {
  queryClient.removeQueries({ queryKey: timelineKey(conversation), exact: true });
  startOver(conversation, message);
}

/** Scrolls to the latest message, reloading the timeline only when it was paged away from it; the Assistant's chat (`null`) starts over as it is. */
export function jumpToLatest(conversation: ConversationId | null): void {
  if (conversation === null) return update({ opened: selection.opened + 1 });
  const timeline = queryClient.getQueryData<InfiniteData<TimelinePage>>(timelineKey(conversation));
  if (timeline?.pages.at(-1)?.newer) queryClient.removeQueries({ queryKey: timelineKey(conversation), exact: true });
  startOver(conversation, null);
}

/**
 * Gives the keyboard back to the shown tab's place: where the reader left it, or the conversation list in
 * a tab not used yet, as in a window just opened. What had focus went with the tab shown before, and what
 * that tab asked for and was not yet given is asked for no longer.
 */
function resume(): void {
  const place = places[selection.tab] ?? { region: "sidebar" };
  const compose = place.region === "composer";
  update({ compose, resume: compose ? null : place });
}

/**
 * Shows tab `tab` of `tabs`. Another conversation's timeline mounts where the reader left it; a tab on
 * the same conversation shares its timeline, so its place is never read before the old one is saved.
 */
function show(tabs: Selection["tabs"], tab: number): void {
  const shown = tabs[tab] ?? null;
  const assistant = shown === ASSISTANT;
  const conversation = assistant ? null : shown;
  update(conversation === selection.conversation ? { tabs, tab, newMessage: false, assistant } : { tabs, tab, conversation, focus: null, assistant });
  resume();
}

/** Opens a tab on the sidebar's first conversation (else empty, until the sidebar selects it) and shows it. */
export function newTab(): void {
  const first = queryClient.getQueryData(sidebarQuery(selection.unread).queryKey)?.pages[0]?.items[0]?.id ?? null;
  show([...selection.tabs, first], selection.tabs.length);
}

/** Shows the tab at `index`, wrapping around either end. */
export function showTab(index: number): void {
  const tab = (index + selection.tabs.length) % selection.tabs.length;
  if (tab !== selection.tab) show(selection.tabs, tab);
}

/** Closes the tab at `index` (the active one by default), showing the next one; `false` for the only tab. */
export function closeTab(index = selection.tab): boolean {
  const tabs = selection.tabs.toSpliced(index, 1);
  if (tabs.length === 0) return false;
  places.splice(index, 1);
  if (index === selection.tab) show(tabs, Math.min(index, tabs.length - 1));
  else {
    update({ tabs, tab: selection.tab - (index < selection.tab ? 1 : 0) });
    resume();
  }
  return true;
}

// Every id is stale after a reset.
onEvent(events.messageStoreReset, () => {
  anchors.clear();
  places.length = 0;
  update({ conversation: null, focus: null, tabs: [null], tab: 0, newMessage: false });
});
