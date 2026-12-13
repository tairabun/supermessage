import { queryOptions } from "@tanstack/react-query";
import { onEvent } from "../../app/events";
import { queryClient } from "../../app/providers";
import { commands, events, type ConversationKey, type MessageView_Serialize as MessageView, type OperationId, type Operation_Serialize as Operation } from "../../bindings";

/** Never invalidated: the composer owns it while it is mounted and writes each save into it. */
export const draftQuery = (conversation: ConversationKey) =>
  queryOptions({ queryKey: ["sending", "get_draft", conversation], queryFn: () => commands.getDraft(conversation) });

/** A message sent through Messages' own field: a reply to `message`, or one that mentions people (`mentions`). */
export interface Through {
  id: string;
  body: string;
  message?: MessageView;
  mentions: boolean;
  created_at: number;
}

/**
 * What a conversation sends through Messages' own field, which takes seconds and queues no operation:
 * those on their way (`sending`), oldest first, and the last one not sent (`failed`: why, and its
 * `body`, after that of any before it, a line each, until a field has taken them back). No command returns it: `sendThrough` and the composer
 * write it, and it is kept while the app runs.
 */
export const replyQuery = (conversation: ConversationKey) =>
  queryOptions({
    queryKey: ["sending", "reply_to_message", conversation],
    queryFn: (): { sending: Through[]; failed?: Through & { error: string } } => ({ sending: [] }),
    gcTime: Infinity,
  });

/** A file staged for sending: `id` is its send's idempotency key, `path` its staged copy. */
export interface Attachment {
  id: string;
  path: string;
}

/**
 * The files a conversation's field holds, not sent yet. No command returns them: the composer
 * writes them, and they are kept while the app runs.
 */
export const attachmentsQuery = (conversation: ConversationKey) =>
  queryOptions({ queryKey: ["sending", "send_attachment", conversation], queryFn: (): Attachment[] => [], gcTime: Infinity });

const PIECE = 4 * 1024 * 1024;

/** Stages a pasted file for the send `id`, 4 MiB a call; returns its staged path. */
export async function attachPasted(id: string, file: File): Promise<string> {
  let path = "";
  for (let offset = 0; offset < file.size || !path; offset += PIECE) {
    path = await commands.attachData(id, file.name, Array.from(new Uint8Array(await file.slice(offset, offset + PIECE).arrayBuffer())));
  }
  return path;
}

/**
 * The sends whose operation stays in its conversation's list though no command lists it: one shown
 * before its command has queued it (`showSend`), and one observed, while its message reaches the timeline.
 */
const held = new Set<OperationId>();
/** How long an observed send stays listed, in ms: its message is in the store by then, and in the timeline moments later. */
const LANDS_WITHIN = 10_000;

/** A conversation's open sends, oldest first, with those `held`. */
export const operationsQuery = (conversation: ConversationKey) =>
  queryOptions({
    queryKey: ["sending", "list_operations", conversation],
    queryFn: async ({ client, queryKey }): Promise<Operation[]> => {
      const listed = await commands.listOperations(conversation);
      const shown = client.getQueryData<Operation[]>(queryKey) ?? [];
      return [...shown.filter(({ id }) => held.has(id) && !listed.some((operation) => operation.id === id)), ...listed].sort((a, b) => a.created_at - b.created_at);
    },
  });

/**
 * Shows `body` as a queued send of `conversation` at once, before `sendMessage` queues it under `id`.
 * Returns what ends that once the command has answered: the list is then read again, and holds the
 * operation or, when it was not queued, does not.
 */
export function showSend(id: OperationId, conversation: ConversationKey, body: string): () => void {
  const { queryKey } = operationsQuery(conversation);
  const now = Date.now();
  const operation: Operation = { id, conversation, body, state: "Queued", failure: null, service: null, retry_of: null, created_at: now, updated_at: now, attachment: null };
  held.add(id);
  queryClient.setQueryData(queryKey, (shown = []) => [...shown, operation]);
  return () => {
    held.delete(id);
    void queryClient.invalidateQueries({ queryKey });
  };
}

/** Sends through Messages' own field go one at a time, in the order they were asked for. */
let through: Promise<unknown> = Promise.resolve();

/**
 * Shows `sent` as a message of `conversation` on its way at once, then has Messages `send` it, after
 * any asked for earlier. Sent, it stays shown for `LANDS_WITHIN`, while its message reaches the
 * timeline; not sent, it leaves at once, and is the conversation's `failed`.
 */
export function sendThrough(conversation: ConversationKey, sent: Through, send: () => Promise<unknown>): void {
  const { queryKey } = replyQuery(conversation);
  const leave = (error?: string) =>
    queryClient.setQueryData(
      queryKey,
      (held) => held && { sending: held.sending.filter(({ id }) => id !== sent.id), failed: error ? { ...sent, error, body: [held.failed?.body, sent.body].filter(Boolean).join("\n") } : held.failed },
    );
  queryClient.setQueryData(queryKey, (held) => ({ ...held, sending: [...(held?.sending ?? []), sent] }));
  through = through.then(send).then(
    () => void setTimeout(leave, LANDS_WITHIN),
    ({ code = "unknown" }: { code?: string }) => {
      leave(code);
      if (code === "sending.accessibility_denied") void commands.requestAccessibility();
    },
  );
}

export const automationStatusQuery = queryOptions({
  queryKey: ["sending", "get_automation_status"],
  queryFn: () => commands.getAutomationStatus(),
});

onEvent(events.sendingOperationChanged, ({ id, conversation, state }) => {
  const { queryKey } = operationsQuery(conversation);
  const read = () => void queryClient.invalidateQueries({ queryKey });
  if (state !== "Observed") return read();
  // An observed send's message is in the store, on its way into the timeline: the send stays listed, as
  // observed, so its bubble shows until the message does (`useUnsent`), and is read off the list after.
  held.add(id);
  queryClient.setQueryData(queryKey, (shown) => shown?.map((operation) => (operation.id === id ? { ...operation, state } : operation)));
  setTimeout(() => {
    held.delete(id);
    read();
  }, LANDS_WITHIN);
});

/** Shows the system prompt once, then refetches the status. */
export async function requestAutomation(): Promise<void> {
  await commands.requestAutomation();
  await queryClient.invalidateQueries({ queryKey: automationStatusQuery.queryKey });
}
