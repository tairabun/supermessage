import type { ErrorEvent } from "@sentry/react";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { beforeSend, setCrashReportsEnabled } from "../../../app/telemetry";
import { Providers, queryClient } from "../../../app/providers";
import type { AutomationStatus, Chat_Serialize as Chat, ContactsAccess, ConversationSummary_Serialize as ConversationSummary, Coverage_Serialize as Coverage, Draft, ModelSettings, Settings, SourceStatus, StartupState, UpdateInfo_Serialize as UpdateInfo } from "../../../bindings";
import { message, summary } from "../../conversations/testing";
import { getSelection, selectConversation } from "../../conversations/selection";
import { Shell } from "./Shell";

const { commands, callbacks, save, closeWindow } = vi.hoisted(() => ({
  commands: {
    getStartupState: vi.fn<() => Promise<StartupState>>(),
    getSettings: vi.fn<() => Promise<Settings>>(),
    getModel: vi.fn<() => Promise<ModelSettings | null>>(),
    setModel: vi.fn(),
    getChat: vi.fn<() => Promise<Chat>>(),
    askAssistant: vi.fn(),
    retryAssistant: vi.fn(),
    stopAssistant: vi.fn(),
    setSetting: vi.fn(),
    restoreRecoveryCopy: vi.fn(),
    listConversations: vi.fn(async () => ({ items: [] as ConversationSummary[], next: null })),
    getConversation: vi.fn(),
    getContactDetails: vi.fn(async () => null),
    listSavedSearches: async () => [],
    loadTimeline: vi.fn(async () => ({ messages: [] as ReturnType<typeof message>[], next: null })),
    loadTimelineNewer: async () => ({ messages: [], next: null }),
    messageContext: vi.fn(),
    parseQuery: async () => ({ chips: [], problems: [] }),
    suggestTerms: async () => [],
    searchConversations: async () => [],
    search: vi.fn(),
    loadShared: vi.fn(),
    openLink: vi.fn(),
    openAttachment: vi.fn(),
    getThumbnail: async () => "Pending",
    getDraft: vi.fn<(key: string) => Promise<Draft | null>>(async () => null),
    saveDraft: vi.fn(async () => null),
    sendMessage: vi.fn(),
    listOperations: async () => [],
    getAutomationStatus: vi.fn<() => Promise<AutomationStatus>>(),
    requestAutomation: vi.fn(),
    getSourceStatus: vi.fn<() => Promise<SourceStatus>>(),
    getCoverage: vi.fn<() => Promise<Coverage>>(),
    getContactsAccess: vi.fn<() => Promise<ContactsAccess>>(),
    requestContactsAccess: vi.fn(),
    getAccessibility: vi.fn<() => Promise<boolean>>(),
    requestAccessibility: vi.fn(),
    openSystemSettings: vi.fn(),
    checkForUpdate: vi.fn<() => Promise<UpdateInfo | null>>(),
    installUpdate: vi.fn(),
    deleteLocalData: vi.fn(),
    previewDiagnostics: vi.fn(),
    saveDiagnostics: vi.fn(),
    setMenu: vi.fn(),
  },
  callbacks: new Map<string, (event: { payload: unknown }) => void>(),
  save: vi.fn<() => Promise<string | null>>(),
  closeWindow: vi.fn(),
}));
vi.mock("../../../bindings", () => {
  const names = [
    "settingsChanged",
    "sendingOperationChanged",
    "sourceStatusChanged",
    "messageStoreCoverageChanged",
    "messageStoreReset",
    "messageStoreChanged",
    "thumbnailReady",
    "updateAvailable",
    "menuCommandSelected",
    "assistantChanged",
    "assistantDelta",
    "assistantModelChanged",
  ];
  const event = (name: string) => ({
    listen: async (callback: (event: { payload: unknown }) => void) => {
      callbacks.set(name, callback);
      return () => {};
    },
  });
  return { commands, events: Object.fromEntries(names.map((name) => [name, event(name)])) };
});
vi.mock("@tauri-apps/plugin-dialog", () => ({ save }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ close: closeWindow }) }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }) }));

function fire(event: string, payload: unknown = null) {
  act(() => callbacks.get(event)!({ payload }));
}

const defaults: Settings = {
  send_shortcut: "return",
  keyboard_overrides: {},
  favorite_emoji: Array(10).fill(null) as Settings["favorite_emoji"],
  open_at_login: false,
  crash_reports: true,
  onboarding_completed: true,
};

const coverage: Coverage = {
  source: "Ready",
  messages: 1200,
  earliest: null,
  latest: null,
  history: { Running: { done_rows: 50, total_rows: 200 } },
  decode_failures: 2,
  attachments_unavailable: 1,
  last_reconciled_at: null,
  contacts: "Authorized",
};

const model: ModelSettings = { base_url: "https://api.openai.com/v1", model: "gpt-4.1-mini", has_key: true };

beforeEach(() => {
  commands.getStartupState.mockResolvedValue("Ready");
  commands.getSettings.mockResolvedValue(defaults);
  commands.getModel.mockResolvedValue(model);
  commands.getChat.mockResolvedValue({ state: "Idle", items: [], older: null });
  commands.getSourceStatus.mockResolvedValue("Ready");
  commands.getCoverage.mockResolvedValue(coverage);
  commands.getContactsAccess.mockResolvedValue("Authorized");
  commands.getAutomationStatus.mockResolvedValue("Granted");
  commands.getAccessibility.mockResolvedValue(true);
  commands.checkForUpdate.mockResolvedValue(null);
  commands.setMenu.mockResolvedValue(null);
});

afterEach(() => {
  cleanup();
  queryClient.clear();
  vi.clearAllMocks();
});

function renderShell(onCrashReportsChange: (enabled: boolean) => void = () => {}) {
  render(
    <Providers>
      <Shell onCrashReportsChange={onCrashReportsChange} />
    </Providers>,
  );
}

async function openSettings() {
  await screen.findByRole("main");
  await waitFor(() => expect(commands.getSettings).toHaveBeenCalled());
  fireEvent.keyDown(document.body, { key: ",", code: "Comma", metaKey: true });
  return screen.findByRole("dialog", { name: "Settings" });
}

it("lays out the window regions and toggles the sidebar", async () => {
  renderShell();
  await screen.findByRole("main");
  const regions = () => [...document.querySelectorAll("[data-region]")].map((node) => node.getAttribute("data-region"));
  expect(regions()).toEqual(["sidebar", "timeline", "composer", "palette"]);
  fireEvent.keyDown(document.body, { key: "s", code: "KeyS", metaKey: true, ctrlKey: true });
  expect(regions()).toEqual(["timeline", "composer", "palette"]);
});

it("shows the composer for the selected conversation", async () => {
  const conversation = summary(1, { title: "Alex Kim", services: ["Sms"] });
  commands.listConversations.mockResolvedValueOnce({ items: [conversation], next: null });
  commands.getConversation.mockResolvedValue(conversation);
  // jsdom lays nothing out; a viewport lets the sidebar render its rows.
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  renderShell();
  const composer = await screen.findByRole("region", { name: "Composer" });
  fireEvent.click(await screen.findByRole("option", { name: /Alex Kim/ }));
  expect(await within(composer).findByRole("textbox", { name: "Message" })).toBeTruthy();
  expect(commands.getConversation).toHaveBeenCalledWith(1);
  vi.restoreAllMocks();
  // The selection outlives this test; without its summary, later tests render no composer.
  commands.getConversation.mockReset();
});

