import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterAll, afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { Providers, queryClient } from "../../../app/providers";
import { dispatchKeydown, setKeyboardOverrides } from "../../shell/registry";
import { registerConversationCommands } from "../commands";
import { formatListTime } from "../format";
import { getSelection, selectConversation, showUnreadOnly } from "../selection";
import { summary } from "../testing";
import { Sidebar } from "./Sidebar";

const { commands, callbacks } = vi.hoisted(() => ({
  commands: { listConversations: vi.fn(), getConversation: vi.fn(), pinConversation: vi.fn(), unpinConversation: vi.fn() },
  callbacks: new Map<string, Set<(event: { payload: unknown }) => void>>(),
}));
vi.mock("../../../bindings", () => ({
  commands,
  events: new Proxy({}, { get: (_, name) => ({ listen: async (callback: (event: { payload: unknown }) => void) => {
    const handlers = callbacks.get(String(name)) ?? new Set();
    handlers.add(callback);
    callbacks.set(String(name), handlers);
    return () => handlers.delete(callback);
  } }) }),
}));

const conversations = [
  summary(3, { title: "Book club", pinned: true, is_group: true }),
  summary(1, { title: "Alex Kim", services: ["IMessage", "Sms"] }),
  summary(2, { title: "+15555550102", preview: null }),
];

let unregister: () => void;
beforeAll(() => {
  // jsdom lays nothing out; a 600 px viewport lets the virtualizer render rows.
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, value: 600 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, value: 280 });
  unregister = registerConversationCommands();
  document.addEventListener("keydown", dispatchKeydown);
});
afterAll(() => {
  unregister();
  document.removeEventListener("keydown", dispatchKeydown);
});
afterEach(() => {
  cleanup();
  queryClient.clear();
  showUnreadOnly(false);
});

beforeEach(() => {
  // Reset through the production event handlers so every test starts with the real empty selection.
  callbacks.get("messageStoreReset")?.forEach((callback) => callback({ payload: null }));
});

const selected = () => screen.getAllByRole("option").find((option) => option.getAttribute("aria-selected") === "true")?.textContent;

it("selects the first loaded conversation without preview setup or contact names", async () => {
  const items = [summary(41, { title: "+15555550141", members: [{ participant: 41, name: null, address: "+15555550141" }] })];
  commands.listConversations.mockResolvedValue({ items, next: null });
  render(<Providers><Sidebar /></Providers>);
  await waitFor(() => expect(getSelection().conversation).toBe(41));
  expect(selected()).toContain("+1 (555) 555-0141");
  expect(screen.queryByRole("group", { name: "Pinned conversations" })).toBeNull();
});

it("does not replace a conversation chosen while the first page is loading", async () => {
  let respond!: (page: unknown) => void;
  commands.listConversations.mockReturnValue(new Promise((resolve) => (respond = resolve)));
  render(<Providers><Sidebar /></Providers>);
  act(() => selectConversation(2));
  await act(async () => respond({ items: conversations, next: null }));
  await screen.findAllByRole("option");
  expect(getSelection().conversation).toBe(2);
  expect(selected()).toContain("+1 (555) 555-0102");
});

it("keeps an empty conversation list unselected", async () => {
  commands.listConversations.mockResolvedValue({ items: [], next: null });
  render(<Providers><Sidebar /></Providers>);
  await waitFor(() => expect(queryClient.getQueryState(["conversations", "list_conversations", "all"])?.status).toBe("success"));
  expect(getSelection().conversation).toBeNull();
});

it("waits for the new generation after a store reset instead of selecting a stale row", async () => {
  commands.listConversations.mockResolvedValue({ items: [summary(41)], next: null });
  render(<Providers><Sidebar /></Providers>);
  await waitFor(() => expect(getSelection().conversation).toBe(41));
  let respond!: (page: unknown) => void;
  commands.listConversations.mockReturnValue(new Promise((resolve) => (respond = resolve)));
  act(() => callbacks.get("messageStoreReset")?.forEach((callback) => callback({ payload: null })));
  await waitFor(() => expect(getSelection().conversation).toBeNull());
  await act(async () => respond({ items: [summary(42)], next: null }));
  await waitFor(() => expect(getSelection().conversation).toBe(42));
});

