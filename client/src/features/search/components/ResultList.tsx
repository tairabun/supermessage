import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useEffect, useId, useMemo, useState } from "react";
import { Collection, Header, ListBoxLoadMoreItem, ListBoxSection, ListLayout, Virtualizer } from "react-aria-components";
import type { CommandError, ConversationHit, ConversationId, MatchedField, SearchHit_Serialize as SearchHit, SearchRequest, Snippet } from "../../../bindings";
import { Button, ListBox, ListBoxItem, marked } from "../../../ui";
import { useTimeZone } from "../../shell";
import { conversationsQuery, searchQuery } from "../queries";
import { PreviewPane } from "./PreviewPane";
import styles from "./ResultList.module.css";

const ROW = 58;
const GAP = 1;
const PADDING = 4;
const HEADING = 24;

const MATCHED: Record<MatchedField, string> = { Body: "Message", Url: "Link", LinkTitle: "Link title", AttachmentName: "Attachment name" };

/** The snippet with each highlight, a UTF-16 range, marked. */
const Highlighted = ({ snippet: { text, highlights } }: { snippet: Snippet }) => <>{marked(text, highlights)}</>;

/**
 * Every hit of `request` in a virtualized list box (React Aria's virtualizer, so arrow keys reach rows
 * that are not mounted), with the exact total, beside the preview of the selected hit. Pages load
 * near the end; an expired session runs the search again. Rows are keyed by session, so a hit from a
 * replaced session is never previewed. Acting on a hit opens it, except a recently deleted hit, which
 * stays in the preview. Conversations whose name matches come first, in their own section, and the
 * first row is focused and selected as the results arrive.
 */
export function ResultList({
  request,
  onOpen,
  onOpenConversation,
}: {
  request: SearchRequest;
  onOpen: (hit: SearchHit) => void;
  onOpenConversation: (conversation: ConversationId) => void;
}) {
  const { data, error, hasNextPage, isFetchingNextPage, isError, fetchNextPage, refetch } = useInfiniteQuery(searchQuery(request));
  const code = (error as CommandError | null)?.code;
  const expired = code === "search.session_expired";
  useEffect(() => {
    if (expired) void refetch();
  }, [expired, refetch]);
  const { data: chats = [], isPending: chatsPending } = useQuery(conversationsQuery(request.text));
  // Held back until the conversations settle, so the row focused first is never pushed down by them.
  const hits = chatsPending ? [] : (data?.pages.flatMap((page) => page.hits.map((hit, index) => ({ id: `${page.session}:${page.offset}:${index}`, hit }))) ?? []);
  const [selected, setSelected] = useState<string>();
  // In every row id: React Aria's autocomplete never moves to a row whose id it already holds, so a conversation that
  // also heads the next query's list would look selected there and not open on Enter.
  const list = useId();
  const active = hits.find(({ id }) => id === selected)?.hit;
  const total = data?.pages[0]?.total;

  return (
    <>
      <div className={styles.results}>
        <p className={styles.total} aria-live="polite">
          {total !== undefined && `${total.toLocaleString()} ${total === 1 ? "result" : "results"}`}
        </p>
        <Virtualizer layout={ListLayout} layoutOptions={{ rowHeight: ROW, headingHeight: HEADING, gap: GAP, padding: PADDING }}>
          <ListBox
            aria-label="Results"
            autoFocus="first"
            selectionMode="single"
            selectionBehavior="replace"
            escapeKeyBehavior="none"
            selectedKeys={selected === undefined ? [] : [selected]}
            onSelectionChange={(keys) => keys !== "all" && keys.forEach((key) => setSelected(key as string))}
            style={{ flex: 1, minHeight: 0, overflow: "auto" }}
          >
            {chats.length > 0 && (
              <ListBoxSection>
                <Header className={styles.heading}>Conversations</Header>
                <Collection items={chats.map((chat) => ({ id: `${list}:conversation:${chat.conversation}`, chat }))}>
                  {({ id, chat }) => (
                    <ListBoxItem id={id} textValue={chat.title} onAction={() => onOpenConversation(chat.conversation)}>
                      <Chat chat={chat} />
                    </ListBoxItem>
                  )}
                </Collection>
              </ListBoxSection>
            )}
            <ListBoxSection aria-label="Messages">
              {chats.length > 0 && <Header className={styles.heading}>Messages</Header>}
              <Collection items={hits}>
                {({ id, hit }) => (
                  <ListBoxItem id={id} textValue={hit.snippet.text} onAction={() => (hit.recently_deleted ? setSelected(id) : onOpen(hit))}>
                    <Hit hit={hit} />
                  </ListBoxItem>
                )}
              </Collection>
            </ListBoxSection>
            <ListBoxLoadMoreItem isLoading={isFetchingNextPage} onLoadMore={() => hasNextPage && !isFetchingNextPage && !isError && void fetchNextPage()} />
          </ListBox>
        </Virtualizer>
        {isError && !expired && (
          <p className={styles.error} role="alert">
            Search failed ({code ?? "unknown"}). <Button onPress={() => void refetch()}>Retry</Button>
          </p>
        )}
      </div>
      <PreviewPane hit={active} />
    </>
  );
}

/** A conversation by name: its title, and its members when they are not the title. */
function Chat({ chat }: { chat: ConversationHit }) {
  return (
    <span className={styles.hit}>
      <span className={styles.sender}>{chat.title}</span>
      {chat.members !== chat.title && <span className={styles.snippet}>{chat.members}</span>}
      <span className={styles.labels}>Conversation</span>
    </span>
  );
}

function Hit({ hit }: { hit: SearchHit }) {
  const zone = useTimeZone();
  const time = useMemo(() => new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short", timeZone: zone }), [zone]);
  return (
    <span className={styles.hit}>
      <span className={styles.line}>
        <span className={styles.sender}>{hit.sender ?? "You"}</span>
        <span className={styles.conversation}>{hit.conversation_title}</span>
        <time className={styles.time} dateTime={new Date(hit.sent_at).toISOString()}>
          {time.format(hit.sent_at)}
        </time>
      </span>
      <span className={styles.snippet}>
        <Highlighted snippet={hit.snippet} />
      </span>
      <span className={styles.labels}>
        {MATCHED[hit.matched]}
        {hit.recently_deleted && <span className={styles.deleted}>Recently deleted in Messages</span>}
      </span>
    </span>
  );
}
