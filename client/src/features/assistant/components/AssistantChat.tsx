import { useInfiniteQuery, useMutation, useQuery } from "@tanstack/react-query";
import { type FocusEvent, type KeyboardEvent, type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { Button as PlainButton } from "react-aria-components";
import { commands, type ChatItem_Serialize as ChatItem, type MessageView_Serialize as MessageView } from "../../../bindings";
import { Button } from "../../../ui";
import { focusSelectedConversation, MessageBubble, openAtMessage, resumed, timelineActions, useSelection } from "../../conversations";
import { runCommand } from "../../shell";
import { chatQuery, deltaQuery, modelQuery } from "../queries";
import styles from "./Assistant.module.css";

/** What ↑ and ↓ move over: each message's text. */
const STOP = "[data-message] [data-part]";
/** How long after it was sent the reader's message still grows into place, and how, as a conversation's does. */
const JUST_SENT = 1000;
const RISE = { duration: 320, easing: "cubic-bezier(0.2, 0.9, 0.3, 1)" };

/** Why a run stopped short, in words. */
const reasons: Record<string, string> = {
  "assistant.not_configured": "Choose a model in Settings to use the Assistant.",
  "assistant.offline": "The model could not be reached.",
  "assistant.unauthorized": "The model's service refused the API key.",
  "assistant.not_found": "The model's service has no such model, or no such URL.",
  "assistant.rate_limited": "Too many requests. Try again in a minute.",
  "assistant.model": "The assistant could not answer.",
};
/** The failures Settings fixes. */
const SETTINGS = new Set(["assistant.not_configured", "assistant.unauthorized", "assistant.not_found"]);

/** A row of the chat: a message, or a line that is not one. */
type Row = { message: MessageView; text?: ReactNode; writing?: boolean } | { key: string; line: ReactNode };

/** Text of the chat as the message a conversation's timeline draws: the reader's on the right, the assistant's on the left. */
const bubble = (id: number, sent_at: number, from_me: boolean, body: string): MessageView => ({
  id,
  guid: `assistant-${id}`,
  conversation: 0,
  from_me,
  sender: null,
  service: "IMessage",
  sent_at,
  delivered_at: null,
  read_at: null,
  edited_at: null,
  state: "Visible",
  body,
  event: null,
  reply_to: null,
  replies: 0,
  reactions: [],
  attachments: [],
  links: [],
  mentions: [],
});

/** An answer's text, each `[m<id>]` a link to the message a tool returned with that id; plain on a stale item. */
function Answer({ text, places }: { text: string; places?: Map<number, number> }) {
  return text.split(/(\[m\d+\])/).map((part, index) => {
    const message = Number(/^\[m(\d+)\]$/.exec(part)?.[1]);
    const conversation = places?.get(message);
    if (conversation === undefined) return part;
    return (
      <PlainButton key={index} className={styles.citation} aria-label="Open the message this is from" onPress={() => openAtMessage(conversation, message)}>
        ↗
      </PlainButton>
    );
  });
}

/**
 * The Assistant's chat, in a conversation's timeline's place and drawn as one: each message is a
 * conversation's bubble, the reader's right and the assistant's left, with a time above the oldest and
 * after an hour's gap. What the assistant read to answer is not shown; an answer's citations open the
 * messages it used. It answers the timeline's keys: ↑ and ↓ move over its messages, Escape goes to the
 * message field, and ← to the conversation list.
 */
export function AssistantChat() {
  const { data, hasNextPage, fetchNextPage, isError } = useInfiniteQuery(chatQuery);
  const { data: delta = "" } = useQuery(deltaQuery);
  const { data: model, isSuccess: modelLoaded } = useQuery(modelQuery);
  const { opened, resume } = useSelection();
  const retry = useMutation({ mutationFn: () => commands.retryAssistant() });

  const newest = data?.pages[0];
  const items: ChatItem[] = data?.pages.toReversed().flatMap((page) => page.items) ?? [];
  const running = newest?.state === "Running";
  const unfinished = typeof newest?.state === "object" ? newest.state.Unfinished : undefined;

  // The conversation of every message a tool returned, which a citation opens.
  const places = new Map<number, number>();
  for (const { item, stale } of items) {
    if (item.type !== "results") continue;
    if (stale) continue;
    for (const { output } of item.results) {
      if (output.type === "hits") output.hits.forEach((hit) => places.set(hit.message, hit.conversation));
      if (output.type === "messages") output.messages.forEach((message) => places.set(message.id, message.conversation));
    }
  }
  // The answer being written follows the newest message as a bubble of its own.
  const rows = items.flatMap(({ id, created_at, item, stale }): Row[] =>
    item.type === "user"
      ? [{ message: bubble(id, created_at, true, item.text) }]
      : item.type === "assistant" && item.text
        ? [{ message: bubble(id, created_at, false, item.text), text: <Answer text={item.text} places={stale ? undefined : places} /> }]
        : item.type === "summary"
          ? [{ key: `summary-${id}`, line: <p className={styles.note}>Earlier messages were summarized</p> }]
          : [],
  );
  if (running) rows.push({ message: bubble(0, items.at(-1)?.created_at ?? 0, false, delta || "…"), writing: true });
  // A message's neighbor, when that is a message too: a line between two ends the run of bubbles.
  const at = (index: number) => {
    const row = rows[index];
    return row && "message" in row ? row.message : undefined;
  };

  // The newest message stays in view as the chat grows, as a conversation's does, and ⌘J comes back to it.
  const scroller = useRef<HTMLDivElement>(null);
  const last = items.at(-1)?.id;
  useEffect(() => {
    if (scroller.current) scroller.current.scrollTop = scroller.current.scrollHeight;
  }, [last, delta, running, opened]);
  // The reader's message just sent grows from the field's corner, as a conversation's does; one that
  // shows with the chat is just there.
  const sent = items.findLast(({ item }) => item.type === "user");
  const risen = useRef(sent?.id);
  useLayoutEffect(() => {
    const was = risen.current;
    risen.current = sent?.id;
    if (!sent || sent.id === was || Date.now() - sent.created_at > JUST_SENT || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    scroller.current?.querySelector(`[data-message="${sent.id}"] [data-bubble]`)?.animate?.({ transform: ["scale(0.6)", "none"], opacity: [0, 1], transformOrigin: ["100% 100%", "100% 100%"] }, RISE);
  }, [sent?.id]);

  // The timeline's keyboard commands act here while this is what shows: the selection is the message
  // with focus, and ↓ past the newest leaves for the message field.
  const [selected, setSelected] = useState<{ message: number; part?: string }>();
  useEffect(() => {
    timelineActions.current = {
      select: (by) => {
        const stops = [...scroller.current!.querySelectorAll<HTMLElement>(STOP)];
        const index = stops.indexOf(document.activeElement?.closest<HTMLElement>(STOP) ?? scroller.current!);
        const next = by === "latest" || index < 0 ? stops.at(-1) : stops[index + by];
        if (next) next.focus();
        else if (by === 1) runCommand("composer.focus");
      },
      // A message of the chat has no menu.
      showActions: () => {},
      open: undefined,
      tapback: undefined,
      thread: undefined,
    };
    return () => {
      timelineActions.current = null;
    };
  }, []);
  // A tab shown again that the reader left here gives the keyboard back to the message it was on.
  useEffect(() => {
    if (resume?.region !== "timeline") return;
    (scroller.current?.querySelector<HTMLElement>(`[data-message="${resume.message}"] [data-part]`) ?? scroller.current)?.focus();
    resumed();
  }, [resume]);
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape" && !event.repeat) runCommand("composer.focus");
    else if (event.key === "ArrowLeft" && !(event.shiftKey || event.altKey || event.metaKey || event.ctrlKey)) focusSelectedConversation();
  };
  // The selection ends once focus leaves the chat, as a timeline's does.
  const onBlur = (event: FocusEvent) => event.currentTarget.contains(event.relatedTarget) || setSelected(undefined);

  return (
    <div ref={scroller} className={styles.chat} tabIndex={-1} onKeyDown={onKeyDown} onBlur={onBlur}>
      {hasNextPage && <Button variant="secondary" onPress={() => void fetchNextPage()}>Show Earlier</Button>}
      {isError && <p role="alert" className={styles.note}>The chat did not load.</p>}
      <div role="list" aria-label="Messages with Assistant">
        {rows.map((row, index) =>
          "line" in row ? (
            <div key={row.key} role="listitem">{row.line}</div>
          ) : (
            <div
              key={row.message.id}
              role="listitem"
              className={styles.item}
              data-message={row.writing ? undefined : row.message.id}
              aria-live={row.writing ? "polite" : undefined}
              onFocus={(event) => setSelected({ message: row.message.id, part: (event.target as HTMLElement).closest<HTMLElement>("[data-part]")?.dataset.part })}
            >
              <MessageBubble
                message={row.message}
                previous={at(index - 1)}
                next={at(index + 1)}
                group={false}
                oldest={index === 0 && !hasNextPage}
                selected={selected?.message === row.message.id ? selected.part : undefined}
                text={row.text}
              />
            </div>
          ),
        )}
      </div>
      {unfinished && (
        <p className={styles.note} role="status">
          {unfinished.code === null ? "Stopped." : (reasons[unfinished.code] ?? "Something went wrong.")}{" "}
          {unfinished.code !== null && SETTINGS.has(unfinished.code) && (
            <Button variant="secondary" onPress={() => runCommand("shell.settings")}>Settings…</Button>
          )}{" "}
          <Button variant="secondary" onPress={() => retry.mutate()} isDisabled={retry.isPending}>Try Again</Button>
        </p>
      )}
      {!unfinished && modelLoaded && model === null && (
        <p className={styles.note} role="status">
          {reasons["assistant.not_configured"]}{" "}
          <Button variant="secondary" onPress={() => runCommand("shell.settings")}>Settings…</Button>
        </p>
      )}
    </div>
  );
}
