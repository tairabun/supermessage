import { useQuery } from "@tanstack/react-query";
import { useRef, useState, type KeyboardEvent } from "react";
import type { PressEvent } from "react-aria-components";
import type { Settings } from "../../../bindings";
import { Button, Dialog } from "../../../ui";
import { EmojiPicker, emojiShortcut, isEmojiShortcut } from "../../conversations";
import { settingsQuery, useSetSetting } from "../queries";
import { type Command, type CommandId, conflicts, effectiveShortcut, formatShortcut, shortcutOf, useRegistry } from "../registry";
import styles from "./KeyboardShortcuts.module.css";

const titles = (commands: Command[]): string => commands.map(({ title }) => title).join(", ");
/** The room the emoji picker takes beside its button: its height, and React Aria's margin from the window's edge. */
const PICKER_ROOM = 360 + 12;
/** Keeps focus in the row of a button that removes itself, on its first button, so Escape still closes the dialog. */
const keepFocus = (event: PressEvent) => (event.target as HTMLElement).closest("tr")?.querySelector("button")?.focus();

/**
 * The emoji shortcuts, each with its emoji, then every other command, each with its effective shortcut.
 * Choosing a shortcut records the next key press as its override (Escape cancels): a shortcut already
 * used in an overlapping scope is refused and named, and the default shortcut removes the override.
 * Choosing an emoji opens the emoji picker beside it; `emoji` opens with focus on the first one.
 */
