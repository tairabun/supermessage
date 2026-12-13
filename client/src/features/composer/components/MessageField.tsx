import { type ReactNode, type RefObject, useRef, useState } from "react";
import { Button, TextArea, type TextAreaProps, TextField } from "react-aria-components";
import { EmojiPicker } from "../../conversations";
import styles from "./Composer.module.css";

/**
 * The message field as Messages draws it: one rounded field with the send arrow inside its edge, between
 * two round buttons, attach before it and emoji after it. `above` is rows of its own before it, `over`
 * shows over the field's text, and each of `errors` is a line under it. The arrow is green for a text
 * message (`text`) and hidden while there is nothing to send (`canSend`); with `onStop` it is a square
 * that stops instead. The attach button is off without `onAttach`. An emoji chosen is typed where the
 * caret was, over what was selected, as a key would.
 */
export function MessageField({
  input,
  label = "Message",
  value,
  onChange,
  onBlur,
  area,
  text = false,
  canSend,
  onSend,
  onStop,
  onAttach,
  dropping = false,
  above,
  over,
  errors = [],
}: {
  input: RefObject<HTMLTextAreaElement | null>;
  label?: string;
  value: string;
  onChange: (value: string) => void;
  onBlur?: () => void;
  /** The text area's own: its placeholder, its keys, and what it controls. */
  area?: TextAreaProps;
  text?: boolean;
  canSend: boolean;
  onSend: () => void;
  onStop?: () => void;
  onAttach?: () => void;
  /** Files are being dragged over the window. */
  dropping?: boolean;
  above?: ReactNode;
  over?: ReactNode;
  errors?: (string | false | null | undefined)[];
}) {
  const emoji = useRef<HTMLButtonElement>(null);
  const [picking, setPicking] = useState(false);
  const insert = (chosen: string) => {
    const field = input.current!;
    field.setRangeText(chosen, field.selectionStart, field.selectionEnd, "end");
    field.dispatchEvent(new Event("input", { bubbles: true }));
  };
  return (
    <div className={styles.composer} data-dropping={dropping || undefined}>
      {above}
      <Button aria-label="Attach files" className={styles.bubble} isDisabled={!onAttach} onPress={onAttach}>
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path d="M7.25 3h1.5v4.25H13v1.5H8.75V13h-1.5V8.75H3v-1.5h4.25Z" />
        </svg>
      </Button>
      <TextField aria-label={label} className={styles.field} value={value} onChange={onChange} onBlur={onBlur}>
        {over}
        <TextArea ref={input} className={styles.input} rows={1} {...area} />
      </TextField>
      <Button
        aria-label={onStop ? "Stop" : "Send"}
        className={styles.send}
        data-service={text ? "text" : undefined}
        isDisabled={!onStop && !canSend}
        onPress={onStop ?? onSend}
      >
        <svg viewBox="0 0 12 12" aria-hidden="true">{onStop ? <path d="M4 4h4v4H4Z" fill="#ffffff" /> : <path d="M6 10.5v-9M2.25 5.25 6 1.5l3.75 3.75" />}</svg>
      </Button>
      {/* The field has the focus as the picker opens, so React Aria gives it back as the picker closes. */}
      <Button
        ref={emoji}
        aria-label="Emoji"
        className={styles.bubble}
        onPress={() => {
          input.current?.focus();
          setPicking(true);
        }}
      >
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path
            fillRule="evenodd"
            d="M8 1.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13ZM4.8 9.2h6.4a3.2 3.2 0 0 1-6.4 0ZM5.9 5.2a.9 1.2 0 1 0 0 2.4.9 1.2 0 0 0 0-2.4ZM10.1 5.2a.9 1.2 0 1 0 0 2.4.9 1.2 0 0 0 0-2.4Z"
          />
        </svg>
      </Button>
      <EmojiPicker triggerRef={emoji} placement="top end" isOpen={picking} onOpenChange={setPicking} onChoose={insert} />
      {errors.map((error) => error && <p key={error} role="alert" className={styles.error}>{error}</p>)}
    </div>
  );
}