it("opens, switches, and closes tabs, closing the window with the last one", async () => {
  const conversations = [summary(1, { title: "Alex Kim" }), summary(2, { title: "Sam Lee" })];
  commands.listConversations.mockResolvedValueOnce({ items: conversations, next: null });
  commands.getConversation.mockImplementation(async (id: number) => conversations[id - 1]);
  const press = (init: KeyboardEventInit) => fireEvent.keyDown(document.body, init);
  const active = () => within(screen.getByRole("group", { name: "Tabs" })).getByRole("button", { current: true }).textContent;
  renderShell();
  await screen.findByRole("main");
  await waitFor(() => expect(getSelection().conversation).toBe(1));
  expect(screen.queryByRole("group", { name: "Tabs" })).toBeNull();

  press({ key: "t", code: "KeyT", metaKey: true });
  await waitFor(() => expect(active()).toBe("Alex Kim"));
  act(() => selectConversation(2));
  await waitFor(() => expect(active()).toBe("Sam Lee"));
  press({ key: "Tab", code: "Tab", ctrlKey: true });
  await waitFor(() => expect(active()).toBe("Alex Kim"));
  press({ key: "Tab", code: "Tab", ctrlKey: true, shiftKey: true });
  await waitFor(() => expect(active()).toBe("Sam Lee"));

  // A dialog covers the tabs, so tab commands wait until it closes.
  press({ key: "k", code: "KeyK", metaKey: true });
  await screen.findByRole("dialog", { name: "Commands" });
  press({ key: "w", code: "KeyW", metaKey: true });
  press({ key: "t", code: "KeyT", metaKey: true });
  expect(getSelection().tabs).toHaveLength(2);
  fireEvent.keyDown(screen.getByRole("dialog", { name: "Commands" }), { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

  press({ key: "w", code: "KeyW", metaKey: true });
  expect(screen.queryByRole("group", { name: "Tabs" })).toBeNull();
  expect(getSelection().conversation).toBe(1);
  expect(closeWindow).not.toHaveBeenCalled();
  press({ key: "w", code: "KeyW", metaKey: true });
  expect(closeWindow).toHaveBeenCalledOnce();
  commands.getConversation.mockReset();
  fire("messageStoreReset");
});

it("sends each settings change as its typed update", async () => {
  commands.setSetting.mockImplementation(async (update) => ({ ...defaults, ...update }));
  renderShell();
  await openSettings();
  fireEvent.click(screen.getByRole("radio", { name: "⌘Return" }));
  fireEvent.click(screen.getByRole("switch", { name: "Open at login" }));
  await waitFor(() => expect(commands.setSetting).toHaveBeenCalledTimes(2));
  expect(commands.setSetting.mock.calls.map(([update]) => update)).toEqual([{ send_shortcut: "cmd_return" }, { open_at_login: true }]);
  fireEvent.click(screen.getByRole("button", { name: "Keyboard Shortcuts… (⌘/)" }));
  expect(await screen.findByRole("dialog", { name: "Keyboard Shortcuts" })).toBeTruthy();
  expect(screen.queryByRole("dialog", { name: "Settings" })).toBeNull();
});

it("records a new shortcut on ⌘/, refusing one in use, and resets it", async () => {
  let stored = defaults;
  commands.getSettings.mockImplementation(async () => stored);
  commands.setSetting.mockImplementation(async (update) => (stored = { ...stored, ...update }));
  renderShell();
  await screen.findByRole("main");
  fireEvent.keyDown(document.body, { key: "/", code: "Slash", metaKey: true });
  const dialog = await screen.findByRole("dialog", { name: "Keyboard Shortcuts" });
  const button = () => within(dialog).getByRole("button", { name: "Show All Commands shortcut" });
  expect(button().textContent).toBe("⌘K");

  fireEvent.click(button());
  const recorder = within(dialog).getByRole("textbox", { name: "New shortcut for Show All Commands" });
  expect(document.activeElement).toBe(recorder);
  // A shortcut in use is refused and named; Escape cancels without closing the dialog or running anything.
  fireEvent.keyDown(recorder, { key: ",", code: "Comma", metaKey: true });
  expect(within(dialog).getByRole("alert").textContent).toBe("⌘, is used by Settings…");
  fireEvent.keyDown(recorder, { key: "Escape", code: "Escape" });
  expect(screen.getByRole("dialog", { name: "Keyboard Shortcuts" })).toBeTruthy();
  expect(commands.setSetting).not.toHaveBeenCalled();

  fireEvent.click(button());
  fireEvent.keyDown(within(dialog).getByRole("textbox"), { key: "y", code: "KeyY", metaKey: true, shiftKey: true });
  await waitFor(() => expect(commands.setSetting).toHaveBeenCalledWith({ keyboard_overrides: { "shell.commands": "mod+shift+y" } }));
  await waitFor(() => expect(button().textContent).toBe("⇧⌘Y"));
  expect(document.activeElement).toBe(button());
  await waitFor(() => expect(commands.setMenu.mock.lastCall![0]).toContainEqual({ id: "shell.commands", title: "Show All Commands (⇧⌘Y)" }));

  fireEvent.click(within(dialog).getByRole("button", { name: "Reset Show All Commands" }));
  await waitFor(() => expect(commands.setSetting).toHaveBeenLastCalledWith({ keyboard_overrides: {} }));
  await waitFor(() => expect(button().textContent).toBe("⌘K"));
});

it("chooses each emoji shortcut's emoji on ⇧⌘J, beside the other shortcuts", async () => {
  let stored = defaults;
  commands.getSettings.mockImplementation(async () => stored);
  commands.setSetting.mockImplementation(async (update) => (stored = { ...stored, ...update }));
  renderShell();
  await screen.findByRole("main");
  fireEvent.keyDown(document.body, { key: "j", code: "KeyJ", metaKey: true, shiftKey: true });
  const dialog = await screen.findByRole("dialog", { name: "Keyboard Shortcuts" });
  const emoji = within(dialog).getByRole("table", { name: "Emoji shortcuts" });
  const shortcuts = within(emoji).getAllByRole("button", { name: /shortcut$/ }).map((button) => button.textContent);
  expect(shortcuts).toEqual(["⌃⌘1", "⌃⌘2", "⌃⌘3", "⌃⌘4", "⌃⌘5", "⌃⌘6", "⌃⌘7", "⌃⌘8", "⌃⌘9", "⌃⌘0"]);
  // The other commands are listed under them, once.
  expect(within(dialog).getByRole("table", { name: "Keyboard shortcuts" }).textContent).not.toContain("Emoji Shortcut 1");
  expect(within(dialog).getByRole("button", { name: "Emoji Shortcuts… shortcut" }).textContent).toBe("⇧⌘J");
  await waitFor(() => expect(document.activeElement).toBe(within(emoji).getByRole("button", { name: "Emoji Shortcut 1 emoji" })));

  fireEvent.click(within(emoji).getByRole("button", { name: "Emoji Shortcut 2 emoji" }));
  fireEvent.change(await screen.findByRole("searchbox", { name: "Search emoji" }), { target: { value: "party popper" } });
  fireEvent.click(await screen.findByRole("option", { name: "party popper" }));
  const chosen = [null, "🎉", null, null, null, null, null, null, null, null];
  await waitFor(() => expect(commands.setSetting).toHaveBeenCalledWith({ favorite_emoji: chosen }));
  await waitFor(() => expect(within(emoji).getByRole("button", { name: "Emoji Shortcut 2 emoji 🎉" }).textContent).toBe("🎉"));
  expect(screen.getByRole("dialog", { name: "Keyboard Shortcuts" })).toBeTruthy();

  // Removing it keeps focus on its row, so Escape still closes the dialog.
  fireEvent.click(within(emoji).getByRole("button", { name: "Remove Emoji Shortcut 2 emoji" }));
  await waitFor(() => expect(commands.setSetting).toHaveBeenLastCalledWith({ favorite_emoji: defaults.favorite_emoji }));
  expect(document.activeElement).toBe(within(emoji).getByRole("button", { name: "Emoji Shortcut 2 emoji" }));

  // A shortcut without ⌘ or ⌃ could not type in a message, so it is refused.
  fireEvent.click(within(emoji).getByRole("button", { name: "Emoji Shortcut 3 shortcut" }));
  fireEvent.keyDown(within(dialog).getByRole("textbox"), { key: "¡", code: "Digit1", altKey: true });
  expect(within(dialog).getByRole("alert").textContent).toBe("⌥1 has no ⌘ or ⌃, so it can't type in a message");
  expect(commands.setSetting).toHaveBeenCalledTimes(2);
});

it("stops the client reporter before the setting is saved", async () => {
  commands.setSetting.mockReturnValue(new Promise(() => {}));
  const event: ErrorEvent = { type: undefined, exception: { values: [{ type: "TypeError" }] } };
  renderShell(setCrashReportsEnabled);
  await openSettings();
  expect(beforeSend(event)).not.toBeNull();
  fireEvent.click(screen.getByRole("switch", { name: /Send crash reports/ }));
  await waitFor(() => expect(beforeSend(event)).toBeNull());
  await waitFor(() => expect(commands.setSetting).toHaveBeenCalledWith({ crash_reports: false }));
});

it("never reports before the saved opt-out is read, or after a failed read", async () => {
  let resolve!: (settings: Settings) => void;
  commands.getSettings.mockReturnValueOnce(new Promise((done) => (resolve = done)));
  const onCrashReportsChange = vi.fn();
  renderShell(onCrashReportsChange);
  await waitFor(() => expect(commands.getSettings).toHaveBeenCalled());
  expect(screen.queryByRole("main")).toBeNull();
  resolve({ ...defaults, crash_reports: false });
  await screen.findByRole("main");
  await waitFor(() => expect(queryClient.getQueryData(["app_shell", "get_settings"])).toBeDefined());
  expect(onCrashReportsChange).not.toHaveBeenCalledWith(true);
  cleanup();
  queryClient.clear();
  commands.getSettings.mockRejectedValueOnce(new Error("db"));
  renderShell(onCrashReportsChange);
  await waitFor(() => expect(commands.getSettings).toHaveBeenCalledTimes(2));
  await screen.findByRole("main");
  expect(onCrashReportsChange).not.toHaveBeenCalledWith(true);
});

it("keeps a pending opt-out over an earlier save's snapshot", async () => {
  const saves: ((settings: Settings) => void)[] = [];
  commands.setSetting.mockImplementation(() => new Promise((done) => saves.push(done)));
  const event: ErrorEvent = { type: undefined, exception: { values: [{ type: "TypeError" }] } };
  renderShell(setCrashReportsEnabled);
  await openSettings();
  await waitFor(() => expect(beforeSend(event)).not.toBeNull());
  fireEvent.click(screen.getByRole("switch", { name: "Open at login" }));
  fireEvent.click(screen.getByRole("switch", { name: /Send crash reports/ }));
  await waitFor(() => expect(saves).toHaveLength(2));
  saves[0]!({ ...defaults, open_at_login: true });
  await waitFor(() => expect(commands.setSetting).toHaveBeenCalledTimes(2));
  await new Promise((done) => setTimeout(done));
  expect(beforeSend(event)).toBeNull();
  expect((screen.getByRole("switch", { name: /Send crash reports/ }) as HTMLInputElement).checked).toBe(false);
  commands.getSettings.mockResolvedValue({ ...defaults, open_at_login: true, crash_reports: false });
  saves[1]!({ ...defaults, open_at_login: true, crash_reports: false });
  await waitFor(() => expect(commands.getSettings).toHaveBeenCalledTimes(2));
  expect(beforeSend(event)).toBeNull();
});

it("shows the selected conversation's photos on ⌘P and links on ⌘L, selected for the arrows and Return", async () => {
  const conversation = summary(1, { title: "Alex Kim" });
  commands.listConversations.mockResolvedValueOnce({ items: [conversation], next: null });
  commands.getConversation.mockResolvedValue(conversation);
  const photo = { id: 3, part: 0, name: "beach.heic", mime_type: "image/heic", uti: null, total_bytes: null, availability: "Available" as const };
  const links = [4, 5].map((id) => ({ id, part: 0, url: `https://example.com/${id}`, domain: "example.com", title: `Example ${id}`, site_name: null }));
  commands.loadShared.mockImplementation(async (_id, kind) => ({ messages: [message(2, kind === "Photos" ? { attachments: [photo] } : { links })], next: null }));
  commands.openLink.mockResolvedValue(null);
  commands.openAttachment.mockResolvedValue(null);
  // React Aria acts on Return at key up.
  const pressReturn = () => {
    fireEvent.keyDown(document.activeElement!, { key: "Enter", code: "Enter" });
    fireEvent.keyUp(document.activeElement!, { key: "Enter", code: "Enter" });
  };
  renderShell();
  await screen.findByRole("heading", { name: "Alex Kim" });
  // A sighted reader's pointer; fireEvent's clicks read as a screen reader's, whose cursor React Aria leaves on the dialog.
  fireEvent.pointerMove(document.body);
  fireEvent.keyDown(document.body, { key: "p", code: "KeyP", metaKey: true });
  const photos = await screen.findByRole("dialog", { name: "Photos" });
  const tile = await within(photos).findByRole("option", { name: "beach.heic, Preparing preview" });
  await waitFor(() => expect(document.activeElement).toBe(tile));
  pressReturn();
  expect(commands.openAttachment).toHaveBeenCalledWith(3);
  expect(commands.loadShared).toHaveBeenCalledWith(1, "Photos", null, 60);
  // Another dialog covers the window, so ⌘L waits for it to close.
  fireEvent.keyDown(document.body, { key: "l", code: "KeyL", metaKey: true });
  expect(screen.queryByRole("dialog", { name: "Links" })).toBeNull();
  fireEvent.click(within(photos).getByRole("button", { name: "Done" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  fireEvent.pointerMove(document.body);
  fireEvent.keyDown(document.body, { key: "l", code: "KeyL", metaKey: true });
  const first = await within(await screen.findByRole("dialog", { name: "Links" })).findByRole("option", { name: /Example 4/ });
  await waitFor(() => expect(document.activeElement).toBe(first));
  fireEvent.keyDown(first, { key: "ArrowDown", code: "ArrowDown" });
  expect(document.activeElement).toBe(screen.getByRole("option", { name: /Example 5/ }));
  pressReturn();
  expect(commands.openLink).toHaveBeenCalledWith(5);
  fireEvent.click(screen.getByRole("option", { name: /Example 4/ }));
  expect(commands.openLink).toHaveBeenCalledWith(4);
  commands.getConversation.mockReset();
  fire("messageStoreReset");
});

it("shows all group members from the header or ⌥⌘I, with each person's details and Add", async () => {
  const group = summary(1, {
    title: "Trip",
    is_group: true,
    members: [
      { participant: 1, name: "Alex Kim", address: "+15555550101" },
      { participant: 2, name: "Sam Lee", address: "sam@example.com" },
      { participant: 3, name: null, address: "+15555550103" },
      { participant: 4, name: null, address: "four@example.com" },
    ],
  });
  const direct = summary(2, { title: "Alex Kim" });
  commands.listConversations.mockResolvedValueOnce({ items: [group, direct], next: null });
  commands.getConversation.mockImplementation(async (id: number) => (id === 1 ? group : direct));
  const shortcut = { key: "Dead", code: "KeyI", metaKey: true, altKey: true };
  const info = () => screen.queryByRole("complementary", { name: "Group Info" });
  renderShell();
  const trigger = await screen.findByRole("button", { name: "Show Group Info" });
  expect(trigger.closest("h1")?.title).toContain("⌥⌘I");
  fireEvent.click(trigger);
  expect(trigger.getAttribute("aria-expanded")).toBe("true");
  const members = within(info()!).getByRole("list", { name: "Group members" });
  expect(within(members).getAllByRole("button").map((button) => button.getAttribute("aria-label") ?? button.textContent)).toEqual([
    "Alex Kim, +1 (555) 555-0101", "Sam Lee, sam@example.com", "+1 (555) 555-0103", "four@example.com", "Add",
  ]);
  fireEvent.click(within(members).getByRole("button", { name: /Sam Lee/ }));
  const details = await screen.findByRole("dialog", { name: "Contact details" });
  expect(within(details).getAllByRole("article").map((card) => card.getAttribute("aria-label"))).toEqual(["Sam Lee"]);
  fireEvent.click(within(details).getByRole("button", { name: "Done" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  fireEvent.click(within(members).getByRole("button", { name: "Add" }));
  const add = await screen.findByRole("dialog", { name: "Add People" });
  fireEvent.keyDown(document.activeElement!, shortcut);
  fireEvent.click(within(add).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(info()).not.toBeNull());
  fireEvent.click(within(info()!).getByRole("button", { name: "Close Group Info" }));
  expect(info()).toBeNull();

  const composer = within(screen.getByRole("region", { name: "Composer" })).getByRole("textbox");
  composer.focus();
  fireEvent.keyDown(composer, shortcut);
  const close = within(info()!).getByRole("button", { name: "Close Group Info" });
  expect(document.activeElement).toBe(close);
  fireEvent.keyDown(close, { ...shortcut, repeat: true });
  expect(info()).not.toBeNull();
  fireEvent.keyDown(close, { key: "Escape" });
  expect(info()).toBeNull();
  expect(document.activeElement).toBe(composer);
  fireEvent.keyDown(composer, shortcut);
  expect(info()).not.toBeNull();
  act(() => selectConversation(2));
  await screen.findByRole("heading", { name: "Alex Kim" });
  expect(screen.queryByRole("button", { name: "Show Group Info" })).toBeNull();
  fireEvent.keyDown(document.body, shortcut);
  expect(info()).toBeNull();
  commands.getConversation.mockReset();
  fire("messageStoreReset");
});

it("adds people on ⇧⌘A with the keyboard already in a To: field: Add People over a group, a New Message to the person of a conversation of two", async () => {
  const group = summary(1, { title: "Trip", is_group: true });
  const alex = summary(2, { title: "Alex Kim" });
  commands.listConversations.mockResolvedValueOnce({ items: [group, alex], next: null });
  commands.getConversation.mockImplementation(async (id: number) => (id === 1 ? group : alex));
  renderShell();
  await screen.findByRole("heading", { name: "Trip" });
  fireEvent.keyDown(document.body, { key: "a", code: "KeyA", metaKey: true, shiftKey: true });
  const dialog = await screen.findByRole("dialog", { name: "Add People" });
  expect(document.activeElement).toBe(within(dialog).getByRole("textbox", { name: "To" }));
  fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  // The dialog gives the keyboard back to the conversation's row a frame after it closes.
  await waitFor(() => expect(document.activeElement?.getAttribute("role")).toBe("option"));
  act(() => selectConversation(2));
  await screen.findByRole("heading", { name: "Alex Kim" });
  fireEvent.keyDown(document.activeElement!, { key: "a", code: "KeyA", metaKey: true, shiftKey: true });
  const to = () => within(screen.getByRole("region", { name: "New Message" })).getByRole("textbox", { name: "To" });
  expect(screen.getByRole("button", { name: "Remove Alex Kim" })).toBeTruthy();
  await waitFor(() => expect(document.activeElement).toBe(to()));
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.keyDown(to(), { key: "Escape" });
  expect(getSelection()).toMatchObject({ conversation: 2, newMessage: false });
  fireEvent.click(await screen.findByRole("button", { name: "Add People" }));
  expect(getSelection()).toMatchObject({ newMessage: true, to: [{ address: "+15555550101", name: "Alex Kim" }] });
  commands.getConversation.mockReset();
  fire("messageStoreReset");
});

it("lists every command on ⌘K and runs the chosen one", async () => {
  renderShell();
  await screen.findByRole("main");
  fireEvent.keyDown(document.body, { key: "k", code: "KeyK", metaKey: true });
  const settings = await screen.findByRole("option", { name: /Settings…/ });
  expect(screen.getAllByRole("option")).toHaveLength(32); // five shell, twenty-two conversations, four search commands, and the assistant's one; never the emoji shortcuts
  fireEvent.click(settings);
  expect(await screen.findByRole("dialog", { name: "Settings" })).toBeTruthy();
});

it("opens message search from the selected conversation's header", async () => {
  commands.getConversation.mockResolvedValue(summary(1, { title: "Example conversation" }));
  renderShell();
  await screen.findByRole("main");
  act(() => selectConversation(1));
  fireEvent.click(await screen.findByRole("button", { name: "Search messages" }));
  expect(await screen.findByRole("dialog", { name: "Search" })).toBeTruthy();
  expect(screen.getByRole("textbox", { name: "Search messages" })).toBeTruthy();
});

it("returns focus from search to the selected conversation, never to the Search button that opened it", async () => {
  // jsdom lays nothing out; a viewport lets the sidebar's virtualizer render rows.
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  commands.listConversations.mockResolvedValue({ items: [summary(1, { title: "Alex Kim" }), summary(2, { title: "Book club" })], next: null });
  commands.getConversation.mockResolvedValue(summary(2, { title: "Book club" }));
  renderShell();
  await screen.findAllByRole("option");
  act(() => selectConversation(2));
  const search = screen.getByRole("button", { name: "Search" });
  search.focus();
  fireEvent.keyDown(search, { key: "/", code: "Slash" });
  const input = await screen.findByRole("textbox", { name: "Search messages" });
  await waitFor(() => expect(document.activeElement).toBe(input));
  fireEvent.keyDown(input, { key: "Escape" });
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("option", { name: /Book club/ })));
  fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
  expect(document.activeElement).toBe(screen.getByRole("option", { name: /Alex Kim/ }));
  vi.restoreAllMocks();
  commands.getConversation.mockReset();
});

it("moves focus from search to the message opened there, never back to the conversation list", async () => {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  commands.listConversations.mockResolvedValue({ items: [summary(1, { title: "Alex Kim" }), summary(2, { title: "Book club" })], next: null });
  commands.getConversation.mockImplementation(async (id: number) => summary(id));
  const hit = { kind: "MessageText", message: 21, conversation: 2, conversation_title: "Book club", sender: "Alex Kim", from_me: false, sent_at: 0, matched: "Body", snippet: { text: "hit 21", highlights: [] }, url: null, recently_deleted: false };
  commands.search.mockResolvedValue({ session: "s1", total: 1, offset: 0, next: null, hits: [hit] });
  // The opened conversation's messages are still loading when the palette closes.
  let load!: () => void;
  commands.messageContext.mockReturnValue(new Promise((resolve) => (load = () => resolve({ conversation: summary(2), messages: [message(21)], focus: 21 }))));
  renderShell();
  await screen.findAllByRole("option");
  act(() => selectConversation(1));
  fireEvent.keyDown(document.body, { key: "/", code: "Slash" });
  const input = await screen.findByRole("textbox", { name: "Search messages" });
  fireEvent.change(input, { target: { value: "hit" } });
  await screen.findByRole("option", { name: /hit 21/ });
  fireEvent.keyDown(input, { key: "ArrowDown" });
  fireEvent.keyDown(input, { key: "Enter" });
  fireEvent.keyUp(input, { key: "Enter" });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  // Past the frame in which a closed palette returns focus to the conversation it was opened from.
  await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
  expect(screen.getByRole("region", { name: "Timeline" }).contains(document.activeElement)).toBe(true);
  await act(async () => load());
  await waitFor(() => expect(document.activeElement?.getAttribute("data-message")).toBe("21"));
  // The selection outlives this test; the next one starts from the first conversation.
  act(() => selectConversation(1));
  vi.restoreAllMocks();
  commands.getConversation.mockReset();
});

it("focuses the composer of a clicked conversation, with its own draft, while ↓ in the list stays there", async () => {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  const conversations = [summary(1, { title: "Alex Kim" }), summary(2, { title: "Book club" }), summary(3, { title: "Sam Lee" })];
  commands.listConversations.mockResolvedValue({ items: conversations, next: null });
  commands.getConversation.mockImplementation(async (id: number) => conversations[id - 1]);
  commands.getDraft.mockImplementation(async (key) => (key === "dm:2" ? { conversation: key, body: "see you", updated_at: 0 } : null));
  renderShell();
  await waitFor(() => expect(getSelection().conversation).toBe(1));
  const field = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
  await field();
  const row = (name: RegExp) => screen.getByRole("option", { name });
  fireEvent.click(row(/Book club/));
  await waitFor(async () => expect(document.activeElement).toBe(await field()));
  expect((await field()).value).toBe("see you");
  expect(getSelection()).toMatchObject({ conversation: 2, compose: false });
  // Keyboard selection keeps focus on the list, so ↓ goes on moving through it.
  row(/Book club/).focus();
  fireEvent.keyDown(row(/Book club/), { key: "ArrowDown" });
  await waitFor(() => expect(getSelection().conversation).toBe(3));
  expect(document.activeElement).toBe(row(/Sam Lee/));
  commands.getDraft.mockReset();
  vi.restoreAllMocks();
  commands.getConversation.mockReset();
});

it("shows a message sent from the composer in the timeline at once, after its newest, the field empty", async () => {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  commands.listConversations.mockResolvedValue({ items: [summary(1, { title: "Alex Kim" })], next: null });
  commands.getConversation.mockResolvedValue(summary(1, { title: "Alex Kim" }));
  commands.loadTimeline.mockResolvedValue({ messages: [message(5)], next: null });
  // The queue has not answered yet.
  commands.sendMessage.mockReturnValue(new Promise(() => {}));
  renderShell();
  act(() => selectConversation(1));
  const field = await screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
  const bubbles = () => [...screen.getByRole("region", { name: "Timeline" }).querySelectorAll("[data-bubble]")].map((bubble) => bubble.textContent);
  await waitFor(() => expect(bubbles()).toEqual(["message 5"]));
  fireEvent.change(field, { target: { value: "on my way" } });
  fireEvent.keyDown(field, { key: "Enter" });
  await waitFor(() => expect(bubbles()).toEqual(["message 5", "on my way"]));
  expect(field.value).toBe("");
  expect(screen.getByRole("region", { name: "Composer" }).textContent).not.toContain("on my way");
  vi.restoreAllMocks();
  commands.getConversation.mockReset();
  commands.loadTimeline.mockReset();
  commands.sendMessage.mockReset();
});

it("moves between the sidebar and the chat with Return or →, and Escape or ←", async () => {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  commands.listConversations.mockResolvedValue({ items: [summary(1, { title: "Alex Kim" }), summary(2, { title: "Book club" })], next: null });
  commands.getConversation.mockResolvedValue(summary(1, { title: "Alex Kim" }));
  commands.loadTimeline.mockResolvedValue({ messages: [message(5)], next: null });
  renderShell();
  act(() => selectConversation(1));
  const row = await screen.findByRole("option", { name: /Alex Kim/ });
  const input = await screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
  for (const [into, back] of [["Enter", "Escape"], ["ArrowRight", "ArrowLeft"]]) {
    row.focus();
    fireEvent.keyDown(row, { key: into });
    expect(document.activeElement).toBe(input);
    fireEvent.keyDown(input, { key: back });
    expect(document.activeElement).toBe(row);
  }
  // In the chat, ↓ scrolls the timeline instead of changing conversation, and / is typed, not a search.
  fireEvent.keyDown(row, { key: "Enter" });
  const scroller = screen.getByRole("list", { name: /^Messages/ }).parentElement!;
  scroller.scrollTop = 100;
  fireEvent.keyDown(input, { key: "ArrowDown" });
  expect(scroller.scrollTop).toBe(140);
  fireEvent.keyDown(input, { key: "/", code: "Slash" });
  expect(screen.queryByRole("textbox", { name: "Search messages" })).toBeNull();
  // ↑ selects the newest message even with a draft, which stays in the field.
  fireEvent.change(input, { target: { value: "hi" } });
  fireEvent.keyDown(input, { key: "ArrowUp" });
  await waitFor(() => expect(document.activeElement?.closest("[data-message]")?.getAttribute("data-message")).toBe("5"));
  // ⌘↑ and ⌘↓ scroll half the timeline's height and keep focus in it, so the arrows still work.
  scroller.scrollTop = 1000;
  fireEvent.keyDown(document.activeElement!, { key: "ArrowUp", metaKey: true });
  expect(scroller.scrollTop).toBe(700);
  fireEvent.keyDown(document.activeElement!, { key: "ArrowDown", metaKey: true });
  expect(scroller.scrollTop).toBe(1000);
  expect(document.activeElement).toBe(scroller);
  fireEvent.keyDown(scroller, { key: "ArrowDown" });
  expect(document.activeElement).toBe(input);
  expect(input.value).toBe("hi");
  // ← in the middle of a draft moves the caret, not the focus.
  input.setSelectionRange(1, 1);
  fireEvent.keyDown(input, { key: "ArrowLeft" });
  expect(document.activeElement).toBe(input);
  // Holding ← to reach the start of the draft stops there.
  input.setSelectionRange(0, 0);
  fireEvent.keyDown(input, { key: "ArrowLeft", repeat: true });
  expect(document.activeElement).toBe(input);
  expect(row.getAttribute("aria-selected")).toBe("true");
  vi.restoreAllMocks();
  commands.getConversation.mockReset();
  commands.loadTimeline.mockReset();
});

it("gives each tab its place back: the composer's caret, the selected message, the conversation's row", async () => {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  const conversations = [summary(1, { title: "Alex Kim" }), summary(2, { title: "Book club" }), summary(3, { title: "Sam Lee" })];
  commands.listConversations.mockResolvedValue({ items: conversations, next: null });
  commands.getConversation.mockImplementation(async (id: number) => conversations[id - 1]);
  commands.getDraft.mockImplementation(async (key) => (key === "dm:2" ? { conversation: key, body: "see you", updated_at: 0 } : null));
  commands.loadTimeline.mockResolvedValue({ messages: [message(20)], next: null });
  renderShell();
  act(() => selectConversation(1));
  const press = (init: KeyboardEventInit) => fireEvent.keyDown(document.activeElement!, init);
  const nextTab = { key: "Tab", code: "Tab", ctrlKey: true };
  const field = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
  const row = (name: RegExp) => screen.getByRole("option", { name });
  const focusedMessage = () => document.activeElement?.closest("[data-message]")?.getAttribute("data-message");

  // The first tab is left in Book club's draft, the caret inside it.
  fireEvent.click(await screen.findByRole("option", { name: /Book club/ }));
  await waitFor(async () => expect(document.activeElement).toBe(await field()));
  (await field()).setSelectionRange(3, 3);
  // A new tab starts in the conversation list, as the window does, and ↓ moves on from its row.
  press({ key: "t", code: "KeyT", metaKey: true });
  await waitFor(() => expect(document.activeElement).toBe(row(/Alex Kim/)));
  press({ key: "ArrowDown" });
  press({ key: "ArrowDown" });
  await waitFor(() => expect(document.activeElement).toBe(row(/Sam Lee/)));
  press(nextTab);
  await waitFor(async () => expect(document.activeElement).toBe(await field()));
  expect(await field()).toMatchObject({ value: "see you", selectionStart: 3, selectionEnd: 3 });
  // Left on a message, the first tab comes back to it, and the second to its row.
  press({ key: "ArrowUp" });
  await waitFor(() => expect(focusedMessage()).toBe("20"));
  press(nextTab);
  await waitFor(() => expect(document.activeElement).toBe(row(/Sam Lee/)));
  press({ ...nextTab, shiftKey: true });
  await waitFor(() => expect(focusedMessage()).toBe("20"));
  // A click on a tab leaves the keyboard in the tab's place, not on its button, and so does closing one.
  fireEvent.click(within(screen.getByRole("group", { name: "Tabs" })).getByRole("button", { name: "Sam Lee" }));
  await waitFor(() => expect(document.activeElement).toBe(row(/Sam Lee/)));
  press({ key: "w", code: "KeyW", metaKey: true });
  await waitFor(() => expect(focusedMessage()).toBe("20"));
  expect(getSelection()).toMatchObject({ conversation: 2, tabs: [2], resume: null });
  vi.restoreAllMocks();
  commands.getConversation.mockReset();
  commands.getDraft.mockReset();
  commands.loadTimeline.mockReset();
});

it("finds commands by plain-language description, best match first", async () => {
  renderShell();
  await screen.findByRole("main");
  fireEvent.keyDown(document.body, { key: "k", code: "KeyK", metaKey: true });
  const field = await screen.findByRole("textbox", { name: "Search commands" });
  const titles = () => screen.queryAllByRole("option").map((option) => option.textContent);
  fireEvent.change(field, { target: { value: "how do I hide the sidebar" } });
  expect(titles()).toEqual(["Toggle Sidebar⌃⌘S"]);
  fireEvent.change(field, { target: { value: "go to the next chat" } });
  expect(titles()[0]).toBe("Next Conversation⌥↓");
  fireEvent.change(field, { target: { value: "find messages" } });
  expect(titles()[0]).toBe("Search Messages/");
  fireEvent.change(field, { target: { value: "zzz" } });
  expect(titles()).toEqual(["No matching commands"]);
});

it("shows the recovery screen for a newer schema and reports nothing", async () => {
  commands.getStartupState.mockResolvedValue({ NewerSchema: { found: 7, known: 5 } });
  const onCrashReportsChange = vi.fn();
  renderShell(onCrashReportsChange);
  expect(await screen.findByText(/library is at version 7.*up to version 5/)).toBeTruthy();
  expect(onCrashReportsChange).toHaveBeenCalledWith(false);
  expect(commands.getSettings).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Restore" }));
  await waitFor(() => expect(commands.restoreRecoveryCopy).toHaveBeenCalledOnce());
});

it("explains a startup failure and retries without entering the main window", async () => {
  commands.getStartupState.mockRejectedValueOnce({ code: "infra.sqlite" });
  const reporter = vi.fn();
  renderShell(reporter);
  expect(await screen.findByRole("heading", { name: "Supermessage could not start" })).toBeTruthy();
  expect(screen.queryByRole("region", { name: "Coverage" })).toBeNull();
  expect(reporter).not.toHaveBeenCalledWith(true);
  fireEvent.click(screen.getByRole("button", { name: "Try Again" }));
  expect(await screen.findByRole("region", { name: "Coverage" })).toBeTruthy();
});

it("retries a failed settings read before allowing setup or the main window", async () => {
  commands.getSettings.mockRejectedValueOnce({ code: "app_shell.db" });
  renderShell();
  expect(await screen.findByRole("heading", { name: "Settings could not be loaded" })).toBeTruthy();
  expect(screen.queryByRole("region", { name: "Coverage" })).toBeNull();
  expect(commands.getSettings).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByRole("button", { name: "Try Again" }));
  expect(await screen.findByRole("region", { name: "Coverage" })).toBeTruthy();
});

it("retries a failed access check instead of leaving Continue disabled without an explanation", async () => {
  commands.getSettings.mockResolvedValue({ ...defaults, onboarding_completed: false });
  commands.getSourceStatus.mockRejectedValueOnce({ code: "source.unavailable" });
  renderShell();
  expect(await screen.findByRole("alert")).toHaveProperty("textContent", "Access to Messages could not be checked.");
  expect(screen.getByRole("button", { name: "Continue" }).hasAttribute("disabled")).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Try Again" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Continue" }).hasAttribute("disabled")).toBe(false));
});

it("keeps a failed Contacts request on its step and allows a retry", async () => {
  commands.getSettings.mockResolvedValue({ ...defaults, onboarding_completed: false });
  commands.getContactsAccess.mockResolvedValue("NotDetermined");
  commands.requestContactsAccess.mockRejectedValueOnce({ code: "message_store.db" }).mockResolvedValueOnce("Authorized");
  renderShell();
  fireEvent.click(await screen.findByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("alert")).toHaveProperty("textContent", "Contacts access could not be requested. Try again or choose Not Now.");
  expect(screen.getByRole("heading", { name: "Show names from Contacts" })).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Allow Access" }));
  expect(await screen.findByRole("heading", { name: "Allow sending through Messages" })).toBeTruthy();
  expect(commands.requestContactsAccess).toHaveBeenCalledTimes(2);
});

it("waits for setup persistence and keeps a failed completion on the final step", async () => {
  const incomplete = { ...defaults, onboarding_completed: false };
  commands.getSettings.mockResolvedValue(incomplete);
  let reject!: (error: unknown) => void;
  commands.setSetting.mockImplementationOnce(() => new Promise((_resolve, fail) => (reject = fail)));
  renderShell();
  for (const title of ["Allow Full Disk Access", "Show names from Contacts", "Allow sending through Messages", "Allow Accessibility"]) {
    await screen.findByRole("heading", { name: title });
    fireEvent.click(await screen.findByRole("button", { name: "Continue" }));
  }
  fireEvent.click(await screen.findByRole("button", { name: "Get Started" }));
  await waitFor(() => expect(commands.setSetting).toHaveBeenCalledWith({ onboarding_completed: true }));
  fire("settingsChanged", { key: "onboarding_completed" });
  expect(screen.getByRole("heading", { name: "Crash reports" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Saving setup…" }).hasAttribute("disabled")).toBe(true);
  expect(screen.queryByRole("region", { name: "Coverage" })).toBeNull();
  act(() => reject({ code: "app_shell.db" }));
  expect(await screen.findByRole("alert")).toHaveProperty("textContent", "Setup could not be saved. Choose Get Started to try again.");
  expect(screen.getByRole("heading", { name: "Crash reports" })).toBeTruthy();
  commands.getSettings.mockResolvedValue(defaults);
  commands.setSetting.mockResolvedValueOnce(defaults);
  fireEvent.click(screen.getByRole("button", { name: "Get Started" }));
  expect(await screen.findByRole("region", { name: "Coverage" })).toBeTruthy();
});

it("reviews setup without deleting local data or changing other preferences", async () => {
  commands.getSettings.mockResolvedValue({ ...defaults, crash_reports: false });
  commands.setSetting.mockImplementationOnce(async () => {
    const settings = { ...defaults, crash_reports: false, onboarding_completed: false };
    commands.getSettings.mockResolvedValue(settings);
    return settings;
  });
  renderShell();
  await openSettings();
  fireEvent.click(screen.getByRole("button", { name: "Review Setup…" }));
  expect(await screen.findByRole("heading", { name: "Allow Full Disk Access" })).toBeTruthy();
  expect(commands.setSetting).toHaveBeenCalledWith({ onboarding_completed: false });
  expect(commands.deleteLocalData).not.toHaveBeenCalled();
  for (const title of ["Allow Full Disk Access", "Show names from Contacts", "Allow sending through Messages", "Allow Accessibility"]) {
    await screen.findByRole("heading", { name: title });
    fireEvent.click(await screen.findByRole("button", { name: "Continue" }));
  }
  expect(await screen.findByRole("switch", { name: "Send crash reports" })).toBeTruthy();
  expect(queryClient.getQueryData<Settings>(["app_shell", "get_settings"])?.crash_reports).toBe(false);
});

it("onboards through every permission in turn (Full Disk Access, Contacts, Automation, Accessibility), each with what needs it, then crash reports and the window", async () => {
  commands.getSettings.mockResolvedValue({ ...defaults, onboarding_completed: false });
  commands.getSourceStatus.mockResolvedValue("NeedsFullDiskAccess");
  commands.getContactsAccess.mockResolvedValue("NotDetermined");
  commands.getAutomationStatus.mockResolvedValue("NotAsked");
  commands.requestAutomation.mockImplementation(async () => commands.getAutomationStatus.mockResolvedValue("Denied"));
  commands.getAccessibility.mockResolvedValue(false);
  commands.setSetting.mockImplementation(async (update) => ({ ...defaults, ...update }));
  renderShell();
  expect(await screen.findByRole("heading", { name: "Allow Full Disk Access" })).toBeTruthy();
  expect(screen.getByText("Step 1 of 5")).toBeTruthy();
  expect(await screen.findByText("Required to show your conversations: Supermessage reads your Messages history from this Mac.")).toBeTruthy();
  const next = screen.getByRole("button", { name: "Continue" });
  expect(next.hasAttribute("disabled")).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Open System Settings" }));
  await waitFor(() => expect(commands.openSystemSettings).toHaveBeenCalledWith("FullDiskAccess"));

  commands.getSourceStatus.mockResolvedValue("Ready");
  fire("sourceStatusChanged", "Ready");
  await waitFor(() => expect(screen.getByRole("button", { name: "Continue" }).hasAttribute("disabled")).toBe(false));
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));

  // The macOS Contacts prompt follows Full Disk Access without another click.
  expect(await screen.findByRole("heading", { name: "Show names from Contacts" })).toBeTruthy();
  expect(screen.getByText("Optional, for names and photos in place of phone numbers and email addresses; your contacts never leave this Mac.")).toBeTruthy();
  await waitFor(() => expect(commands.requestContactsAccess).toHaveBeenCalledOnce());

  // The macOS Automation prompt shows here, not at the first send; refused there, it is turned on in
  // System Settings, which the step notices on its own.
  expect(await screen.findByRole("heading", { name: "Allow sending through Messages" })).toBeTruthy();
  expect(screen.getByText("Step 3 of 5")).toBeTruthy();
  expect(screen.getByText("Needed to send messages: Supermessage asks Messages to send what you write.")).toBeTruthy();
  await waitFor(() => expect(commands.requestAutomation).toHaveBeenCalledOnce());
  fireEvent.click(await screen.findByRole("button", { name: "Open System Settings" }));
  await waitFor(() => expect(commands.openSystemSettings).toHaveBeenCalledWith("Automation"));
  commands.getAutomationStatus.mockResolvedValue("Granted");
  expect(await screen.findByText("Sending through Messages is on.", undefined, { timeout: 2000 })).toBeTruthy();
  expect(commands.requestAutomation).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));

  // The macOS Accessibility prompt shows here, not the first time a message's menu is used.
  expect(await screen.findByRole("heading", { name: "Allow Accessibility" })).toBeTruthy();
  expect(screen.getByText("Needed for tapbacks and replies: Supermessage chooses them in Messages for you, and uses it on nothing else.")).toBeTruthy();
  await waitFor(() => expect(commands.requestAccessibility).toHaveBeenCalledOnce());
  fireEvent.click(screen.getByRole("button", { name: "Open System Settings" }));
  await waitFor(() => expect(commands.openSystemSettings).toHaveBeenCalledWith("Accessibility"));
  commands.getAccessibility.mockResolvedValue(true);
  expect(await screen.findByText("Accessibility is on.", undefined, { timeout: 2000 })).toBeTruthy();
  expect(commands.requestAccessibility).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));

  expect(await screen.findByRole("heading", { name: "Crash reports" })).toBeTruthy();
  expect((screen.getByRole("switch", { name: "Send crash reports" }) as HTMLInputElement).checked).toBe(true);
  commands.getSettings.mockResolvedValue(defaults);
  fireEvent.click(screen.getByRole("button", { name: "Get Started" }));
  await waitFor(() => expect(commands.setSetting).toHaveBeenCalledWith({ onboarding_completed: true }));
  expect(await screen.findByRole("region", { name: "Coverage" })).toBeTruthy();
});

