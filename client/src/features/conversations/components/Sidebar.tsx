import { useInfiniteQuery } from "@tanstack/react-query";
import { type KeyboardEvent, useEffect, useRef } from "react";
import { Button, Collection, ListBox, ListBoxItem, ListBoxLoadMoreItem, ListLayout, ToggleButton, Virtualizer } from "react-aria-components";
import { Button as TextButton } from "../../../ui";
import { formatShortcut, runCommand, useCommand } from "../../shell";
import { formatAddresses, formatListTime } from "../format";
import { ASSISTANT, rows, sidebarQuery, type Row } from "../queries";
import { focusComposer, getSelection, listedAssistant, resumed, selectConversation, selectedRow, selectRow, showUnreadOnly, useSelection } from "../selection";
import { AssistantAvatar, Avatar } from "./Avatar";
import styles from "./Sidebar.module.css";

/** The virtualizer's row height; `.item` in the stylesheet is exactly this tall. */
const ROW = 58;

/**
 * The search field, then conversations as the store orders them, pinned first, each as Messages shows
 * it: an unread dot, picture, name, the latest message's time, and two lines of it. The Assistant's chat
 * is a row among them, where its latest message places it (`rows`). React Aria's own
 * virtualizer renders only the rows in view but keeps every loaded row in the collection, so arrow
 * keys, Home and End, typeahead, and VoiceOver's position reach rows that are not mounted. The next
 * page loads near the end; a failed load stops until the reader retries. The filter beside the search
 * field lists only unread conversations, and the one shown, as Messages' View > Filter By > Unread.
 */
export function Sidebar() {
  const selection = useSelection();
  const { conversation: selected, newMessage, assistant, resume, unread } = selection;
  const { data, hasNextPage, isFetchingNextPage, isError, isPlaceholderData, fetchNextPage, refetch } = useInfiniteQuery(sidebarQuery(unread, () => getSelection().conversation));
  const conversations = data?.pages.flatMap((page) => page.items) ?? [];
  const list = rows(conversations, listedAssistant(selection), hasNextPage);
  const row = selectedRow(selection);
  const search = useCommand("search.open");
  const first = conversations[0]?.id;

  // Use the real initial state, not a preview-only selection. Check the current store so a selection
  // made through search or the keyboard while the page loads is never overwritten by a stale effect.
  useEffect(() => {
    const { conversation, newMessage, assistant } = getSelection();
    if (first !== undefined && selected === null && conversation === null && !newMessage && !assistant) selectConversation(first);
  }, [first, selected, newMessage, assistant]);

  // When the window opens or becomes active with nothing focused, the selected row (else the list) takes
  // focus so ↑ and ↓ work from it, even after a selection made elsewhere. Not before a row is
  // selected: a list focused while empty keeps no focused row, so its first ↓ would land on the row
  // already selected and ↑ on the last.
  const ref = useRef<HTMLDivElement>(null);
  const hasSelection = row !== null;
  useEffect(() => {
    if (!hasSelection) return;
    const focus = () => document.activeElement === document.body && focusSelectedConversation();
    focus();
    window.addEventListener("focus", focus);
    return () => window.removeEventListener("focus", focus);
  }, [hasSelection]);

  // A selection made elsewhere (⌥↓, `openAtMessage`) scrolls its row into view.
  const index = list.findIndex(({ id }) => id === row);
  useEffect(() => {
    const list = ref.current?.querySelector<HTMLElement>('[role="listbox"]');
    if (index < 0 || !list) return;
    const top = index * ROW;
    if (top < list.scrollTop) list.scrollTop = top;
    else if (top + ROW > list.scrollTop + list.clientHeight) list.scrollTop = top + ROW - list.clientHeight;
  }, [index]);
  // A tab shown again that the reader left here, or a new one, gives the selected row the keyboard back,
  // a frame later: by then the list has scrolled to the row and rendered it. Not once another tab shows.
  useEffect(() => {
    if (resume?.region !== "sidebar") return;
    const frame = requestAnimationFrame(() => {
      focusSelectedConversation();
      resumed();
    });
    return () => cancelAnimationFrame(frame);
  }, [resume]);

  // Return or → on a row moves into the conversation's composer; Escape or ← there comes back
  // (focusSelectedConversation). Caught before the row, which would take Return as a press.
  const enter = (event: KeyboardEvent) => {
    const plain = !(event.shiftKey || event.altKey || event.metaKey || event.ctrlKey);
    if (!plain || !["Enter", "ArrowRight"].includes(event.key) || (event.target as Element).getAttribute("role") !== "option") return;
    event.preventDefault();
    event.stopPropagation();
    runCommand("composer.focus");
  };

  return (
    <div ref={ref} className={styles.sidebar} onKeyDownCapture={enter}>
      <div className={styles.titlebar} data-tauri-drag-region />
      <div className={styles.tools}>
        <Button className={styles.search} aria-label="Search" onPress={search.run}>
          <svg viewBox="0 0 16 16" aria-hidden="true" className={styles.glass}>
            <circle cx="6.75" cy="6.75" r="4.75" />
            <path d="m10.5 10.5 3.75 3.75" />
          </svg>
          Search
          {search.shortcut && <kbd className={styles.shortcut} aria-hidden="true">{formatShortcut(search.shortcut)}</kbd>}
        </Button>
        {/* Messages' filter glyph: three lines, each shorter, filled while it filters. */}
        <ToggleButton
          className={styles.filter}
          aria-label="Show only unread conversations"
          isSelected={unread}
          onChange={showUnreadOnly}
        >
          <svg viewBox="0 0 16 16" aria-hidden="true">
            <circle cx="8" cy="8" r="6.75" />
            <path d="M4.75 6h6.5M6 8.25h4M7.25 10.5h1.5" />
          </svg>
        </ToggleButton>
      </div>
      {conversations.some(({ pinned }) => pinned) && (
        <div className={styles.pins} role="group" aria-label="Pinned conversations">
          {conversations.filter(({ pinned }) => pinned).slice(0, 3).map((conversation) => (
            <Button
              key={conversation.id}
              className={styles.pinned}
              aria-label={`Open pinned conversation ${formatAddresses(conversation.title)}`}
              aria-pressed={selected === conversation.id}
              onPress={() => {
                selectConversation(conversation.id);
                focusComposer(true);
              }}
            >
              <Avatar members={conversation.members} group={conversation.is_group} size={56} />
              <span>{formatAddresses(conversation.title)}</span>
            </Button>
          ))}
        </div>
      )}
      {/* As Messages lists a New Message being written, above every conversation. */}
      {newMessage && (
        <div className={`${styles.item} ${styles.draft}`} data-selected>
          <span className={styles.text}>
            <span className={styles.title}>New Message</span>
          </span>
        </div>
      )}
      {/* Messages' words for its own empty Unread list; the empty list stays below it to keep the keyboard. */}
      {unread && list.length === 0 && !newMessage && data && !isPlaceholderData && !hasNextPage && !isError && (
        <div className={styles.empty} role="status">
          <p className={styles.emptyTitle}>No Unread Messages</p>
          <p>Messages that are unread will appear here.</p>
        </div>
      )}
      <Virtualizer layout={ListLayout} layoutOptions={{ rowHeight: ROW }}>
        <ListBox
          aria-label="Conversations"
          className={styles.list}
          selectionMode="single"
          selectionBehavior="replace"
          disallowEmptySelection
          selectedKeys={row === null ? [] : [row]}
          onSelectionChange={(keys) => keys !== "all" && keys.forEach((key) => selectRow(key as Row["id"]))}
        >
          <Collection items={list}>{(item) => <Item row={item} />}</Collection>
          <ListBoxLoadMoreItem isLoading={isFetchingNextPage} onLoadMore={() => hasNextPage && !isFetchingNextPage && !isError && void fetchNextPage({ cancelRefetch: false })} />
        </ListBox>
      </Virtualizer>
      {isError && (
        <p className={styles.error} role="alert">
          Conversations did not load. <TextButton onPress={() => void refetch()}>Retry</TextButton>
        </p>
      )}
    </div>
  );
}

