import { afterEach, expect, it, vi } from "vitest";
import {
  type Command,
  conflicts,
  dispatchKeydown,
  formatShortcut,
  isShortcut,
  registerCommand,
  setKeyboardOverrides,
  shortcutOf,
} from "./registry";

const cleanups: (() => void)[] = [];

function register(command: Partial<Command> & Pick<Command, "id">) {
  const run = vi.fn();
  cleanups.push(registerCommand({ title: command.id, scope: "global", run, ...command }));
  return run;
}

function press(init: KeyboardEventInit, target: Element = document.body) {
  target.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init }));
}

document.addEventListener("keydown", dispatchKeydown);

afterEach(() => {
  cleanups.splice(0).forEach((cleanup) => cleanup());
  setKeyboardOverrides({});
  document.body.innerHTML = "";
});

it("follows the Rust shortcut grammar", () => {
  for (const valid of ["k", ",", "[", "]", "/", "0", "escape", "space", "mod+,", "mod+shift+f", "mod+ctrl+s", "mod+shift+alt+ctrl+enter", "shift+up", "shift+ctrl+tab"]) {
    expect(isShortcut(valid), valid).toBe(true);
  }
  for (const invalid of ["", "+", "mod", "mod+", "+k", "mod++", "K", "mod+delete", "f1", "cmd+k", "ctrl+mod+s", "shift+shift+k", "mod +k", "mod+k+shift"]) {
    expect(isShortcut(invalid), invalid).toBe(false);
  }
});

it("spells key presses in grammar order and formats them in menu order", () => {
  const event = (init: KeyboardEventInit) => new KeyboardEvent("keydown", init);
  expect(shortcutOf(event({ key: "K", code: "KeyK", metaKey: true, shiftKey: true }))).toBe("mod+shift+k");
  expect(shortcutOf(event({ key: "<", code: "Comma", metaKey: true, shiftKey: true }))).toBe("mod+shift+,");
  expect(shortcutOf(event({ key: "˚", code: "KeyK", altKey: true }))).toBe("alt+k");
  expect(shortcutOf(event({ key: "ArrowUp", code: "ArrowUp" }))).toBe("up");
  expect(shortcutOf(event({ key: "?", code: "Slash", shiftKey: true }))).toBe("shift+/");
  expect(shortcutOf(event({ key: "Tab", code: "Tab", shiftKey: true, ctrlKey: true }))).toBe("shift+ctrl+tab");
  expect(shortcutOf(event({ key: "F1", code: "F1" }))).toBeUndefined();
  expect(formatShortcut("mod+ctrl+s")).toBe("⌃⌘S");
  expect(formatShortcut("mod+shift+k")).toBe("⇧⌘K");
  expect(formatShortcut("shift+ctrl+tab")).toBe("⌃⇧⇥");
});

it("runs a command until it unregisters", () => {
  const run = register({ id: "test.open", defaultShortcut: "mod+o" });
  press({ key: "o", code: "KeyO", metaKey: true });
  expect(run).toHaveBeenCalledOnce();
  cleanups.pop()!();
  press({ key: "o", code: "KeyO", metaKey: true });
  expect(run).toHaveBeenCalledOnce();
});

it("prefers the keyboard override to the default shortcut", () => {
  const run = register({ id: "test.open", defaultShortcut: "mod+o" });
  setKeyboardOverrides({ "test.open": "mod+p" });
  press({ key: "o", code: "KeyO", metaKey: true });
  expect(run).not.toHaveBeenCalled();
  press({ key: "p", code: "KeyP", metaKey: true });
  expect(run).toHaveBeenCalledOnce();
});

it("runs a scoped command only while its region has focus, and a global one anywhere", () => {
  document.body.innerHTML = `<section data-region="timeline"><button>message</button></section><section data-region="composer"><button>send</button></section>`;
  const [message, send] = document.querySelectorAll("button");
  const reply = register({ id: "timeline.reply", scope: "timeline", defaultShortcut: "r" });
  const open = register({ id: "test.open", defaultShortcut: "mod+o" });
  press({ key: "r", code: "KeyR" }, send!);
  press({ key: "r", code: "KeyR" });
  expect(reply).not.toHaveBeenCalled();
  press({ key: "r", code: "KeyR" }, message!);
  expect(reply).toHaveBeenCalledOnce();
  press({ key: "o", code: "KeyO", metaKey: true }, send!);
  expect(open).toHaveBeenCalledOnce();
});

it("prefers the focused scope when an override makes a global command share its shortcut", () => {
  document.body.innerHTML = `<section data-region="timeline"><button>message</button></section>`;
  const reply = register({ id: "timeline.reply", scope: "timeline", defaultShortcut: "r" });
  const open = register({ id: "test.open", defaultShortcut: "mod+o" });
  setKeyboardOverrides({ "test.open": "r" });
  press({ key: "r", code: "KeyR" }, document.querySelector("button")!);
  expect([reply.mock.calls.length, open.mock.calls.length]).toEqual([1, 0]);
  press({ key: "r", code: "KeyR" });
  expect(open).toHaveBeenCalledOnce();
});

it("ignores single-key shortcuts while typing but not modified ones", () => {
  document.body.innerHTML = `<section data-region="timeline"><input /></section>`;
  const input = document.querySelector("input")!;
  const single = register({ id: "timeline.reply", scope: "timeline", defaultShortcut: "r" });
  const modified = register({ id: "test.open", defaultShortcut: "mod+o" });
  press({ key: "r", code: "KeyR" }, input);
  press({ key: "R", code: "KeyR", shiftKey: true }, input);
  expect(single).not.toHaveBeenCalled();
  press({ key: "o", code: "KeyO", metaKey: true }, input);
  expect(modified).toHaveBeenCalledOnce();
});

it("skips a disabled command", () => {
  const run = register({ id: "test.open", defaultShortcut: "mod+o", enabled: () => false });
  press({ key: "o", code: "KeyO", metaKey: true });
  expect(run).not.toHaveBeenCalled();
});

it("runs a command again as its key is held, unless it runs once a press", () => {
  const step = register({ id: "test.step", defaultShortcut: "down" });
  const open = register({ id: "test.open", defaultShortcut: "enter", once: true });
  for (const repeat of [false, true, true]) {
    press({ key: "ArrowDown", code: "ArrowDown", repeat });
    press({ key: "Enter", code: "Enter", repeat });
  }
  expect([step.mock.calls.length, open.mock.calls.length]).toEqual([3, 1]);
});

it("throws in development on a shared shortcut in overlapping scopes", () => {
  register({ id: "timeline.reply", scope: "timeline", defaultShortcut: "r" });
  register({ id: "composer.reply", scope: "composer", defaultShortcut: "r" });
  expect(() => register({ id: "test.reply", defaultShortcut: "r" })).toThrow("test.reply and timeline.reply");
  expect(() => register({ id: "timeline.other", scope: "timeline", defaultShortcut: "r" })).toThrow();
  expect(() => register({ id: "test.bad", defaultShortcut: "cmd+k" })).toThrow("invalid shortcut");
});

it("reports conflicts that overrides create", () => {
  const open: Command = { id: "test.open", title: "Open", scope: "global", defaultShortcut: "mod+o", run() {} };
  cleanups.push(registerCommand(open));
  register({ id: "test.print", defaultShortcut: "mod+p" });
  expect(conflicts(open)).toEqual([]);
  setKeyboardOverrides({ "test.print": "mod+o" });
  expect(conflicts(open).map(({ id }) => id)).toEqual(["test.print"]);
});
