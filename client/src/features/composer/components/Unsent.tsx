import { useQuery } from "@tanstack/react-query";
import { useCallback, useState } from "react";
import {
  commands,
  type ConversationKey,
  type FailureCode,
  type MessageId,
  type MessageView_Serialize as MessageView,
  type Operation_Serialize as Operation,
  type Service,
} from "../../../bindings";
import { Button } from "../../../ui";
import type { Unsent } from "../../conversations";
import { operationsQuery, replyQuery } from "../queries";
import { fileName, StagedFile } from "./StagedFile";
import styles from "./Unsent.module.css";
import { useAction } from "./useAction";

const FAILURES: Record<FailureCode, string> = {
  AutomationDenied: "Supermessage isn't allowed to control Messages.",
  TargetMissing: "Messages couldn't find this conversation.",
  RecipientsChanged: "The people in this conversation changed.",
  SourceReplaced: "Your Messages history was replaced.",
  AutomationFailed: "Messages couldn't send it.",
};

const NONE: Operation[] = [];

/** Whether a send is on its way: queued, with Messages, or observed and not in the timeline yet; not one that failed or went unconfirmed. */
const onItsWay = ({ state }: Operation): boolean => state !== "Failed" && state !== "Unknown";

/**
 * Whether `message` is what `operation` sent, as the send worker tells: the user's, sent since it was
 * queued, with exactly its text, or for a file with that file alone (names compared composed).
 */
const sent = (operation: Operation, message: MessageView): boolean =>
  message.from_me &&
  message.sent_at >= operation.created_at &&
  (message.body ?? "") === operation.body &&
  (operation.attachment === null || (message.attachments.length === 1 && message.attachments[0]!.name?.normalize() === fileName(operation.attachment).normalize()));

/** The user's message on its way as the bubble it will be, in `service`: `guid` is no message's. */
export const outgoing = (guid: string, body: string | null, service: Service, sent_at: number): MessageView => ({
  id: 0,
  guid,
  conversation: 0,
  from_me: true,
  sender: null,
  service,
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

/**
 * The timeline's `unsent` for a conversation (its key and its chats' services, newest first): each
 * open send, and each message on its way through Messages' own field, as the bubble its message will
 * be, in the service it goes by, oldest first; a reply as one in its thread. One on its way leaves as
 * soon as its message is among `messages`, the oldest send taking the oldest message, so the two
 * never show together; nothing under it says delivered, and it leaves this list otherwise only once
 * sent or dismissed.
 */
export function useUnsent(conversation?: { key: ConversationKey; services: Service[] }): (messages: MessageView[]) => Unsent[] {
  const { data: operations = NONE } = useQuery({ ...operationsQuery(conversation?.key ?? ""), enabled: conversation !== undefined });
  const { data: through } = useQuery({ ...replyQuery(conversation?.key ?? ""), enabled: conversation !== undefined });
  const services = conversation?.services;
  return useCallback(
    (messages) => {
      // A retried operation keeps its row; its retry is the one to act on.
      const retried = new Set(operations.map(({ retry_of }) => retry_of));
      const taken = new Set<MessageId>();
      /** Whether a message no send has taken yet is this send's (`is`), which then takes it. */
      const landed = (is: (message: MessageView) => boolean): boolean => {
        const found = messages.find((message) => !taken.has(message.id) && is(message));
        if (found) taken.add(found.id);
        return found !== undefined;
      };
      const service = (services?.includes("IMessage") ? "IMessage" : services?.[0]) ?? "IMessage";
      // One sent through Messages' own field takes its message first: the thread it is in tells it
      // from a queued send's. Messages words a mention its own way, so text with one is not compared.
      const direct = (through?.sending ?? []).flatMap(({ id, body, message, mentions, created_at }): Unsent[] => {
        const reply_to = message ? (message.reply_to ?? { guid: message.guid, message: message.id, preview: message.body }) : null;
        const its = (sent: MessageView) =>
          sent.from_me && sent.sent_at >= created_at && sent.reply_to?.guid === reply_to?.guid && (mentions ? sent.mentions.length > 0 : sent.body === body);
        return landed(its) ? [] : [{ key: id, message: { ...outgoing(id, body, service, created_at), reply_to, replies: message ? message.replies + 1 : 0 } }];
      });
      const queued = operations.flatMap((operation): Unsent[] => {
        if (onItsWay(operation) && landed((message) => sent(operation, message))) return [];
        const message = outgoing(operation.id, operation.attachment ? null : operation.body, operation.service ?? service, operation.created_at);
        return [{ key: operation.id, message, status: <Status operation={operation} retried={retried.has(operation.id)} /> }];
      });
      return [...queued, ...direct].sort((a, b) => a.message.sent_at - b.message.sent_at);
    },
    [operations, through, services],
  );
}

/**
 * What shows under a send's bubble: its file, which the bubble does not hold, and for one that was
 * not sent or not confirmed, that and what to do about it. Text on its way has nothing under it, as
 * in Messages.
 */
function Status({ operation, retried }: { operation: Operation; retried: boolean }) {
  const [inspecting, setInspecting] = useState(false);
  const retry = useAction((id) => commands.retrySend(id, operation.id));
  const dismiss = useAction(() => commands.dismissSend(operation.id));
  const { state } = operation;
  const pending = onItsWay(operation);
  if (pending && !operation.attachment) return null;
  return (
    <div className={styles.status}>
      {operation.attachment && (
        <p className={styles.file}>
          <StagedFile path={operation.attachment} />
        </p>
      )}
      {!pending && (
        <p className={styles.note}>
          {state === "Failed" ? "Not sent" : "May not have sent"}
          {operation.failure && ` · ${FAILURES[operation.failure]}`}
        </p>
      )}
      {inspecting && (
        <p className={styles.note}>
          Messages didn't confirm this send, so it may or may not have gone out. Check Messages before retrying: a retry can
          send it twice.
        </p>
      )}
      {(retry.error ?? dismiss.error) && (
        <p role="alert" className={styles.note}>
          {retry.error ? `Couldn't retry (${retry.error})` : `Couldn't dismiss (${dismiss.error})`}
        </p>
      )}
      {!pending && (
        <div className={styles.actions}>
          {state === "Unknown" && <Button onPress={() => setInspecting((open) => !open)}>Inspect</Button>}
          {!retried && (
            <Button isDisabled={retry.pending} onPress={() => void retry.run()}>
              Retry
            </Button>
          )}
          <Button isDisabled={dismiss.pending} onPress={() => void dismiss.run()}>
            Dismiss
          </Button>
        </div>
      )}
    </div>
  );
}