it("lists conversations in the store's order with a pin mark, the latest message's time, and its preview, then pages on", async () => {
  commands.listConversations
    .mockResolvedValueOnce({ items: conversations, next: { pinned: false, sort_at: 900, id: 2 } })
    // Its latest activity is a tapback from someone who is no contact, named by their number.
    .mockResolvedValueOnce({ items: [summary(4, { preview: "+15555550104 loved “ok”" })], next: null });
  render(
    <Providers>
      <Sidebar />
    </Providers>,
  );
  await waitFor(() => expect(screen.getAllByRole("option")).toHaveLength(4));
  const time = formatListTime(1000);
  // What a row says, without its decorative picture.
  const said = (option: HTMLElement) => {
    const row = option.cloneNode(true) as Element;
    row.querySelectorAll('[aria-hidden="true"]').forEach((element) => element.remove());
    return row.textContent;
  };
  expect(screen.getAllByRole("option").map(said)).toEqual([
    `Book club${time}preview 3`,
    `Alex Kim${time}preview 1`,
    `+1 (555) 555-0102${time}`,
    `Conversation 4${time}+1 (555) 555-0104 loved “ok”`,
  ]);
  expect(within(screen.getAllByRole("option")[0]!).getByRole("img", { name: "Pinned" })).toBeTruthy();
  expect(screen.queryAllByRole("img", { name: "Pinned" })).toHaveLength(1);
  expect(commands.listConversations.mock.calls).toEqual([
    [null, 100, "All"],
    [{ pinned: false, sort_at: 900, id: 2 }, 100, "All"],
  ]);
});

it("moves the selection with the arrow keys and with ⌥↓ and ⌥↑", async () => {
  commands.listConversations.mockResolvedValue({ items: conversations, next: null });
  render(
    <Providers>
      <Sidebar />
    </Providers>,
  );
  const [first] = await screen.findAllByRole("option");
  await waitFor(() => expect(selected()).toContain("Book club"));
  fireEvent.keyDown(document.body, { key: "ArrowDown", code: "ArrowDown", altKey: true });
  expect(selected()).toContain("Alex Kim");
  fireEvent.keyDown(document.body, { key: "ArrowUp", code: "ArrowUp", altKey: true });
  expect(selected()).toContain("Book club");

  first!.focus();
  fireEvent.keyDown(first!, { key: "ArrowDown" });
  expect(selected()).toContain("Alex Kim");
  expect(screen.getByRole("listbox", { name: "Conversations" })).toBeTruthy();
});

const many = Array.from({ length: 40 }, (_, index) => summary(index + 1, { title: `Person ${index + 1}` }));

it("reaches rows that are not mounted: End and ⌥↓ select them and ⌥↓ scrolls them into view", async () => {
  commands.listConversations.mockResolvedValue({ items: many, next: null });
  render(
    <Providers>
      <Sidebar />
    </Providers>,
  );
  const [first] = await screen.findAllByRole("option");
  expect(screen.getAllByRole("option").length).toBeLessThan(40);
  first!.focus();
  fireEvent.keyDown(first!, { key: "End" });
  expect(getSelection().conversation).toBe(40);

  fireEvent.keyDown(document.body, { key: "ArrowUp", code: "ArrowUp", altKey: true });
  expect(getSelection().conversation).toBe(39);
  const list = screen.getByRole("listbox");
  for (let step = 0; step < 24; step++) fireEvent.keyDown(document.body, { key: "ArrowUp", code: "ArrowUp", altKey: true });
  expect(getSelection().conversation).toBe(15);
  // Moving up, each row is scrolled to the top of the viewport: row 15 starts at 14 × 58 px.
  await waitFor(() => expect(list.scrollTop).toBe(14 * 58));
});

