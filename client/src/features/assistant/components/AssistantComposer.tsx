import { useInfiniteQuery, useMutation, useQuery } from "@tanstack/react-query";
import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { commands } from "../../../bindings";
import { MessageField, registerComposerCommands, type ComposerActions } from "../../composer";
import { focusComposer, focusSelectedConversation, scrollTimeline, selectLatestMessage, useSelection } from "../../conversations";
import { settingsQuery, useCommand } from "../../shell";
import { chatQuery } from "../queries";

/** What was typed and not sent, kept while another conversation is shown, as a conversation's draft is. */
let draft = "";

/**
 * The Assistant's message field, in a conversation's composer's place: the same field, answering the
 * same keys and commands. Return sends, following `send_shortcut`; while a run is in progress the send
 * arrow is Stop, and Escape stops too; otherwise Escape, like ← at the start, goes to the conversation
 * list; ↑ selects the newest message and ↓ scrolls, unless the draft has more than one line. The
 * Assistant reads text only, so the attach button is off.
 */
export function AssistantComposer() {
  const newest = useInfiniteQuery(chatQuery).data?.pages[0];
  const { data: settings } = useQuery(settingsQuery);
  const { shortcut } = useCommand("composer.send");
  const { compose } = useSelection();
  const [text, setText] = useState(draft);
  const type = (value: string) => setText((draft = value));
  const ask = useMutation({ mutationFn: (question: string) => commands.askAssistant(question), onError: (_, question) => type(question) });
  const running = newest?.state === "Running";

  const canSend = () => text.trim() !== "" && !running && !ask.isPending && newest !== undefined;
  const send = () => {
    if (!canSend()) return;
    ask.mutate(text.trim());
    type("");
  };
  const stop = () => void commands.stopAssistant();
  const field = useRef<HTMLTextAreaElement>(null);
  const actions = useRef<ComposerActions>(null!);
  actions.current = {
    focus: () => field.current?.focus(),
    canSend,
    send,
    canRetry: () => typeof newest?.state === "object",
    retryLast: () => void commands.retryAssistant().catch(() => {}),
  };
  useEffect(() => registerComposerCommands(actions, settings?.send_shortcut), [settings?.send_shortcut]);
  // A chat clicked, or opened by its command, is typed into at once, from here on or once this shows.
  useEffect(() => {
    if (!compose) return;
    actions.current.focus();
    focusComposer(false);
  }, [compose]);

  // Plain keys only, and never one an input method takes, as in a conversation's composer. A held key
  // never sends or leaves the field.
  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    const { key, currentTarget, nativeEvent } = event;
    if (event.shiftKey || event.altKey || event.metaKey || event.ctrlKey || nativeEvent.isComposing || nativeEvent.keyCode === 229) return;
    if (key === "Enter" && shortcut === "enter") {
      if (!event.repeat) send();
    } else if (!event.repeat && key === "Escape" && running) stop();
    else if (!event.repeat && (key === "Escape" || (key === "ArrowLeft" && currentTarget.selectionEnd === 0))) focusSelectedConversation();
    else if ((key === "ArrowUp" || key === "ArrowDown") && !text.includes("\n")) {
      if (key === "ArrowDown") scrollTimeline(1);
      else if (!event.repeat) selectLatestMessage();
    } else return;
    event.preventDefault();
  };

  return (
    <MessageField
      input={field}
      label="Message the Assistant"
      value={text}
      onChange={type}
      area={{ placeholder: "Ask about your messages", onKeyDown }}
      canSend={canSend()}
      onSend={send}
      onStop={running ? stop : undefined}
      errors={[ask.isError && "Your message was not sent. Please try again."]}
    />
  );
}
