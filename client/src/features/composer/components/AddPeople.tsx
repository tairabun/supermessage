import { useState } from "react";
import { commands, type ConversationSummary_Serialize as ConversationSummary, type RecipientSuggestion_Serialize as Recipient } from "../../../bindings";
import { Button, Dialog } from "../../../ui";
import { showAddPeople, useSelectedConversation, useSelection } from "../../conversations";
import styles from "./AddPeople.module.css";
import { label, MAX_RECIPIENTS, Recipients } from "./Recipients";

/**
 * Messages' Add sheet for the selected group, over it while the selection's `adding` is set: a To:
 * line for the people to add, each added through Messages, one after another, as its own sheet takes them.
 */
export function AddPeople() {
  const conversation = useSelectedConversation();
  const { adding } = useSelection();
  return (
    <Dialog title="Add People" isOpen={adding && conversation !== undefined} onOpenChange={showAddPeople}>
      {conversation && <People conversation={conversation} />}
    </Dialog>
  );
}

function People({ conversation }: { conversation: ConversationSummary }) {
  const [recipients, setRecipients] = useState<Recipient[]>([]);
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string>();
  const members = conversation.members.map(({ address }) => address);

  /** Adds each person chosen; one who is added leaves the line, so whoever is left on a failure was not. */
  async function add(): Promise<void> {
    if (busy || recipients.length === 0) return;
    setBusy(true);
    setNotice(undefined);
    let who = "";
    try {
      for (const person of recipients) {
        who = label(person);
        await commands.addMember(conversation.key, person.address);
        setRecipients((left) => left.filter((other) => other !== person));
      }
      showAddPeople(false);
    } catch (error) {
      const { code = "unknown" } = error as { code?: string };
      if (code === "sending.accessibility_denied") void commands.requestAccessibility();
      setNotice(
        code === "sending.reply_unconfirmed"
          ? `${who} may have been added. Check Messages before adding them again.`
          : code === "sending.action_unavailable"
            ? `Messages couldn't add ${who}. Only people on iMessage can be added, to an iMessage group.`
            : `Not added (${code})`,
      );
    } finally {
      setBusy(false);
    }
  }

  /** Return, with someone chosen, adds them; Escape is the dialog's. */
  function onKey(key: string): boolean {
    if (key === "Enter" && recipients.length > 0) void add();
    return key === "Enter";
  }

  return (
    <div className={styles.people}>
      <Recipients recipients={recipients} onChange={setRecipients} query={query} onQuery={setQuery} room={MAX_RECIPIENTS - members.length} without={members} isReadOnly={busy} onKey={onKey} />
      {notice && <p role="alert">{notice}</p>}
      <div className={styles.footer}>
        {busy && <span role="status">Adding…</span>}
        <Button variant="secondary" isDisabled={busy} onPress={() => showAddPeople(false)}>Cancel</Button>
        <Button isDisabled={busy || recipients.length === 0} onPress={() => void add()}>Add</Button>
      </div>
    </div>
  );
}
