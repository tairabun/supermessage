import { useState } from "react";
import { Autocomplete, Input, TextField } from "react-aria-components";
import { Dialog, ListBox, ListBoxItem } from "../../../ui";
import { isEmojiShortcut } from "../../conversations";
import { type Command, type CommandId, effectiveShortcut, formatShortcut, runCommand, useRegistry } from "../registry";
import styles from "./CommandList.module.css";

const STOP_WORDS = new Set(["a", "an", "the", "to", "of", "for", "in", "on", "i", "me", "my", "how", "do", "can", "what", "is", "this"]);
/** Everyday words for what commands call something else, so "find a chat" reaches Search Messages and the conversation commands. */
const SYNONYMS: Record<string, string> = { chat: "conversation", thread: "conversation", find: "search", preferences: "settings" };
const words = (text: string) => text.toLowerCase().split(/[^a-z0-9]+/).filter(Boolean);

/**
 * The commands matching a plain-language query, best first: each command scores one per query word
 * that starts a word of its title or id, ignoring filler words. A query of only filler words lists all.
 */
function matchCommands(commands: Command[], query: string): Command[] {
  const wanted = words(query).filter((word) => !STOP_WORDS.has(word)).map((word) => SYNONYMS[word] ?? word);
  if (wanted.length === 0) return commands;
  const scored = commands.map((command) => {
    const own = words(`${command.title} ${command.id}`);
    return { command, score: wanted.filter((word) => own.some((candidate) => candidate.startsWith(word))).length };
  });
  return scored.filter(({ score }) => score > 0).sort((a, b) => b.score - a.score).map(({ command }) => command);
}

/**
 * Every registered command with its shortcut, searchable in plain language; choosing one closes the list
 * and runs it. Emoji shortcuts are left out: they act on the focus, which the list holds as it runs one.
 */
export function CommandList({ isOpen, onOpenChange }: { isOpen: boolean; onOpenChange: (isOpen: boolean) => void }) {
  const { commands } = useRegistry();
  const [query, setQuery] = useState("");
  const close = () => {
    setQuery("");
    onOpenChange(false);
  };
  return (
    <Dialog title="Commands" isOpen={isOpen} onOpenChange={(open) => open || close()} className={styles.dialog} modalClassName={styles.modal} hideTitle>
      <Autocomplete inputValue={query} onInputChange={setQuery}>
        <TextField aria-label="Search commands" className={styles.field} autoFocus>
          <svg className={styles.glass} viewBox="0 0 16 16" aria-hidden="true"><circle cx="7" cy="7" r="4.5" /><path d="m10.5 10.5 3.5 3.5" /></svg>
          <Input className={styles.input} placeholder="Type a command or what you want to do" />
          <kbd className={styles.shortcut} aria-hidden="true">esc</kbd>
        </TextField>
        <div className={styles.section}>{query.trim() ? "Matching commands" : "Commands"}</div>
        <ListBox
          aria-label="Commands"
          items={matchCommands([...commands.values()].filter(({ id }) => !isEmojiShortcut(id)), query)}
          renderEmptyState={() => <p className={styles.empty}>No matching commands</p>}
          onAction={(id) => {
            close();
            runCommand(id as CommandId);
          }}
        >
          {(command) => {
            const shortcut = effectiveShortcut(command);
            return (
              <ListBoxItem id={command.id} textValue={command.title}>
                <span className={styles.row}>
                  {command.title}
                  {shortcut && <kbd className={styles.shortcut}>{formatShortcut(shortcut)}</kbd>}
                </span>
              </ListBoxItem>
            );
          }}
        </ListBox>
      </Autocomplete>
      <footer className={styles.footer} aria-hidden="true"><span><kbd>↑↓</kbd> navigate</span><span><kbd>↩</kbd> run</span><span><kbd>esc</kbd> close</span></footer>
    </Dialog>
  );
}
