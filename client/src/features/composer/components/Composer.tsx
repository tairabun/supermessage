import { useQuery, useQueryClient } from "@tanstack/react-query";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { type KeyboardEvent, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { Button } from "react-aria-components";
import { commands, type ConversationKey, type Draft, type Person_Serialize as Person, type Service } from "../../../bindings";
import { marked } from "../../../ui";
import { closeThread, focusComposer, focusSelectedConversation, formatAddresses, openThread, scrollTimeline, selectLatestMessage, useReply, useSelection } from "../../conversations";
import { settingsQuery, useCommand } from "../../shell";
import { mentionable, mentionsIn, mentionTyped } from "../mentions";
import { type Attachment, attachmentsQuery, attachPasted, automationStatusQuery, draftQuery, operationsQuery, replyQuery, requestAutomation, sendThrough, showSend } from "../queries";
import { type ComposerActions, registerComposerCommands } from "./commands";
import styles from "./Composer.module.css";
import { MessageField } from "./MessageField";
import { fileName, StagedFile } from "./StagedFile";
import { useAction } from "./useAction";

const SAVE_AFTER_MS = 300;
/** The field's placeholder for each service, as Messages words it. */
const SERVICE_NAMES: Record<string, string> = { IMessage: "iMessage", Sms: "Text Message", Rcs: "Text Message · RCS", Satellite: "Satellite" };
/** Each conversation's caret in its field (where the selection starts and ends), kept while another conversation is shown. */
const carets = new Map<ConversationKey, [number, number]>();

/** The service sending uses: the conversation's iMessage chat, else its newest chat (`services` is newest first). */
export function targetService(services: Service[]): string | undefined {
  const service = services.includes("IMessage") ? "IMessage" : services[0];
  return typeof service === "object" ? service.Other : service && SERVICE_NAMES[service];
}

/** The text field for one conversation; `services` are its chats', newest first, and `members` the people an `@` mentions. */
export function Composer({ conversation, services, members }: { conversation: ConversationKey; services: Service[]; members: Person[] }) {
  const { data: draft, isSuccess } = useQuery(draftQuery(conversation));
  return isSuccess ? <Field key={conversation} conversation={conversation} services={services} members={members} draft={draft} /> : null;
}

function Field({ conversation, services, members, draft }: { conversation: ConversationKey; services: Service[]; members: Person[]; draft: Draft | null }) {
  const client = useQueryClient();
  const { data: settings } = useQuery(settingsQuery);
  const { data: automation } = useQuery(automationStatusQuery);
  const { data: operations } = useQuery(operationsQuery(conversation));
  const { shortcut } = useCommand("composer.send");
  const { data: outgoing } = useQuery(replyQuery(conversation));
  const { data: attachments = [] } = useQuery(attachmentsQuery(conversation));
  /** Files are being dragged over the window. */
  const [dropping, setDropping] = useState(false);
  /** How many of the files last dropped, chosen, or pasted could not be staged. */
  const [unattached, setUnattached] = useState(0);
  /** The `@name` being typed at the caret, which of the people it lists is chosen next, and whether Escape closed its list. */
  const [typed, setTyped] = useState<{ at: number; name: string; chosen: number; closed?: boolean }>();
  const { compose, thread } = useSelection();
  /** The message answered: the thread shown says which, as in Messages, and nothing here repeats it. */
  const target = useReply();
  const [text, setText] = useState(draft?.body ?? "");
  const input = useRef<HTMLTextAreaElement>(null);
  const marks = useRef<HTMLDivElement>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  /** Typed text no save has been asked for yet. */
  const unsaved = useRef<string>(undefined);
  /** Draft saves and sends run one after another, in the order they were asked for. */
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const draftKey = draftQuery(conversation).queryKey;
  const replyKey = replyQuery(conversation).queryKey;
  const attachmentsKey = attachmentsQuery(conversation).queryKey;
  const setAttachments = (change: (held: Attachment[]) => Attachment[]) => client.setQueryData(attachmentsKey, (held = []) => change(held));

  function enqueue<T>(task: () => Promise<T>): Promise<T> {
    const result = queue.current.then(task);
    queue.current = result.catch(() => {});
    return result;
  }

  function save(): void {
    clearTimeout(timer.current);
    timer.current = undefined;
    const body = unsaved.current;
    if (body === undefined) return;
    unsaved.current = undefined;
    enqueue(() => commands.saveDraft(conversation, body))
      .then(() => client.setQueryData(draftKey, body ? { conversation, body, updated_at: Date.now() } : null))
      .catch(() => (unsaved.current ??= body));
  }

  /** Stages each dropped, chosen, or pasted file under an id of its own and shows it above the field. */
  async function attach(files: ((id: string) => Promise<string>)[]): Promise<void> {
    setUnattached(0);
    for (const stage of files) {
      const id = crypto.randomUUID();
      try {
        const path = await stage(id);
        setAttachments((held) => [...held, { id, path }]);
      } catch {
        void commands.discardAttachment(id).catch(() => null);
        setUnattached((count) => count + 1);
      }
    }
  }

  /** Attaches the files at `paths`, which were dropped on the window or chosen in its open panel. */
  function attachFiles(paths: string[]): void {
    input.current?.focus();
    void attach(paths.map((path) => (id) => commands.attachFile(id, path)));
  }

  /**
   * Lists the people to mention while the caret ends an `@name`, unless that is already a member's
   * name in full: Return then sends it, as in Messages.
   */
  function track(): void {
    const { value, selectionStart, selectionEnd } = input.current!;
    const before = selectionStart === selectionEnd ? value.slice(0, selectionStart) : "";
    const now = mentionsIn(before, members).at(-1)?.[1] === before.length ? undefined : mentionTyped(before);
    setTyped((was) => now && { ...now, chosen: was?.at === now.at && was.name === now.name ? was.chosen : 0, closed: was?.at === now.at && was.closed });
  }

  /** Types `mention`, an `@name`, over the one being typed, with the space that ends it. */
  function choose(mention: string): void {
    const field = input.current!;
    field.setRangeText(`${mention} `, typed!.at, field.selectionStart, "end");
    field.dispatchEvent(new Event("input", { bubbles: true }));
  }

  function detach(id: string): void {
    setAttachments((held) => held.filter((file) => file.id !== id));
    void commands.discardAttachment(id).catch(() => null);
  }

  /** Ends the reply, not sent or not yet written, and closes the thread it answers in; its text stays a draft. */
  function endReply(): void {
    client.setQueryData(replyKey, (held) => held && { sending: held.sending });
    closeThread();
  }

  const send = useAction(async (id) => {
    const body = text;
    // The `@name`s Messages is to make mentions of, which only its own field does: a message with
    // any goes through it, as a reply does.
    const mentions = mentionsIn(body, members).map(([start, end]) => body.slice(start, end));
    const direct = !!target || mentions.length > 0;
    // As held now, whatever this render saw: a file staged a moment ago is sent too.
    const files = client.getQueryData(attachmentsKey) ?? [];
    // What goes ahead of the text: the Automation prompt before the first send Messages' scripting
    // carries, then each file as a message of its own, which leaves the field once it is queued.
    const sendFiles = async (scripted: boolean) => {
      if (scripted && automation === "NotAsked") await requestAutomation();
      for (const file of files) {
        await commands.sendAttachment(file.id, conversation);
        setAttachments((held) => held.filter(({ id }) => id !== file.id));
      }
    };
    // Files alone: blank text, and a message chosen to answer, stay as they are.
    if (!body.trim()) return enqueue(() => sendFiles(true));
    // A thread shown names no message until it is read: nothing goes unthreaded meanwhile.
    if (thread !== null && !target) return;
    // No late save may restore sent text: the pending one is dropped, and saves asked for from now on
    // run after the send. Unsaved text is stored first, because the send deletes the stored draft only
    // while it holds exactly this body (a newer draft typed meanwhile survives).
    clearTimeout(timer.current);
    timer.current = undefined;
    const dirty = unsaved.current !== undefined;
    unsaved.current = undefined;
    // A send of text ends what an earlier one left not sent.
    client.setQueryData(replyKey, (held) => held && { sending: held.sending });
    try {
      await enqueue(async () => {
        await sendFiles(files.length > 0 || !direct);
        // The message shows as sent at once, after the files that go ahead of it: its bubble joins
        // the timeline and its text leaves the field, there and then, before a command answers.
        const shown = () => flushSync(() => setText((current) => (current === body ? "" : current)));
        // A reply goes through Messages' own reply thread, and any other message that mentions people
        // through the field under its transcript, which take seconds and queue nothing: Messages is
        // left to it (`sendThrough`), and the stored draft, which no send deletes then, goes now.
        // Messages opens a thread from the message that began it and answers any of its messages in
        // it, so that one is answered while the library has it.
        if (direct) {
          const answered = target && (target.reply_to?.message != null ? target.reply_to.guid : target.guid);
          sendThrough(conversation, { id, body, message: target ?? undefined, mentions: mentions.length > 0, created_at: Date.now() }, () =>
            answered ? commands.replyToMessage(answered, body, mentions) : commands.sendMention(conversation, body, mentions),
          );
          shown();
          return commands.discardDraft(conversation).catch(() => null);
        }
        const answered = showSend(id, conversation, body);
        shown();
        try {
          if (dirty) await commands.saveDraft(conversation, body);
          await commands.sendMessage(id, conversation, body);
        } catch (error) {
          // Back in the field, ahead of anything typed since, where the failure keeps it a draft.
          setText((unsaved.current = body + (input.current?.value ?? "")));
          throw error;
        } finally {
          answered();
        }
      });
    } catch (error) {
      // The text stays in the field, so it stays a draft.
      unsaved.current ??= body;
      save();
      throw error;
    }
    client.setQueryData(draftKey, null);
  });
  const people = typed && !typed.closed ? mentionable(typed.name, members) : [];
  const chosen = typed?.chosen ?? 0;
  const listId = useId();
  const retryable = (operations ?? []).filter(({ state }) => state === "Failed" || state === "Unknown");
  const retried = new Set((operations ?? []).map(({ retry_of }) => retry_of));
  const last = retryable.filter(({ id }) => !retried.has(id)).at(-1);
  const retry = useAction((id) => commands.retrySend(id, last!.id));

  const canSend = () => !send.isRunning() && (text.trim() !== "" || attachments.length > 0);
  const actions = useRef<ComposerActions>(null!);
  actions.current = {
    focus: () => input.current?.focus(),
    canSend,
    send: () => void send.run(),
    canRetry: () => last !== undefined && !retry.isRunning(),
    retryLast: () => void retry.run(),
  };
  useEffect(() => registerComposerCommands(actions, settings?.send_shortcut), [settings?.send_shortcut]);
  // Leaving the conversation saves what was typed; `save` reads only refs and this conversation.
  useEffect(() => save, []);
  // The caret is where the reader left it in this conversation, or after a draft not yet returned to:
  // never before it, where WebKit starts a new field's.
  useLayoutEffect(() => {
    const field = input.current!;
    field.setSelectionRange(...(carets.get(conversation) ?? [text.length, text.length]));
    return () => void carets.set(conversation, [field.selectionStart, field.selectionEnd]);
  }, []);
  // A conversation clicked or opened from search is typed into at once, from here on or once this field shows.
  useEffect(() => {
    if (!compose) return;
    input.current?.focus();
    focusComposer(false);
  }, [compose]);
  // Files dropped on the window, or pasted anywhere but into another text field, are attached here;
  // any other paste is left to its field. Text someone copied stays text though it carries a picture
  // of itself, as from Word; a copied picture carries at most its address. `attach` and `attachFiles`
  // read only this conversation.
  useEffect(() => {
    const paste = (event: ClipboardEvent) => {
      const files = [...(event.clipboardData?.files ?? [])];
      const text = event.clipboardData?.getData("text/plain").trim() ?? "";
      const worded = text !== "" && !/^[a-z][\w+.-]*:\S*$/i.test(text);
      const elsewhere = event.target !== input.current && event.target instanceof Element && event.target.closest("input, textarea, [contenteditable]");
      if (!files.length || worded || elsewhere) return;
      event.preventDefault();
      input.current?.focus();
      void attach(files.map((file) => (id) => attachPasted(id, file)));
    };
    document.addEventListener("paste", paste);
    const dropped = getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === "over") return;
      setDropping(payload.type === "enter" && payload.paths.length > 0);
      if (payload.type === "drop") attachFiles(payload.paths);
    });
    return () => {
      document.removeEventListener("paste", paste);
      void dropped.then((stop) => stop());
    };
  }, []);
  // A message Messages did not send comes back to be sent again, to whichever field shows its
  // conversation first, once: its text ahead of anything typed since, a draft again, and the thread it
  // answered in over the timeline, or none when it answered none, so it is sent as it was.
  const failed = outgoing?.failed;
  useEffect(() => {
    const back = client.getQueryData(replyKey)?.failed;
    if (!back?.body) return;
    setText((unsaved.current = back.body + (input.current?.value ?? "")));
    save();
    if (back.message) openThread(back.message);
    else closeThread();
    client.setQueryData(replyKey, (held) => held && { ...held, failed: { ...back, body: "" } });
  }, [failed]);

  // Plain keys only, and never one an input method takes (WebKit reports the Return or Escape that ends
  // a composition as key code 229). While people to mention are listed, ↑ and ↓ move through them,
  // Return or Tab types the chosen one's name, and Escape closes the list for that `@`. Otherwise
  // Return sends (when it is the send shortcut), Escape ends a reply
  // and otherwise, like ← at the start, returns to the sidebar, ↑ selects the
  // newest message and ↓ scrolls the timeline, unless the draft has more than one line. A held key
  // never sends or leaves the field, so holding ← or ↑ stops there and a Return held from the sidebar
  // sends nothing.
  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    const { key, currentTarget, nativeEvent } = event;
    if (event.shiftKey || event.altKey || event.metaKey || event.ctrlKey || nativeEvent.isComposing || nativeEvent.keyCode === 229) return;
    if (people.length > 0 && ["ArrowUp", "ArrowDown", "Enter", "Tab", "Escape"].includes(key)) {
      if (key === "Escape") setTyped({ ...typed!, closed: true });
      else if (key.startsWith("Arrow")) setTyped({ ...typed!, chosen: (chosen + (key === "ArrowDown" ? 1 : people.length - 1)) % people.length });
      else if (!event.repeat) choose(people[chosen]!.mention);
    } else if (key === "Enter" && shortcut === "enter") {
      if (canSend() && !event.repeat) void send.run();
    } else if (!event.repeat && key === "Escape" && target) endReply();
    else if (!event.repeat && (key === "Escape" || (key === "ArrowLeft" && currentTarget.selectionEnd === 0))) focusSelectedConversation();
    else if ((key === "ArrowUp" || key === "ArrowDown") && !text.includes("\n")) {
      if (key === "ArrowDown") scrollTimeline(1);
      else if (!event.repeat) selectLatestMessage();
    } else return;
    event.preventDefault();
  }

  const service = targetService(services);
  const notSent = failed?.error ?? send.error;
  const mentions = mentionsIn(text, members);
  return (
    <MessageField
      input={input}
      value={text}
      onChange={(value) => {
        setText(value);
        track();
        unsaved.current = value;
        clearTimeout(timer.current);
        timer.current = setTimeout(save, SAVE_AFTER_MS);
      }}
      onBlur={() => {
        setTyped(undefined);
        save();
      }}
      area={{
        placeholder: dropping ? "Drop to attach" : target ? "Reply" : service,
        "aria-controls": people.length > 0 ? listId : undefined,
        "aria-activedescendant": people.length > 0 ? `${listId}-${chosen}` : undefined,
        onKeyDown,
        onSelect: track,
        onScroll: (event) => marks.current?.scrollTo(0, event.currentTarget.scrollTop),
      }}
      text={service !== "iMessage"}
      canSend={!(send.pending || (text.trim() === "" && attachments.length === 0))}
      onSend={() => void send.run()}
      onAttach={() => void commands.chooseFiles().then(attachFiles)}
      dropping={dropping}
      above={
        attachments.length > 0 && (
          <ul className={styles.attachments} aria-label="Attachments">
            {attachments.map(({ id, path }) => (
              <li key={id}>
                <StagedFile path={path} />
                <Button aria-label={`Remove ${fileName(path)}`} className={styles.cancel} isDisabled={send.pending} onPress={() => detach(id)}>
                  ✕
                </Button>
              </li>
            ))}
          </ul>
        )
      }
      over={
        <>
          {people.length > 0 && (
            <ul role="listbox" id={listId} aria-label="People to mention" className={styles.people}>
              {people.map(({ person, mention }, index) => (
                // The press keeps the focus in the field, which the name is typed into.
                <li
                  key={person.participant}
                  id={`${listId}-${index}`}
                  role="option"
                  aria-selected={index === chosen}
                  ref={index === chosen ? (row) => row?.scrollIntoView?.({ block: "nearest" }) : undefined}
                  onMouseDown={(event) => {
                    event.preventDefault();
                    choose(mention);
                  }}
                >
                  <strong>{person.name}</strong>
                  <span>{formatAddresses(person.address)}</span>
                </li>
              ))}
            </ul>
          )}
          {/* Each mention tinted, over the field's own text, which no part of can be styled. */}
          {mentions.length > 0 && (
            <div ref={marks} className={styles.marks} aria-hidden="true">
              {marked(text, mentions)}
            </div>
          )}
        </>
      }
      errors={[
        notSent && (notSent === "sending.reply_unconfirmed" ? `This ${failed?.message ? "reply" : "message"} may have been sent. Check Messages before sending it again.` : `Not sent (${notSent})`),
        unattached > 0 && `Couldn't attach ${unattached === 1 ? "1 item" : `${unattached} items`}: only files can be sent`,
        retry.error && `Couldn't retry (${retry.error})`,
      ]}
    />
  );
}