it("opens a pinned shortcut through the same selection used by the conversation list", async () => {
  commands.listConversations.mockResolvedValue({ items: conversations, next: null });
  render(<Providers><Sidebar /></Providers>);
  const pin = await screen.findByRole("button", { name: "Open pinned conversation Book club" });
  fireEvent.click(pin);
  expect(getSelection().conversation).toBe(3);
  await waitFor(() => expect(selected()).toContain("Book club"));
  expect(pin.getAttribute("aria-pressed")).toBe("true");
});

it("marks only conversations with unread messages", async () => {
  commands.listConversations.mockResolvedValue({ items: [summary(1, { title: "Alex Kim", unread: true }), summary(2, { title: "Sam" })], next: null });
  render(<Providers><Sidebar /></Providers>);
  const [alex, sam] = await screen.findAllByRole("option");
  expect(within(alex!).queryByRole("img", { name: "Unread" })).not.toBeNull();
  expect(within(sam!).queryByRole("img", { name: "Unread" })).toBeNull();
});

/** The store's answer to `listConversations` over `items`: under the unread filter, the unread ones and the one kept, in order. */
function listing(items: ReturnType<typeof summary>[]) {
  return async (_after: unknown, _limit: number, filter: "All" | { Unread: { keep: number | null } }) => ({
    items: filter === "All" ? items : items.filter(({ id, unread }) => unread || id === filter.Unread.keep),
    next: null,
  });
}

it("shows the effective unread filter shortcut on hover", async () => {
  commands.listConversations.mockResolvedValue({ items: [], next: null });
  render(<Providers><Sidebar /></Providers>);
  const filter = screen.getByRole("button", { name: "Show only unread conversations" });
  expect(screen.queryByRole("tooltip")).toBeNull();
  fireEvent.pointerMove(document.body, { pointerType: "mouse" });
  fireEvent.pointerEnter(filter, { pointerType: "mouse" });
  expect((await screen.findByRole("tooltip")).textContent).toBe("Show only unread conversations (⌃⌘U)");
  try {
    act(() => setKeyboardOverrides({ "conversations.unread_filter": "mod+shift+u" }));
    act(() => showUnreadOnly(true));
    expect(screen.getByRole("tooltip").textContent).toBe("Show all conversations (⇧⌘U)");
    fireEvent.pointerLeave(filter, { pointerType: "mouse" });
    expect(screen.queryByRole("tooltip")).toBeNull();
  } finally {
    act(() => setKeyboardOverrides({}));
  }
});