it("sends turned-off Contacts access to System Settings during setup and shows when it comes back on", async () => {
  commands.getSettings.mockResolvedValue({ ...defaults, onboarding_completed: false });
  commands.getContactsAccess.mockResolvedValue("Denied");
  renderShell();
  expect(await screen.findByText("Step 1 of 5")).toBeTruthy();
  fireEvent.click(await screen.findByRole("button", { name: "Continue" }));
  expect(await screen.findByText("Step 2 of 5")).toBeTruthy();
  fireEvent.click(await screen.findByRole("button", { name: "Open System Settings" }));
  await waitFor(() => expect(commands.openSystemSettings).toHaveBeenCalledWith("Contacts"));
  expect(screen.queryByRole("button", { name: "Allow Access" })).toBeNull();

  commands.getContactsAccess.mockResolvedValue("Authorized");
  fire("messageStoreCoverageChanged");
  expect(await screen.findByText("Contacts access is on.")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Allow sending through Messages" })).toBeTruthy();
});

it("continues setup when Contacts is declined in the macOS prompt and Automation and Accessibility are skipped, and keeps the crash-report choice", async () => {
  commands.getSettings.mockResolvedValue({ ...defaults, onboarding_completed: false });
  commands.getContactsAccess.mockResolvedValue("NotDetermined");
  commands.requestContactsAccess.mockResolvedValueOnce("Denied");
  commands.getAutomationStatus.mockResolvedValue("Denied");
  commands.getAccessibility.mockResolvedValue(false);
  commands.setSetting.mockImplementation(async (update) => ({ ...defaults, onboarding_completed: false, ...update }));
  renderShell();
  fireEvent.click(await screen.findByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Allow sending through Messages" })).toBeTruthy();
  fireEvent.click(await screen.findByRole("button", { name: "Not Now" }));
  expect(commands.requestAutomation).not.toHaveBeenCalled();
  expect(await screen.findByRole("heading", { name: "Allow Accessibility" })).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Not Now" }));
  fireEvent.click(await screen.findByRole("switch", { name: "Send crash reports" }));
  await waitFor(() => expect(commands.setSetting).toHaveBeenCalledWith({ crash_reports: false }));
  expect(commands.requestContactsAccess).toHaveBeenCalledOnce();
  expect(screen.getByRole("heading", { name: "Crash reports" })).toBeTruthy();
});

it("runs setup again, permission by permission, when Full Disk Access goes missing after onboarding", async () => {
  commands.getSourceStatus.mockResolvedValue("NeedsFullDiskAccess");
  commands.setSetting.mockImplementation(async (update) => {
    const settings = { ...defaults, ...update };
    commands.getSettings.mockResolvedValue(settings);
    return settings;
  });
  renderShell();
  expect(await screen.findByRole("heading", { name: "Allow Full Disk Access" })).toBeTruthy();
  expect(screen.getByText("Step 1 of 5")).toBeTruthy();
  expect(screen.queryByRole("region", { name: "Coverage" })).toBeNull();
  // Setup stays incomplete across the relaunch macOS asks for, so the other permissions follow.
  await waitFor(() => expect(commands.setSetting).toHaveBeenCalledWith({ onboarding_completed: false }));
  expect(commands.setSetting).toHaveBeenCalledOnce();
  commands.getSourceStatus.mockResolvedValue("Ready");
  fire("sourceStatusChanged", "Ready");
  await waitFor(() => expect(screen.getByRole("button", { name: "Continue" }).hasAttribute("disabled")).toBe(false));
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Show names from Contacts" })).toBeTruthy();
  expect(screen.queryByRole("region", { name: "Coverage" })).toBeNull();
});

it("explains a Messages history it cannot read", async () => {
  for (const [status, text] of [
    ["MessagesNotSetUp", /Messages is not set up/],
    [{ UnsupportedSchema: { missing_columns: ["guid"] } }, /cannot read\. Update Supermessage/],
    [{ Unreadable: { code: "sqlite.Corrupt" } }, /\(sqlite\.Corrupt\)/],
  ] satisfies [SourceStatus, RegExp][]) {
    commands.getSourceStatus.mockResolvedValue(status);
    renderShell();
    const indicator = await screen.findByRole("region", { name: "Coverage" });
    expect(await within(indicator).findByText(text)).toBeTruthy();
    cleanup();
    queryClient.clear();
  }
});

it("shows import progress without counts and refetches it on coverage and reset events", async () => {
  commands.getContactsAccess.mockResolvedValue("Denied");
  renderShell();
  const indicator = await screen.findByRole("region", { name: "Coverage" });
  expect(await within(indicator).findByText("Importing history, 25%")).toBeTruthy();
  expect(within(indicator).queryByText(/searchable|could not be read|not on this Mac/)).toBeNull();
  fireEvent.click(within(indicator).getByRole("button", { name: "Allow Contacts in System Settings" }));
  await waitFor(() => expect(commands.openSystemSettings).toHaveBeenCalledWith("Contacts"));

  commands.getCoverage.mockResolvedValue({ ...coverage, history: { Complete: { at: 1 } } });
  fire("messageStoreCoverageChanged");
  await waitFor(() => expect(within(indicator).queryByText(/Importing history/)).toBeNull());
  commands.getCoverage.mockResolvedValue(coverage);
  fire("messageStoreReset");
  expect(await within(indicator).findByText("Importing history, 25%")).toBeTruthy();
  expect(commands.getCoverage).toHaveBeenCalledTimes(3);
});

it("asks for Contacts access as the window opens when macOS has never asked", async () => {
  commands.getContactsAccess.mockResolvedValueOnce("NotDetermined").mockResolvedValue("Authorized");
  renderShell();
  await screen.findByRole("region", { name: "Coverage" });
  await waitFor(() => expect(commands.requestContactsAccess).toHaveBeenCalledOnce());
  await waitFor(() => expect(screen.queryByRole("button", { name: "Show names from Contacts" })).toBeNull());
});

it("offers the update an event announces without checking again", async () => {
  commands.installUpdate.mockRejectedValueOnce({ code: "app_shell.update_busy", retryable: true });
  renderShell();
  await screen.findByRole("region", { name: "Coverage" });
  expect(screen.queryByText(/is available/)).toBeNull();
  fire("updateAvailable", { version: "1.2.0", notes: null });
  expect(await screen.findByText("Supermessage 1.2.0 is available.")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Install and Relaunch" }));
  expect(await screen.findByText(/A message is still being sent/)).toBeTruthy();
  fire("updateAvailable", { version: "1.2.0", notes: null });
  await new Promise((done) => setTimeout(done));
  expect(commands.checkForUpdate).toHaveBeenCalledOnce();
  expect(commands.installUpdate).toHaveBeenCalledOnce();
});

it("deletes local data only after the confirmation", async () => {
  commands.deleteLocalData.mockReturnValue(new Promise(() => {}));
  renderShell();
  const settings = await openSettings();
  fireEvent.click(within(settings).getByRole("button", { name: "Delete Local Data…" }));
  const confirm = await screen.findByRole("alertdialog", { name: "Delete local data?" });
  expect(confirm.textContent).toContain("Your messages in Messages and iCloud are not touched.");
  fireEvent.click(within(confirm).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  expect(commands.deleteLocalData).not.toHaveBeenCalled();
  fireEvent.click(within(settings).getByRole("button", { name: "Delete Local Data…" }));
  fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Delete" }));
  await waitFor(() => expect(commands.deleteLocalData).toHaveBeenCalledOnce());
});

it("previews diagnostics and saves them where the user chooses", async () => {
  commands.previewDiagnostics.mockResolvedValue([
    { name: "versions.txt", content: "app: 0.1.0" },
    { name: "status.json", content: "{}" },
  ]);
  commands.saveDiagnostics.mockResolvedValue(null);
  save.mockResolvedValueOnce(null).mockResolvedValueOnce("/Users/me/Desktop/diagnostics.zip");
  renderShell();
  const settings = await openSettings();
  fireEvent.click(within(settings).getByRole("button", { name: "Preview Diagnostics" }));
  expect(await within(settings).findByText("versions.txt")).toBeTruthy();
  expect(within(settings).getByText("status.json")).toBeTruthy();
  fireEvent.click(within(settings).getByRole("button", { name: "Save…" }));
  await waitFor(() => expect(save).toHaveBeenCalledOnce());
  expect(commands.saveDiagnostics).not.toHaveBeenCalled();
  fireEvent.click(within(settings).getByRole("button", { name: "Save…" }));
  expect(await within(settings).findByText("Saved.")).toBeTruthy();
  expect(commands.saveDiagnostics).toHaveBeenCalledWith("/Users/me/Desktop/diagnostics.zip");
});

it("puts every command in the menu bar and runs the one chosen there", async () => {
  renderShell();
  await waitFor(() => expect(commands.setMenu.mock.lastCall![0]).toHaveLength(42));
  const items = commands.setMenu.mock.lastCall![0];
  expect(items).toContainEqual({ id: "search.open", title: "Search Messages (/)" });
  expect(items).toContainEqual({ id: "conversations.unread_filter", title: "Filter by Unread (⌃⌘U)" });
  expect(items).toContainEqual({ id: "conversations.group_info", title: "Show Group Info (⌥⌘I)" });
  expect(items).toContainEqual({ id: "shell.settings", title: "Settings… (⌘,)" });
  fire("menuCommandSelected", "shell.commands");
  expect(await screen.findByRole("dialog", { name: "Commands" })).toBeTruthy();
});

it("chooses the Assistant's model in Settings: a hosted service fills in its URL, the key goes to the Keychain unseen, and a refusal says why", async () => {
  commands.getModel.mockResolvedValue(null);
  commands.setModel.mockRejectedValueOnce({ code: "assistant.invalid_argument", retryable: false }).mockResolvedValue(null);
  renderShell();
  const region = within(await openSettings()).getByRole("region", { name: "Assistant" });
  const url = within(region).getByRole("textbox", { name: "Base URL" }) as HTMLInputElement;
  const name = within(region).getByRole("textbox", { name: "Model" }) as HTMLInputElement;
  const key = within(region).getByLabelText("API key") as HTMLInputElement;
  expect([url.value, name.value, key.type]).toEqual(["", "", "password"]);

  // Only hosted services are offered.
  const services = within(region).getAllByRole("option").map((option) => option.textContent);
  expect(services).toEqual(["OpenAI", "Anthropic", "Google Gemini", "OpenRouter", "Groq", "DeepSeek", "Other"]);
  fireEvent.change(within(region).getByRole("combobox", { name: "Service" }), { target: { value: "OpenAI" } });
  expect(url.value).toBe("https://api.openai.com/v1");
  fireEvent.change(url, { target: { value: "http://localhost:11434/v1" } });
  fireEvent.click(within(region).getByRole("button", { name: "Save" }));
  expect((await within(region).findByRole("alert")).textContent).toContain("HTTPS URL, a model name, and an API key");

  fireEvent.change(within(region).getByRole("combobox", { name: "Service" }), { target: { value: "OpenRouter" } });
  fireEvent.change(name, { target: { value: "anthropic/claude-sonnet-4.5" } });
  fireEvent.change(key, { target: { value: "sk-or-secret" } });
  fireEvent.click(within(region).getByRole("button", { name: "Save" }));
  await waitFor(() => expect(commands.setModel).toHaveBeenLastCalledWith("https://openrouter.ai/api/v1", "anthropic/claude-sonnet-4.5", "sk-or-secret"));
  expect((await within(region).findByRole("status")).textContent).toBe("Saved.");
  // The key is never shown again: the field is empty, and says one is kept.
  expect(key.value).toBe("");
  expect(key.placeholder).toBe("Saved in the Keychain");

  // Saving again without a key keeps the stored one.
  commands.getModel.mockResolvedValue({ base_url: "https://openrouter.ai/api/v1", model: "anthropic/claude-sonnet-4.5", has_key: true });
  fire("assistantModelChanged");
  fireEvent.change(name, { target: { value: "openai/gpt-4.1" } });
  fireEvent.click(within(region).getByRole("button", { name: "Save" }));
  await waitFor(() => expect(commands.setModel).toHaveBeenLastCalledWith("https://openrouter.ai/api/v1", "openai/gpt-4.1", null));
});

it("lists the Assistant before a model is chosen, and leads to Settings to choose one", async () => {
  commands.getModel.mockResolvedValue(null);
  commands.listConversations.mockResolvedValue({ items: [], next: null });
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  renderShell();
  fireEvent.click(await screen.findByRole("option", { name: /^Assistant/ }));
  const log = screen.getByRole("region", { name: "Timeline" });
  expect((await within(log).findByRole("status")).textContent).toContain("Choose a model in Settings");
  fireEvent.click(within(log).getByRole("button", { name: "Settings…" }));
  expect(await screen.findByRole("dialog", { name: "Settings" })).toBeTruthy();
  vi.restoreAllMocks();
});

it("chats with the Assistant from its row: a question, its cited answer with nothing of what it read, stopping, and retrying", async () => {
  const chat = (next: Partial<Chat>) => {
    commands.getChat.mockResolvedValue({ state: "Idle", items: [], older: null, ...next });
    fire("assistantChanged");
  };
  commands.listConversations.mockResolvedValue({ items: [], next: null });
  commands.askAssistant.mockResolvedValue(null);
  // jsdom lays nothing out; a viewport lets the sidebar render its rows.
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  renderShell();
  fireEvent.click(await screen.findByRole("option", { name: /^Assistant/ }));

  // The chat is typed into at once, as a conversation is.
  const pane = await screen.findByRole("region", { name: "Composer" });
  const field = await within(pane).findByRole("textbox", { name: "Message the Assistant" });
  expect(document.activeElement).toBe(field);
  // The field is a conversation's: attach (off, since the Assistant reads text only), the send arrow, and emoji.
  expect(within(pane).getByRole("button", { name: "Attach files" }).hasAttribute("disabled")).toBe(true);
  expect(within(pane).getByRole("button", { name: "Send" }).hasAttribute("disabled")).toBe(true);
  expect(within(pane).getByRole("button", { name: "Emoji" })).toBeTruthy();
  fireEvent.change(field, { target: { value: " When is dinner? " } });
  fireEvent.keyDown(field, { key: "Enter" });
  await waitFor(() => expect(commands.askAssistant).toHaveBeenCalledWith("When is dinner?"));
  expect((field as HTMLTextAreaElement).value).toBe("");

  // While it runs, the answer shows as it is written, and Stop or Escape ends it.
  chat({ state: "Running", items: [{ id: 1, created_at: 0, stale: false, item: { type: "user", text: "When is dinner?" } }] });
  const log = screen.getByRole("region", { name: "Timeline" });
  // Each message is a conversation's bubble: the reader's on their side, the answer being written on the other.
  expect((await within(log).findByText("When is dinner?")).closest("[data-from-me]")).toBeTruthy();
  fire("assistantDelta", "Friday");
  expect((await within(log).findByText("Friday")).closest("[data-bubble]")!.closest("[data-from-me]")).toBeNull();
  fireEvent.click(within(pane).getByRole("button", { name: "Stop" }));
  fireEvent.keyDown(field, { key: "Escape" });
  expect(commands.stopAssistant).toHaveBeenCalledTimes(2);

  chat({ state: { Unfinished: { code: "assistant.offline" } }, items: [{ id: 1, created_at: 0, stale: false, item: { type: "user", text: "When is dinner?" } }] });
  expect((await within(log).findByRole("status")).textContent).toContain("The model could not be reached.");
  commands.retryAssistant.mockResolvedValue(null);
  fireEvent.click(within(log).getByRole("button", { name: "Try Again" }));
  await waitFor(() => expect(commands.retryAssistant).toHaveBeenCalled());
  // ⇧⌘R, which retries a conversation's last unsent message, tries again here.
  fireEvent.keyDown(document.body, { key: "r", code: "KeyR", metaKey: true, shiftKey: true });
  expect(commands.retryAssistant).toHaveBeenCalledTimes(2);

  // The finished turn: the answer with its citation, and nothing of what the assistant read to give it.
  const hit = { message: 42, conversation: 7, conversation_title: "Mika", from: "Mika", sent_at: "2026-11-24T19:02:00-08:00", snippet: "dinner friday 7pm?" };
  chat({
    items: [
      { id: 1, created_at: 0, stale: false, item: { type: "user", text: "When is dinner?" } },
      { id: 2, created_at: 0, stale: false, item: { type: "assistant", text: "", calls: [{ id: "c1", input: { type: "search_messages", query: "dinner", newest_first: true, limit: 5 } }] } },
      { id: 3, created_at: 0, stale: false, item: { type: "results", results: [{ call: "c1", output: { type: "hits", hits: [hit], total: 1 } }] } },
      { id: 4, created_at: 0, stale: false, item: { type: "assistant", text: "Friday at 7pm [m42].", calls: [] } },
    ],
  });
  expect((await within(log).findByText(/Friday at 7pm/)).textContent).toBe("Friday at 7pm ↗.");
  expect(log.textContent).not.toMatch(/Searched|dinner friday 7pm\?/);
  expect(screen.getByRole("option", { name: /^Assistant/ }).textContent).toContain("Friday at 7pm");
  fireEvent.click(within(log).getByRole("button", { name: "Open the message this is from" }));
  expect(getSelection()).toMatchObject({ conversation: 7, focus: 42, assistant: false });

  // ⇧⌘K comes back to the chat from anywhere.
  fireEvent.keyDown(document.body, { key: "k", code: "KeyK", metaKey: true, shiftKey: true });
  expect(getSelection()).toMatchObject({ conversation: null, assistant: true });
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Message the Assistant" })));
  vi.restoreAllMocks();
});

it("lists the Assistant's chat as a conversation: placed by its latest message, moved through with the same keys, and kept by its tab", async () => {
  commands.getChat.mockResolvedValue({
    state: "Idle",
    items: [
      { id: 1, created_at: 2000, stale: false, item: { type: "user", text: "hi" } },
      { id: 2, created_at: 2000, stale: false, item: { type: "assistant", text: "Hello there", calls: [] } },
    ],
    older: null,
  });
  const alex = summary(1, { title: "Alex Kim", last_message_at: 3000 });
  const sam = summary(2, { title: "Sam Lee", last_message_at: 1000 });
  commands.listConversations.mockResolvedValue({ items: [alex, sam], next: null });
  commands.getConversation.mockImplementation(async (id: number) => (id === 1 ? alex : sam));
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  selectConversation(1);
  renderShell();
  const order = () => screen.getAllByRole("option").map((option) => /Alex Kim|Assistant|Sam Lee/.exec(option.textContent!)![0]);
  await waitFor(() => expect(order()).toEqual(["Alex Kim", "Assistant", "Sam Lee"]));
  const row = () => screen.getByRole("option", { name: /^Assistant/ });
  const field = () => screen.getByRole("textbox", { name: "Message the Assistant" });

  // ⌥↓ and ⌥↑ pass through it in the list's order, and its header is a conversation's.
  fireEvent.keyDown(document.body, { key: "ArrowDown", altKey: true });
  expect(getSelection()).toMatchObject({ conversation: null, assistant: true });
  expect(row().getAttribute("aria-selected")).toBe("true");
  expect(screen.getByRole("heading", { name: "Assistant" })).toBeTruthy();
  fireEvent.keyDown(document.body, { key: "ArrowDown", altKey: true });
  expect(getSelection()).toMatchObject({ conversation: 2, assistant: false });
  fireEvent.keyDown(document.body, { key: "ArrowUp", altKey: true });
  expect(getSelection().assistant).toBe(true);

  // Return on its row goes to its message field, and Escape or ← there comes back to the row.
  act(() => row().focus());
  expect(document.activeElement).not.toBe(field());
  fireEvent.keyDown(row(), { key: "Enter" });
  expect(document.activeElement).toBe(field());
  fireEvent.keyDown(field(), { key: "Escape" });
  expect(document.activeElement).toBe(row());
  fireEvent.keyDown(row(), { key: "ArrowRight" });
  fireEvent.keyDown(field(), { key: "ArrowLeft" });
  expect(document.activeElement).toBe(row());

  // ↑ in the field selects the newest message; ↑ and ↓ move over the messages, ↓ past the newest and Escape go back to the field, and ← to the row.
  fireEvent.keyDown(row(), { key: "Enter" });
  fireEvent.keyDown(field(), { key: "ArrowUp" });
  expect(document.activeElement!.textContent).toBe("Hello there");
  fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
  expect(document.activeElement!.textContent).toBe("hi");
  fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
  fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
  expect(document.activeElement).toBe(field());
  fireEvent.keyDown(field(), { key: "ArrowUp" });
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  expect(document.activeElement).toBe(field());
  fireEvent.keyDown(field(), { key: "ArrowUp" });
  fireEvent.keyDown(document.activeElement!, { key: "ArrowLeft" });
  expect(document.activeElement).toBe(row());

  // What was typed stays while another conversation is shown.
  fireEvent.change(field(), { target: { value: "half a question" } });
  fireEvent.keyDown(document.body, { key: "ArrowUp", altKey: true });
  expect(getSelection().conversation).toBe(1);
  fireEvent.keyDown(document.body, { key: "ArrowDown", altKey: true });
  expect((field() as HTMLTextAreaElement).value).toBe("half a question");
  fireEvent.change(field(), { target: { value: "" } });

  // A tab keeps the chat: another tab shows a conversation, and coming back shows the chat again under its name.
  fireEvent.keyDown(document.body, { key: "t", code: "KeyT", metaKey: true });
  expect(getSelection()).toMatchObject({ conversation: 1, assistant: false, tab: 1 });
  expect(within(screen.getByRole("group", { name: "Tabs" })).getByRole("button", { name: "Assistant" })).toBeTruthy();
  fireEvent.keyDown(document.body, { key: "Tab", code: "Tab", ctrlKey: true });
  expect(getSelection()).toMatchObject({ conversation: null, assistant: true, tab: 0 });
  fireEvent.keyDown(document.body, { key: "Tab", code: "Tab", ctrlKey: true });
  fireEvent.keyDown(document.body, { key: "w", code: "KeyW", metaKey: true });
  expect(getSelection()).toMatchObject({ assistant: true, tabs: ["assistant"] });

  // A newer message in a conversation moves that conversation above the chat, as above any other.
  commands.listConversations.mockResolvedValue({ items: [{ ...sam, last_message_at: 5000 }, alex], next: null });
  fire("messageStoreChanged", { conversations: [2] });
  await waitFor(() => expect(order()).toEqual(["Sam Lee", "Alex Kim", "Assistant"]));
  vi.restoreAllMocks();
  commands.getConversation.mockReset();
});