export function KeyboardShortcuts({ isOpen, emoji = false, onOpenChange }: { isOpen: boolean; emoji?: boolean; onOpenChange: (isOpen: boolean) => void }) {
  const settings = useQuery(settingsQuery).data;
  const overrides = settings?.keyboard_overrides ?? {};
  const { mutate } = useSetSetting();
  const registry = useRegistry();
  // The command being recorded, and the one whose shortcut button takes focus back afterwards.
  const [recording, setRecording] = useState<CommandId>();
  const [recorded, setRecorded] = useState<CommandId>();
  const [refused, setRefused] = useState<string>();
  // The emoji shortcut whose emoji is being chosen, and its button, which the picker opens under, or above where it does not fit.
  const [choosing, setChoosing] = useState<number>();
  const [above, setAbove] = useState(false);
  const trigger = useRef<HTMLElement>(null);
  // Read here, not at module load: conversations and the shell import each other.
  const emojiShortcuts = Array.from({ length: 10 }, (_, slot) => emojiShortcut(slot));
  const commands = [...registry.commands.values()].filter(({ id }) => !isEmojiShortcut(id)).sort((a, b) => a.title.localeCompare(b.title));

  const save = (command: Command, shortcut?: string) => {
    const { [command.id]: _, ...rest } = overrides;
    mutate({ keyboard_overrides: shortcut === undefined || shortcut === command.defaultShortcut ? rest : { ...rest, [command.id]: shortcut } });
  };
  const setEmoji = (slot: number, chosen: string | null) =>
    settings && mutate({ favorite_emoji: settings.favorite_emoji.with(slot, chosen) as Settings["favorite_emoji"] });
  const stop = () => {
    setRecorded(recording);
    setRecording(undefined);
    setRefused(undefined);
  };
  // The press never reaches the dialog or the shell's dispatch, so it neither closes nor runs anything.
  const record = (command: Command) => (event: KeyboardEvent) => {
    event.preventDefault();
    event.stopPropagation();
    const shortcut = shortcutOf(event.nativeEvent);
    if (shortcut === "escape") return stop();
    if (shortcut === undefined) return;
    // The shell dispatches only ⌘ and ⌃ shortcuts while a text field has focus, where an emoji shortcut types.
    if (isEmojiShortcut(command.id) && !/(^|\+)(mod|ctrl)\+/.test(shortcut)) return setRefused(`${formatShortcut(shortcut)} has no ⌘ or ⌃, so it can't type in a message`);
    const taken = conflicts(command, { ...registry, overrides: { ...overrides, [command.id]: shortcut } });
    if (taken.length > 0) return setRefused(`${formatShortcut(shortcut)} is used by ${titles(taken)}`);
    save(command, shortcut);
    stop();
  };
  // A command's shortcut, its Reset, and its conflict or refusal.
  const shortcutCells = (command: Command) => {
    const shortcut = effectiveShortcut(command, overrides);
    const conflicting = conflicts(command, { ...registry, overrides });
    return (
      <>
        <td>
          {recording === command.id ? (
            <span
              ref={(element) => element?.focus()}
              tabIndex={0}
              role="textbox"
              aria-label={`New shortcut for ${command.title}`}
              className={styles.recording}
              onKeyDown={record(command)}
              onBlur={stop}
            >
              Type shortcut…
            </span>
          ) : (
            <Button variant="secondary" aria-label={`${command.title} shortcut`} autoFocus={recorded === command.id} onPress={() => setRecording(command.id)}>
              {shortcut ? formatShortcut(shortcut) : "None"}
            </Button>
          )}
        </td>
        <td>
          {command.id in overrides && (
            <Button variant="secondary" aria-label={`Reset ${command.title}`}
              onPress={(event) => {
                keepFocus(event);
                save(command);
              }}
            >
              Reset
            </Button>
          )}
        </td>
        <td className={styles.note} role={recording === command.id && refused ? "alert" : undefined}>
          {recording === command.id ? refused : conflicting.length > 0 && `Conflicts with ${titles(conflicting)}`}
        </td>
      </>
    );
  };

  return (
    <Dialog title="Keyboard Shortcuts" isOpen={isOpen} onOpenChange={onOpenChange}>
      <p className={styles.hint}>An emoji shortcut types its emoji in a message, or leaves it as a tapback on the selected message.</p>
      <table className={styles.shortcuts} aria-label="Emoji shortcuts">
        <tbody>
          {emojiShortcuts.map((id, slot) => {
            const command = registry.commands.get(id);
            const chosen = settings?.favorite_emoji[slot] ?? null;
            return (
              command && (
                <tr key={id}>
                  <th scope="row">{command.title}</th>
                  <td className={styles.emoji}>
                    <Button
                      variant="secondary"
                      aria-label={`${command.title} emoji${chosen ? ` ${chosen}` : ""}`}
                      autoFocus={emoji && slot === 0}
                      onPress={(event) => {
                        trigger.current = event.target as HTMLElement;
                        const { top, bottom } = trigger.current.getBoundingClientRect();
                        setAbove(window.innerHeight - bottom < PICKER_ROOM && top > window.innerHeight - bottom);
                        setChoosing(slot);
                      }}
                    >
                      {chosen ?? "Choose…"}
                    </Button>
                    {chosen && (
                      <Button variant="secondary" aria-label={`Remove ${command.title} emoji`}
                        onPress={(event) => {
                          keepFocus(event);
                          setEmoji(slot, null);
                        }}
                      >
                        ✕
                      </Button>
                    )}
                  </td>
                  {shortcutCells(command)}
                </tr>
              )
            );
          })}
        </tbody>
      </table>
      <EmojiPicker
        triggerRef={trigger}
        placement={above ? "top start" : "bottom start"}
        isOpen={choosing !== undefined}
        onOpenChange={(open) => open || setChoosing(undefined)}
        onChoose={(chosen) => setEmoji(choosing!, chosen)}
      />
      <p className={styles.hint}>Click a shortcut, then press the keys you want. Escape cancels.</p>
      <table className={styles.shortcuts} aria-label="Keyboard shortcuts">
        <tbody>
          {commands.map((command) => (
            <tr key={command.id}>
              <th scope="row">{command.title}</th>
              {shortcutCells(command)}
            </tr>
          ))}
        </tbody>
      </table>
      <div className={styles.actions}>
        <Button variant="secondary" onPress={() => mutate({ keyboard_overrides: {} })} isDisabled={Object.keys(overrides).length === 0}>
          Restore Defaults
        </Button>
      </div>
    </Dialog>
  );
}