it("lists only unread conversations and the one shown on the filter or ⌃⌘U, as Messages' Unread filter, until it is turned off", async () => {
  let items = [summary(3, { title: "Book club", pinned: true }), summary(1, { title: "Alex Kim", unread: true }), summary(2, { title: "Sam" }), summary(4, { title: "Jo", unread: true })];
  commands.listConversations.mockImplementation((after, limit, filter) => listing(items)(after, limit, filter));
  render(<Providers><Sidebar /></Providers>);
  // Each row's name: its text less its decorative picture, up to the time.
  const titles = () =>
    screen.getAllByRole("option").map((option) => {
      const row = option.cloneNode(true) as Element;
      row.querySelectorAll('[aria-hidden="true"]').forEach((element) => element.remove());
      return row.textContent?.replace(/\d.*$/, "");
    });
  await waitFor(() => expect(selected()).toContain("Book club"));
  const filter = screen.getByRole("button", { name: "Show only unread conversations" });
  expect(filter.getAttribute("aria-pressed")).toBe("false");

  fireEvent.click(filter);
  expect(filter.getAttribute("aria-pressed")).toBe("true");
  expect(commands.listConversations).toHaveBeenLastCalledWith(null, 100, { Unread: { keep: 3 } });
  // The conversation shown stays listed, read as it is, so the selection stays where it was.
  await waitFor(() => expect(titles()).toHaveLength(3));
  expect(titles()).toEqual(["Book club", "Alex Kim", "Jo"]);
  expect(screen.queryByRole("group", { name: "Pinned conversations" })?.textContent).toContain("Book club");

  // Another shown takes its place: the one read before goes, and the one now shown stays once read.
  fireEvent.click(screen.getAllByRole("option")[1]!);
  await waitFor(() => expect(titles()).toHaveLength(2));
  expect(commands.listConversations).toHaveBeenLastCalledWith(null, 100, { Unread: { keep: 1 } });
  items = items.map((item) => (item.id === 1 ? { ...item, unread: false } : item));
  act(() => callbacks.get("messageStoreChanged")?.forEach((callback) => callback({ payload: { conversations: [1] } })));
  await waitFor(() => expect(within(screen.getAllByRole("option")[0]!).queryByRole("img", { name: "Unread" })).toBeNull());
  expect(commands.listConversations).toHaveBeenLastCalledWith(null, 100, { Unread: { keep: 1 } });
  expect(selected()).toContain("Alex Kim");
  expect(titles()).toEqual(["Alex Kim", "Jo"]);

  // ⌥↓ moves over the filtered list.
  fireEvent.keyDown(document.body, { key: "ArrowDown", code: "ArrowDown", altKey: true });
  expect(getSelection().conversation).toBe(4);

  fireEvent.keyDown(document.body, { key: "u", code: "KeyU", metaKey: true, ctrlKey: true });
  await waitFor(() => expect(titles()).toHaveLength(4));
  expect(filter.getAttribute("aria-pressed")).toBe("false");
  expect(selected()).toContain("Jo");
});

/** The "Person n" a row of `many` names, less its initials (AK, Alex Kim's picture) and the time after it. */
const personOf = (text: string | null | undefined) => text?.split(formatListTime(1000))[0]?.replace(/^AK/, "");

it("keeps the selected row where it is drawn when the unread filter turns on or off, and a list shown again where it was left", async () => {
  // Ten unread conversations, then thirty read ones; the reader is in the 30th, its top 200 px down the list.
  const items = many.map((item) => ({ ...item, unread: item.id <= 10 }));
  commands.listConversations.mockImplementation(listing(items));
  render(<Providers><Sidebar /></Providers>);
  await screen.findAllByRole("option");
  act(() => selectConversation(30));
  const list = screen.getByRole("listbox");
  await waitFor(() => expect(list.scrollTop).toBe(30 * 58 - 600), { timeout: 1000 });
  list.scrollTop = 29 * 58 - 200;
  fireEvent.scroll(list);
  const press = () => fireEvent.keyDown(document.body, { key: "u", code: "KeyU", metaKey: true, ctrlKey: true });
  const order = () => screen.getAllByRole("option").map((option) => personOf(option.textContent));
  const offset = () => order().indexOf(personOf(selected())) * 58 - list.scrollTop;

  // Drawn in the unread list at the slot as far down as it was (the 5th), and scrolled by what is left of a row: still 200 px down.
  press();
  await waitFor(() => expect(order()).toHaveLength(11));
  expect(order().slice(3, 6)).toEqual(["Person 4", "Person 30", "Person 5"]);
  await waitFor(() => expect(list.scrollTop).toBe(4 * 58 - 200));
  expect(offset()).toBe(200);
  // ⌥↓ moves in the order drawn.
  fireEvent.keyDown(document.body, { key: "ArrowDown", code: "ArrowDown", altKey: true });
  expect(getSelection().conversation).toBe(5);
  fireEvent.keyDown(document.body, { key: "ArrowUp", code: "ArrowUp", altKey: true });
  expect(getSelection().conversation).toBe(4);
  fireEvent.keyDown(document.body, { key: "ArrowDown", code: "ArrowDown", altKey: true });
  // Person 30 is gone once Person 5 is selected; back on Person 30 by search, say, with the filter off.
  act(() => selectConversation(30));
  await waitFor(() => expect(order()).toContain("Person 30"));

  // Every conversation again, with the same row selected as when that list was left: where it was left.
  press();
  await waitFor(() => expect(order().length).toBeGreaterThan(11));
  await waitFor(() => expect(list.scrollTop).toBe(29 * 58 - 200));
});

