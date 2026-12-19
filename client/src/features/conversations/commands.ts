import { getCurrentWindow } from "@tauri-apps/api/window";
import { queryClient } from "../../app/providers";
import { commands, type AttachmentId, type ConversationId, type Shared } from "../../bindings";
import { type CommandId, registerCommand, runCommand, settingsQuery } from "../shell";
import { conversationQuery, openAttachment, rows, sidebarQuery } from "./queries";
import { toggleAudioMessage } from "./components/AudioMessage";
import { filterUnread } from "./components/Sidebar";
import { timelineActions } from "./components/Timeline";
import { addPeople, closeTab, getSelection, jumpToLatest, listedAssistant, newTab, placedRow, selectedRow, selectRow, showTab, startNewMessage } from "./selection";
import { scrollTimeline } from "./timelineScroll";

const selected = (): ConversationId | null => getSelection().conversation;
/** Tab and shared-item commands wait while a dialog covers the window, so they never change a tab the reader cannot see or stack dialogs. */
const uncovered = (): boolean => !document.querySelector('[role="dialog"], [role="alertdialog"]');
/** ⌘↑ and ⌘↓ scroll a shown timeline, never one behind a dialog. */
const scrollable = (): boolean => timelineActions.current !== null && uncovered();

/** Selects the row `by` rows away in the sidebar's order, or the first when none is selected. */
function step(by: 1 | -1): void {
  const pages = queryClient.getQueryData(sidebarQuery(getSelection().unread).queryKey)?.pages ?? [];
  const list = rows(pages.flatMap((page) => page.items), listedAssistant(getSelection()), pages.at(-1)?.next != null, placedRow(getSelection()));
  const index = list.findIndex(({ id }) => id === selectedRow(getSelection()));
  const next = list[index < 0 ? 0 : index + by];
  if (next) selectRow(next.id);
}

async function togglePin(id: ConversationId): Promise<void> {
  const { key, pinned } = await queryClient.fetchQuery(conversationQuery(id));
  await (pinned ? commands.unpinConversation(key) : commands.pinConversation(key));
}

/** The attachment tile, or audio message, with keyboard focus. */
function focusedAttachment(): AttachmentId | undefined {
  const element = document.activeElement;
  return element instanceof HTMLElement && element.dataset.attachment ? Number(element.dataset.attachment) : undefined;
}

/** The command of emoji shortcut `slot` (0–9), whose default is ⌃⌘1 to ⌃⌘9, then ⌃⌘0. */
export const emojiShortcut = (slot: number): CommandId => `conversations.emoji_${slot + 1}`;
export const isEmojiShortcut = (id: string): boolean => /^conversations\.emoji_\d+$/.test(id);

/** The focused text field, unless it is read-only, as an emoji shortcut types into it. */
function focusedField(): HTMLTextAreaElement | HTMLInputElement | undefined {
  const field = document.activeElement;
  const typed = field instanceof HTMLTextAreaElement || (field instanceof HTMLInputElement && ["text", "search"].includes(field.type));
  return typed && !field.readOnly ? field : undefined;
}

/** The selected message's tapback while the timeline has focus (its menu and picker render elsewhere). */
const tapback = () => (document.activeElement?.closest('[data-region="timeline"]') ? timelineActions.current?.tapback : undefined);

/**
 * Emoji shortcut `slot` types its `favorite_emoji` where the caret is in the focused text field, as a
 * key would (so ⌘Z undoes it), or else leaves it as a tapback on the selected message. A held key acts
 * once: each tapback is a run through Messages.
 */
function registerEmojiShortcut(slot: number): () => void {
  const emoji = () => queryClient.getQueryData(settingsQuery.queryKey)?.favorite_emoji[slot] ?? null;
  return registerCommand({
    id: emojiShortcut(slot),
    title: `Emoji Shortcut ${slot + 1}`,
    scope: "global",
    defaultShortcut: `mod+ctrl+${(slot + 1) % 10}`,
    once: true,
    enabled: () => emoji() !== null && (focusedField() !== undefined || tapback() !== undefined),
    run: () => (focusedField() ? document.execCommand("insertText", false, emoji()!) : tapback()!(emoji()!)),
  });
}

