import { useQuery } from "@tanstack/react-query";
import { type KeyboardEvent, useRef, useState } from "react";
import { Button, TextArea, TextField } from "react-aria-components";
import { onEvent } from "../../../app/events";
import { queryClient } from "../../../app/providers";
import { commands, events, type ConversationSummary_Serialize as ConversationSummary, type MessageView_Serialize as MessageView } from "../../../bindings";
import { cancelNewMessage, focusComposer, MessageBubble, preload, selectConversation, useSelection } from "../../conversations";
import { automationStatusQuery, draftQuery, operationsQuery, requestAutomation } from "../queries";
import composer from "./Composer.module.css";
import styles from "./NewMessage.module.css";
import { MAX_RECIPIENTS, Recipients, toAddress } from "./Recipients";
import { outgoing } from "./Unsent";

/** How long a conversation just started gets to arrive through the store before the pane stops waiting. */
const ARRIVAL_MS = 60_000;

/** The conversation of exactly `to` once the store holds it: asked for now and after each change the store announces, for `ARRIVAL_MS`. */
function arrival(to: string[]): Promise<ConversationSummary | null> {
  return new Promise((resolve) => {
    const end = (found: ConversationSummary | null) => {
      stop();
      clearTimeout(timer);
      resolve(found);
    };
    const look = () => void commands.findConversation(to).then((found) => found && end(found), () => {});
    const stop = onEvent(events.messageStoreChanged, look);
    const timer = setTimeout(end, ARRIVAL_MS, null);
    look();
  });
}

/**
 * Messages' New Message: a To: line, holding the people the selection's `to` names as it shows, over a
 * field for the first message. Sending shows the message at once, as the bubble it will be. To people
 * who already have a conversation it is sent there, and that is shown; otherwise Messages starts
 * theirs, from the New Message it was shown as the message was written, and it is shown once it arrives.
 */
export function NewMessage() {
  const { to } = useSelection();
  const [recipients, setRecipients] = useState(to);
  const [query, setQuery] = useState("");
  const [text, setText] = useState("");
  const [sent, setSent] = useState<MessageView>();
  const sending = sent !== undefined;
  const [notice, setNotice] = useState<string>();
  const field = useRef<HTMLTextAreaElement>(null);
  const prepared = useRef("");
  const { data: automation } = useQuery(automationStatusQuery);
  const typed = toAddress(query);
  const chosen = new Set(recipients.map(({ address }) => address));

  /** Escape leaves a New Message no one was chosen in; Return, with someone chosen, moves on to the message. */
  function onRecipientKey(key: string): boolean {
    if (key === "Escape" && (recipients.length === 0 || recipients === to)) cancelNewMessage();
    else if (key === "Enter" && recipients.length > 0) field.current?.focus();
    else return false;
    return true;
  }

  /** The people a send goes to: those chosen, and a number or address still being typed. */
  const addresses = () => [...chosen, ...(typed && chosen.size < MAX_RECIPIENTS && !chosen.has(typed) ? [typed] : [])];

  /**
   * Has Messages show its New Message to the people chosen, who have no conversation yet, while their
   * message is written, once for each choice of people: Messages takes seconds over it, and a send
   * then finds it waiting. One that fails is left to the send to report.
   */
  function prepare(): void {
    const to = addresses();
    if (to.length === 0 || to.join() === prepared.current) return;
    prepared.current = to.join();
    void commands
      .findConversation(to)
      .then((existing) => existing ?? commands.prepareConversation(to))
      .catch(() => {});
  }

  async function send(): Promise<void> {
    const to = addresses();
    if (sending || to.length === 0 || !text.trim()) return;
    // Shown as sent at once, before any command answers: its bubble where the timeline will hold it, out of the field.
    setSent(outgoing("", text, "IMessage", Date.now()));
    setText("");
    setNotice(undefined);
    try {
      const existing = await commands.findConversation(to);
      if (existing) {
        if (automation === "NotAsked") await requestAutomation();
        await commands.sendMessage(crypto.randomUUID(), existing.key, text);
        return await show(existing);
      }
      await commands.startConversation(to, text);
      const arrived = await arrival(to);
      if (arrived) return await show(arrived);
      setNotice("Sent. The conversation shows in the list once Messages has saved it.");
    } catch (error) {
      setText(text);
      const { code = "unknown" } = error as { code?: string };
      if (code === "sending.accessibility_denied") void commands.requestAccessibility();
      setNotice(
        code === "sending.reply_unconfirmed"
          ? "This message may have been sent. Check Messages before sending it again."
          : code === "sending.action_unavailable"
            ? "Messages couldn't start this conversation. Nothing was sent."
            : `Not sent (${code})`,
      );
    } finally {
      setSent(undefined);
    }
  }

  /** Shows the conversation with its messages, its sends, and its draft already read, so the message and the field stay on screen on the way. */
  async function show(conversation: ConversationSummary): Promise<void> {
    await Promise.all([preload(conversation), queryClient.prefetchQuery(operationsQuery(conversation.key)), queryClient.prefetchQuery(draftQuery(conversation.key))]);
    selectConversation(conversation.id);
    focusComposer(true);
  }

  function onMessageKey(event: KeyboardEvent<HTMLTextAreaElement>): void {
    const { nativeEvent } = event;
    if (event.key !== "Enter" || event.shiftKey || event.altKey || event.metaKey || event.ctrlKey || nativeEvent.isComposing || nativeEvent.keyCode === 229) return;
    event.preventDefault();
    if (!event.repeat) void send();
  }

  return (
    <div className={styles.draft}>
      {/* Out of sight while the message is on its way, so its bubble is where the timeline will hold it. */}
      <div hidden={sending}>
        <Recipients recipients={recipients} onChange={setRecipients} query={query} onQuery={setQuery} isReadOnly={sending} onKey={onRecipientKey} />
      </div>
      <div className={styles.space}>{sent && <MessageBubble message={sent} group={false} oldest />}</div>
      {notice && (
        <p role="alert" className={styles.note}>
          {notice}
        </p>
      )}
      <div className={composer.composer}>
        <TextField aria-label="Message" className={composer.field} value={text} onChange={setText} isReadOnly={sending}>
          <TextArea ref={field} className={composer.input} rows={1} placeholder={sending ? "Sending…" : "Message"} onKeyDown={onMessageKey} onFocus={prepare} />
        </TextField>
        <Button aria-label="Send" className={composer.send} isDisabled={sending || !text.trim() || addresses().length === 0} onPress={() => void send()}>
          <svg viewBox="0 0 12 12" aria-hidden="true">
            <path d="M6 10.5v-9M2.25 5.25 6 1.5l3.75 3.75" />
          </svg>
        </Button>
      </div>
    </div>
  );
}