it("draws the selected row last in an unread list too short to reach where it was", async () => {
  const items = many.map((item) => ({ ...item, unread: item.id <= 2 }));
  commands.listConversations.mockImplementation(listing(items));
  render(<Providers><Sidebar /></Providers>);
  await screen.findAllByRole("option");
  act(() => selectConversation(8));
  await waitFor(() => expect(selected()).toContain("Person 8"));
  fireEvent.keyDown(document.body, { key: "u", code: "KeyU", metaKey: true, ctrlKey: true });
  await waitFor(() => expect(screen.getAllByRole("option")).toHaveLength(3));
  expect(screen.getAllByRole("option").map((option) => personOf(option.textContent))).toEqual(["Person 1", "Person 2", "Person 8"]);
  expect(screen.getByRole("listbox").scrollTop).toBe(0);
});

it("says so when nothing is unread", async () => {
  commands.listConversations.mockImplementation(listing([summary(1, { title: "Alex Kim" })]));
  render(<Providers><Sidebar /></Providers>);
  await waitFor(() => expect(getSelection().conversation).toBe(1));
  expect(screen.queryByRole("status")).toBeNull();
  fireEvent.keyDown(document.body, { key: "u", code: "KeyU", metaKey: true, ctrlKey: true });
  // The conversation shown is still listed, so the list is not empty yet.
  await waitFor(() => expect(commands.listConversations).toHaveBeenLastCalledWith(null, 100, { Unread: { keep: 1 } }));
  expect(screen.queryByRole("status")).toBeNull();
  act(() => callbacks.get("messageStoreReset")?.forEach((callback) => callback({ payload: null })));
  const empty = await screen.findByRole("status");
  expect(empty.textContent).toBe("No Unread MessagesMessages that are unread will appear here.");
  expect(screen.queryAllByRole("option")).toHaveLength(0);
});

it("stops loading pages after a failure until the reader retries", async () => {
  commands.listConversations
    .mockResolvedValueOnce({ items: conversations, next: { pinned: false, sort_at: 900, id: 2 } })
    .mockRejectedValueOnce({ code: "message_store.db", retryable: false })
    .mockResolvedValue({ items: conversations, next: null });
  render(
    <Providers>
      <Sidebar />
    </Providers>,
  );
  const retry = await screen.findByRole("button", { name: "Retry" });
  await new Promise((done) => setTimeout(done, 50));
  expect(commands.listConversations).toHaveBeenCalledTimes(2);
  fireEvent.click(retry);
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(commands.listConversations.mock.calls.length).toBeGreaterThan(2);
});

it("takes focus when the window opens or becomes active with nothing focused, so ↑ and ↓ move from the selected row", async () => {
  let respond!: (page: unknown) => void;
  commands.listConversations.mockReturnValue(new Promise((resolve) => (respond = resolve)));
  render(
    <Providers>
      <Sidebar />
    </Providers>,
  );
  expect(document.activeElement).toBe(document.body);
  respond({ items: conversations, next: null });
  await waitFor(() => expect(document.activeElement?.textContent).toContain("Book club"));
  // The first ↓ after launch already moves.
  fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
  expect(selected()).toContain("Alex Kim");

  // Focus leaves, and ⌥↓ moves the selection from outside the list.
  (document.activeElement as HTMLElement).blur();
  fireEvent.keyDown(document.body, { key: "ArrowDown", code: "ArrowDown", altKey: true });
  expect(selected()).toContain("+1 (555) 555-0102");
  fireEvent.focus(window);
  expect(document.activeElement?.textContent).toContain("+1 (555) 555-0102");
  fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
  expect(selected()).toContain("Alex Kim");
});
