import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { effectiveShortcut, settingsQuery, useRegistry } from "../../shell";
import { emojiShortcut } from "../commands";
import styles from "./EmojiShortcutHints.module.css";

/**
 * While ⌃⌘ is held, the emoji shortcuts that would act now (a slot with an emoji, the focus in a text
 * field or on a selected message), each with the key that, with ⌃⌘, uses it.
 */
export function EmojiShortcutHints() {
  const [shown, setShown] = useState(false);
  const { commands } = useRegistry();
  const favorites = useQuery(settingsQuery).data?.favorite_emoji;
  useEffect(() => {
    const hide = () => setShown(false);
    // Shown by the key that completes ⌃⌘, with no wait, so they are there by the time they are looked for.
    const held = (event: KeyboardEvent) => setShown(event.metaKey && event.ctrlKey && !event.shiftKey && !event.altKey);
    document.addEventListener("keydown", held);
    document.addEventListener("keyup", held);
    window.addEventListener("blur", hide);
    return () => {
      document.removeEventListener("keydown", held);
      document.removeEventListener("keyup", held);
      window.removeEventListener("blur", hide);
    };
  }, []);
  const hints = shown
    ? (favorites ?? []).flatMap((emoji, slot) => {
        const command = commands.get(emojiShortcut(slot));
        const key = command && /^mod\+ctrl\+(.)$/.exec(effectiveShortcut(command) ?? "")?.[1];
        return emoji && key && command.enabled?.() ? [{ emoji, key }] : [];
      })
    : [];
  if (hints.length === 0) return null;
  return (
    <div className={styles.hints} role="status" aria-label="Emoji shortcuts">
      <kbd className={styles.modifiers}>⌃⌘</kbd>
      {hints.map(({ emoji, key }) => (
        <span key={key} className={styles.hint} aria-label={`${key} ${emoji}`}>
          <span className={styles.emoji}>{emoji}</span>
          <kbd className={styles.key}>{key}</kbd>
        </span>
      ))}
    </div>
  );
}
