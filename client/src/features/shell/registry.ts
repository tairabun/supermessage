import { useSyncExternalStore } from "react";

export type CommandId = `${string}.${string}`;
export type Scope = "global" | "palette" | "timeline" | "composer";
export interface Command {
  id: CommandId;
  title: string;
  scope: Scope;
  defaultShortcut?: string;
  enabled?: () => boolean;
  /** Runs once a key press, not again while the key is held. */
  once?: boolean;
  run: () => void;
}

/** The registered commands and the `keyboard_overrides` setting; replaced on every change. */
export interface Registry {
  commands: ReadonlyMap<CommandId, Command>;
  overrides: Readonly<Record<string, string>>;
}

// The shortcut grammar of app-shell's Rust `domain`: modifiers at most once, in this order, then one key.
const MODIFIERS = ["mod", "shift", "alt", "ctrl"];
const KEY = /^(?:[a-z0-9,/[\]]|enter|escape|up|down|left|right|space|tab)$/;
const KEY_NAMES: Record<string, string> = { " ": "space", arrowup: "up", arrowdown: "down", arrowleft: "left", arrowright: "right" };
const CODE_KEYS: Record<string, string> = { Comma: ",", BracketLeft: "[", BracketRight: "]", Slash: "/" };
const SYMBOLS: Record<string, string> = { mod: "⌘", shift: "⇧", alt: "⌥", ctrl: "⌃", enter: "↩", escape: "⎋", up: "↑", down: "↓", left: "←", right: "→", space: "Space", tab: "⇥" };

let registry: Registry = { commands: new Map(), overrides: {} };
const listeners = new Set<() => void>();

function update(next: Partial<Registry>): void {
  registry = { ...registry, ...next };
  listeners.forEach((listener) => listener());
}

export function isShortcut(shortcut: string): boolean {
  const modifiers = shortcut.split("+");
  const key = modifiers.pop() ?? "";
  let next = 0;
  return KEY.test(key) && modifiers.every((modifier) => (next = MODIFIERS.indexOf(modifier, next) + 1) > 0);
}

/** `mod+shift+k` → `⇧⌘K`, modifiers in macOS menu order. */
export function formatShortcut(shortcut: string): string {
  const parts = shortcut.split("+");
  const key = parts.pop() ?? "";
  const modifiers = ["ctrl", "alt", "shift", "mod"].filter((modifier) => parts.includes(modifier));
  return [...modifiers, key].map((part) => SYMBOLS[part] ?? part.toUpperCase()).join("");
}

/** The shortcut a key press spells, in grammar order; `undefined` for a key outside the grammar. */
export function shortcutOf(event: KeyboardEvent): string | undefined {
  const typed = event.key.toLowerCase();
  const key = [KEY_NAMES[typed] ?? typed, /^(?:Key|Digit)(.)$/.exec(event.code)?.[1]?.toLowerCase(), CODE_KEYS[event.code]].find(
    (candidate) => candidate !== undefined && KEY.test(candidate),
  );
  if (key === undefined) return undefined;
  const pressed = [event.metaKey, event.shiftKey, event.altKey, event.ctrlKey];
  return [...MODIFIERS.filter((_, index) => pressed[index]), key].join("+");
}

export function effectiveShortcut(command: Command, overrides = registry.overrides): string | undefined {
  return overrides[command.id] ?? command.defaultShortcut;
}

/** Other commands with the same effective shortcut in an overlapping scope; `global` overlaps every scope. */
export function conflicts(command: Command, { commands, overrides } = registry): Command[] {
  const shortcut = effectiveShortcut(command, overrides);
  return [...commands.values()].filter(
    (other) =>
      other.id !== command.id &&
      shortcut !== undefined &&
      effectiveShortcut(other, overrides) === shortcut &&
      (other.scope === command.scope || other.scope === "global" || command.scope === "global"),
  );
}

export function registerCommand(command: Command): () => void {
  if (import.meta.env.DEV) {
    if (command.defaultShortcut !== undefined && !isShortcut(command.defaultShortcut)) {
      throw new Error(`${command.id} has an invalid shortcut ${command.defaultShortcut}`);
    }
    const [conflict] = conflicts(command);
    if (conflict) throw new Error(`${command.id} and ${conflict.id} share the shortcut ${effectiveShortcut(command)}`);
  }
  update({ commands: new Map(registry.commands).set(command.id, command) });
  return () => {
    if (registry.commands.get(command.id) !== command) return;
    const commands = new Map(registry.commands);
    commands.delete(command.id);
    update({ commands });
  };
}

export function setKeyboardOverrides(overrides: Record<string, string>): void {
  update({ overrides });
}

const isEnabled = (command: Command): boolean => command.enabled?.() ?? true;

export function runCommand(id: CommandId): void {
  const command = registry.commands.get(id);
  if (command && isEnabled(command)) command.run();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

export function useRegistry(): Registry {
  return useSyncExternalStore(subscribe, () => registry);
}

export function useCommand(id: CommandId): { run: () => void; shortcut?: string } {
  const command = useRegistry().commands.get(id);
  return { run: () => runCommand(id), shortcut: command && effectiveShortcut(command) };
}

function isTextInput(target: EventTarget | null): boolean {
  return target instanceof HTMLElement && (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));
}

/**
 * Runs the command whose effective shortcut the key press spells: a command of the focused region's
 * scope first, then a global one. While a text field has focus, only `mod` and `ctrl` shortcuts
 * dispatch, so typing never triggers a command. A held key runs its command again, unless it is `once`.
 */
export function dispatchKeydown(event: KeyboardEvent): void {
  const shortcut = shortcutOf(event);
  if (!shortcut || (isTextInput(event.target) && !event.metaKey && !event.ctrlKey)) return;
  const region = event.target instanceof Element ? event.target.closest("[data-region]")?.getAttribute("data-region") : null;
  const matching = [...registry.commands.values()].filter((command) => effectiveShortcut(command) === shortcut && isEnabled(command));
  const command = matching.find(({ scope }) => scope === region) ?? matching.find(({ scope }) => scope === "global");
  if (!command) return;
  event.preventDefault();
  if (!(event.repeat && command.once)) command.run();
}
