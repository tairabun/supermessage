import { keepPreviousData, useQuery } from "@tanstack/react-query";
import type { KeyboardEvent } from "react";
import { Autocomplete, Button, Input, ListBox, ListBoxItem, TextField } from "react-aria-components";
import { commands, type RecipientSuggestion_Serialize as Recipient } from "../../../bindings";
import { formatAddresses } from "../../conversations";
import styles from "./NewMessage.module.css";

/** The most people a conversation can have besides the reader, as in Messages (32 with them). */
export const MAX_RECIPIENTS = 31;

/** A phone number (an optional `+` and 3 to 15 digits, formatting aside) or an email address, normalized as sending takes it. */
export function toAddress(text: string): string | null {
  const typed = text.trim();
  if (/^[\w.+-]+@[a-z\d.-]+$/i.test(typed)) return typed.toLowerCase();
  const number = typed.replace(/[\s().-]/g, "");
  return /^\+?\d{3,15}$/.test(number) ? number : null;
}

export const label = (recipient: Recipient) => recipient.name ?? formatAddresses(recipient.address);

/**
 * Messages' To: line: a field, focused as it shows, taking contacts by name, numbers, and email
 * addresses, each a capsule a press removes, until `room` are chosen. The addresses in `without` are
 * never suggested. `onKey` is handed a key pressed with nothing typed, and answers whether it took it.
 */
export function Recipients({
  recipients,
  onChange,
  query,
  onQuery,
  room = MAX_RECIPIENTS,
  without = [],
  isReadOnly,
  onKey,
}: {
  recipients: Recipient[];
  onChange: (recipients: Recipient[]) => void;
  query: string;
  onQuery: (query: string) => void;
  room?: number;
  without?: string[];
  isReadOnly: boolean;
  onKey: (key: string) => boolean;
}) {
  const full = recipients.length >= room;
  const { data: suggestions = [] } = useQuery({
    queryKey: ["message_store", "suggest_recipients", query.trim()],
    queryFn: () => commands.suggestRecipients(query.trim(), 8),
    enabled: query.trim() !== "" && !full,
    placeholderData: keepPreviousData,
  });
  const typed = toAddress(query);
  const taken = new Set([...without, ...recipients.map(({ address }) => address)]);
  const options = [...(typed && !suggestions.some(({ address }) => address === typed) ? [{ address: typed, name: null }] : []), ...suggestions].filter(
    ({ address }) => !taken.has(address),
  );

  function add(recipient: Recipient): void {
    onQuery("");
    if (!full && !taken.has(recipient.address)) onChange([...recipients, recipient]);
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>): void {
    if (event.key === "Backspace" && query === "" && recipients.length > 0) onChange(recipients.slice(0, -1));
    else if (event.key === "," && typed) add({ address: typed, name: null });
    else if (query.trim() !== "" || !onKey(event.key)) return;
    event.preventDefault();
  }

  return (
    <Autocomplete inputValue={query} onInputChange={onQuery}>
      <div className={styles.to}>
        <span className={styles.label} aria-hidden="true">To:</span>
        <ul className={styles.recipients} aria-label="Recipients">
          {recipients.map((recipient) => (
            <li key={recipient.address}>
              <Button className={styles.recipient} aria-label={`Remove ${label(recipient)}`} isDisabled={isReadOnly} onPress={() => onChange(recipients.filter((r) => r !== recipient))}>
                {label(recipient)}
              </Button>
            </li>
          ))}
        </ul>
        <TextField aria-label="To" className={styles.query} isReadOnly={isReadOnly} autoFocus>
          <Input className={styles.input} placeholder={recipients.length ? "" : "Name, phone number, or email"} onKeyDown={onKeyDown} />
        </TextField>
      </div>
      {full && (
        <p role="status" className={styles.note}>
          A conversation can have up to {MAX_RECIPIENTS + 1} people, including you.
        </p>
      )}
      {query.trim() !== "" && !full && options.length > 0 && (
        <ListBox aria-label="Suggestions" className={styles.suggestions} items={options} onAction={(key) => add(options.find(({ address }) => address === key)!)}>
          {(option) => (
            <ListBoxItem id={option.address} textValue={label(option)} className={styles.suggestion}>
              <span className={styles.name}>{label(option)}</span>
              {option.name && <span className={styles.address}>{formatAddresses(option.address)}</span>}
            </ListBoxItem>
          )}
        </ListBox>
      )}
    </Autocomplete>
  );
}