/** Registers the conversation commands; returns their unregister. */
export function registerConversationCommands(): () => void {
  const unregister = [
    registerCommand({ id: "conversations.next", title: "Next Conversation", scope: "global", defaultShortcut: "alt+down", run: () => step(1) }),
    registerCommand({ id: "conversations.previous", title: "Previous Conversation", scope: "global", defaultShortcut: "alt+up", run: () => step(-1) }),
    registerCommand({
      id: "conversations.pin_toggle",
      title: "Pin or Unpin Conversation",
      scope: "global",
      defaultShortcut: "mod+shift+p",
      enabled: () => selected() !== null,
      run: () => void togglePin(selected()!),
    }),
    registerCommand({
      id: "conversations.jump_latest",
      title: "Jump to Latest Message",
      scope: "global",
      defaultShortcut: "mod+j",
      enabled: () => selectedRow(getSelection()) !== null,
      // The timeline starts over, so focus in it would be lost: it leaves for the composer first, as on Escape.
      run: () => {
        if (document.activeElement?.closest('[data-region="timeline"]')) runCommand("composer.focus");
        jumpToLatest(selected());
      },
    }),
    registerCommand({
      id: "conversations.scroll_up",
      title: "Scroll Messages Up",
      scope: "global",
      defaultShortcut: "mod+up",
      enabled: scrollable,
      run: () => scrollTimeline(-1, true),
    }),
    registerCommand({
      id: "conversations.scroll_down",
      title: "Scroll Messages Down",
      scope: "global",
      defaultShortcut: "mod+down",
      enabled: scrollable,
      run: () => scrollTimeline(1, true),
    }),
    registerCommand({
      id: "conversations.open_attachment",
      title: "Open Attachment",
      scope: "global",
      defaultShortcut: "space",
      enabled: () => focusedAttachment() !== undefined,
      run: () => ("audio" in (document.activeElement as HTMLElement).dataset ? toggleAudioMessage : openAttachment)(focusedAttachment()!),
    }),
    registerCommand({
      id: "conversations.previous_message",
      title: "Select Previous Message",
      scope: "timeline",
      defaultShortcut: "up",
      enabled: () => timelineActions.current !== null,
      run: () => timelineActions.current!.select(-1),
    }),
    registerCommand({
      id: "conversations.next_message",
      title: "Select Next Message",
      scope: "timeline",
      defaultShortcut: "down",
      enabled: () => timelineActions.current !== null,
      run: () => timelineActions.current!.select(1),
    }),
    registerCommand({
      id: "conversations.message_actions",
      title: "Show Message Actions",
      scope: "timeline",
      defaultShortcut: "enter",
      once: true,
      enabled: () => timelineActions.current !== null,
      run: () => timelineActions.current!.showActions(),
    }),
    registerCommand({
      id: "conversations.open_link",
      title: "Open Link or Attachment",
      scope: "timeline",
      defaultShortcut: "mod+enter",
      enabled: () => timelineActions.current?.open !== undefined,
      run: () => timelineActions.current!.open!(),
    }),
    registerCommand({
      id: "conversations.open_thread",
      title: "Show Replies",
      scope: "timeline",
      defaultShortcut: "right",
      enabled: () => timelineActions.current?.thread !== undefined,
      run: () => timelineActions.current!.thread!(),
    }),
    registerCommand({
      id: "conversations.unread_filter",
      title: "Filter by Unread",
      scope: "global",
      defaultShortcut: "mod+ctrl+u",
      run: () => filterUnread(!getSelection().unread),
    }),
    registerCommand({ id: "conversations.new_message", title: "New Message", scope: "global", defaultShortcut: "mod+n", enabled: uncovered, run: () => startNewMessage() }),
    registerCommand({
      id: "conversations.add_people",
      title: "Add People",
      scope: "global",
      defaultShortcut: "mod+shift+a",
      enabled: () => selected() !== null && uncovered(),
      run: addPeople,
    }),
    registerCommand({ id: "conversations.new_tab", title: "New Tab", scope: "global", defaultShortcut: "mod+t", enabled: uncovered, run: newTab }),
    registerCommand({
      id: "conversations.next_tab",
      title: "Show Next Tab",
      scope: "global",
      defaultShortcut: "ctrl+tab",
      enabled: uncovered,
      run: () => showTab(getSelection().tab + 1),
    }),
    registerCommand({
      id: "conversations.previous_tab",
      title: "Show Previous Tab",
      scope: "global",
      defaultShortcut: "shift+ctrl+tab",
      enabled: uncovered,
      run: () => showTab(getSelection().tab - 1),
    }),
    // The only tab's close is the window's, which app-shell turns into hiding it.
    registerCommand({
      id: "conversations.close_tab",
      title: "Close Tab",
      scope: "global",
      defaultShortcut: "mod+w",
      enabled: uncovered,
      run: () => closeTab() || void getCurrentWindow().close(),
    }),
    ...Array.from({ length: 10 }, (_, slot) => registerEmojiShortcut(slot)),
  ];
  return () => unregister.forEach((unregisterCommand) => unregisterCommand());
}

/** Commands owned by the conversation header; none opens over a dialog. */
export function registerHeaderCommands(show: (kind: Shared) => void, toggleInfo: (id: ConversationId) => void): () => void {
  const enabled = () => selected() !== null && uncovered();
  const unregister = [
    registerCommand({
      id: "conversations.group_info",
      title: "Show Group Info",
      scope: "global",
      defaultShortcut: "mod+alt+i",
      once: true,
      enabled: () => {
        const id = selected();
        return id !== null && uncovered() && !!queryClient.getQueryData(conversationQuery(id).queryKey)?.is_group;
      },
      run: () => toggleInfo(selected()!),
    }),
    registerCommand({ id: "conversations.photos", title: "Show Photos", scope: "global", defaultShortcut: "mod+p", enabled, run: () => show("Photos") }),
    registerCommand({ id: "conversations.links", title: "Show Links", scope: "global", defaultShortcut: "mod+l", enabled, run: () => show("Links") }),
  ];
  return () => unregister.forEach((unregisterCommand) => unregisterCommand());
}