/** Focuses the selected conversation's row (else the conversation list), so ↑ and ↓ move from it. */
export function focusSelectedConversation(): void {
  const list = document.querySelector<HTMLElement>('[role="listbox"][aria-label="Conversations"]');
  (list?.querySelector<HTMLElement>('[aria-selected="true"]') ?? list)?.focus();
}

/** A row: a conversation's, or the Assistant's chat's, which has its own picture and is never unread or pinned. */
function Item({ row }: { row: Row }) {
  const title = formatAddresses(row.title);
  const conversation = row.id === ASSISTANT ? undefined : row;
  return (
    <ListBoxItem id={row.id} textValue={title} className={styles.item} onPress={({ pointerType }) => pointerType !== "keyboard" && focusComposer(true)}>
      {conversation?.unread && <span role="img" aria-label="Unread" className={styles.unread} />}
      {conversation ? <Avatar members={conversation.members} group={conversation.is_group} /> : <AssistantAvatar />}
      <span className={styles.text}>
        <span className={styles.heading}>
          <span className={styles.title}>
            {conversation?.pinned && (
              <svg viewBox="0 0 12 12" role="img" aria-label="Pinned" className={styles.pin}>
                <path d="M4 1h4l-.6 3.4L9.5 6.5v1h-3V11L6 12l-.5-1V7.5h-3v-1l2.1-2.1Z" />
              </svg>
            )}
            {title}
          </span>
          {row.last_message_at !== null && <span className={styles.time}>{formatListTime(row.last_message_at)}</span>}
        </span>
        {/* A tapback's line names who left it, by their number when they are no contact. */}
        <span className={styles.preview}>{formatAddresses(row.preview ?? "")}</span>
      </span>
    </ListBoxItem>
  );
}
