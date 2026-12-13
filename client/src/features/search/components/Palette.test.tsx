import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterAll, afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { Providers, queryClient } from "../../../app/providers";
import type { EventCallback } from "@tauri-apps/api/event";
import type { ParsedQuery, SearchHit_Serialize as SearchHit, SearchPage_Serialize as SearchPage } from "../../../bindings";
import { getSelection, selectConversation } from "../../conversations/selection";
import { message, summary } from "../../conversations/testing";
import { dispatchKeydown } from "../../shell/registry";
import { Palette } from "./Palette";

const { commands, events, fire } = vi.hoisted(() => {
  const callbacks = new Map<string, EventCallback<unknown>>();
  // One object per event, as in bindings.ts, so every handler registered for it is called.
  const cache: Record<string, unknown> = {};
  const events = new Proxy(cache, {
    get: (_, name: string) =>
      (cache[name] ??= {
        listen: async (callback: EventCallback<unknown>) => {
          callbacks.set(name, callback);
          return () => {};
        },
      }),
  });
  const fire = (name: string, payload: unknown = null) => callbacks.get(name)?.({ event: name, id: 0, payload });
  return {
    events,
    fire,
    commands: {
      parseQuery: vi.fn(),
      search: vi.fn(),
      searchPage: vi.fn(),
      suggestTerms: vi.fn(),
      searchConversations: vi.fn(),
      listSavedSearches: vi.fn(),
      saveSearch: vi.fn(),
      deleteSavedSearch: vi.fn(),
      messageContext: vi.fn(),
      getConversation: vi.fn(),
    },
  };
});
vi.mock("../../../bindings", () => ({ commands, events }));

const clean: ParsedQuery = { chips: [], problems: [] };
const hit = (id: number, extra: Partial<SearchHit> = {}): SearchHit => ({
  kind: "MessageText",
  message: id,
  conversation: 1,
  conversation_title: "Book club",
  sender: "Alex Kim",
  from_me: false,
  sent_at: Date.UTC(2026, 0, 2, 12),
  matched: "Body",
  snippet: { text: `hit ${id}`, highlights: [] },
  url: null,
  recently_deleted: false,
  ...extra,
});
const page = (hits: SearchHit[], next: number | null, extra: Partial<SearchPage> = {}): SearchPage => ({
  session: "s1",
  total: 3,
  offset: 0,
  next,
  hits,
  ...extra,
});

beforeAll(() => {
  // jsdom lays nothing out; a viewport lets the virtualizer render rows.
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, value: 600 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, value: 480 });
  document.addEventListener("keydown", dispatchKeydown);
});
afterAll(() => document.removeEventListener("keydown", dispatchKeydown));
beforeEach(() => {
  commands.parseQuery.mockResolvedValue(clean);
  commands.suggestTerms.mockResolvedValue([]);
  commands.searchConversations.mockResolvedValue([]);
  commands.listSavedSearches.mockResolvedValue([]);
  commands.getConversation.mockImplementation(async (id: number) => summary(id));
  commands.messageContext.mockImplementation(async (id: number) => ({ conversation: summary(1, { title: "Book club" }), messages: [message(id)], focus: id }));
});
afterEach(() => {
  cleanup();
  queryClient.clear();
  vi.clearAllMocks();
});

function renderPalette() {
  render(
    <Providers>
      <textarea aria-label="Draft" defaultValue="half-written reply" />
      <button>Conversation</button>
      <div data-region="palette" hidden>
        <Palette />
      </div>
    </Providers>,
  );
}

async function openPalette() {
  fireEvent.keyDown(document.body, { key: "/", code: "Slash" });
  return screen.findByRole("textbox", { name: "Search messages" });
}

async function type(text: string) {
  const input = await openPalette();
  fireEvent.change(input, { target: { value: text } });
  return input;
}

it("opens on / over the draft and Escape closes it, restoring focus and the draft", async () => {
  renderPalette();
  const draft = screen.getByRole("textbox", { name: "Draft" });
  draft.focus();
  // A / typed into a text field is text, not a shortcut: the key press is not prevented.
  expect(fireEvent.keyDown(draft, { key: "/", code: "Slash" })).toBe(true);
  expect(screen.queryByRole("dialog")).toBeNull();
  const row = screen.getByRole("button", { name: "Conversation" });
  row.focus();
  fireEvent.keyDown(row, { key: "/", code: "Slash" });
  const input = await screen.findByRole("textbox", { name: "Search messages" });
  await waitFor(() => expect(document.activeElement).toBe(input));
  // The overlay renders at the top of the document, outside the layout's hidden slot, so it shows.
  expect(screen.getByRole("dialog").closest("[hidden]")).toBeNull();
  fireEvent.keyDown(input, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(row));
  expect((draft as HTMLTextAreaElement).value).toBe("half-written reply");
});

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));
const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;

it("parses 50 ms after typing stops, then searches the clean query", async () => {
  commands.search.mockResolvedValue(page([hit(1)], null, { total: 1 }));
  const parsedAt: number[] = [];
  commands.parseQuery.mockImplementation(async () => (parsedAt.push(Date.now()), clean));
  renderPalette();
  const input = await openPalette();
  let typedAt = 0;
  for (const text of ["h", "he", "hel", "hello"]) {
    fireEvent.change(input, { target: { value: text } });
    typedAt = Date.now();
    await sleep(30);
  }
  await waitFor(() => expect(commands.search).toHaveBeenCalledWith({ text: "hello", resolved: [], sort: "Relevance", time_zone: zone }));
  expect(commands.parseQuery.mock.calls).toEqual([["hello", [], zone]]);
  expect(parsedAt[0]! - typedAt).toBeGreaterThanOrEqual(49);
  expect(await screen.findByText("1 result")).toBeTruthy();
});

/** A key's full press: React Aria acts on Enter at key up. */
function press(target: Element, key: string) {
  fireEvent.keyDown(target, { key });
  fireEvent.keyUp(target, { key });
}

const options = () => screen.queryAllByRole("option").map((option) => option.textContent);

it("shows filter chips and problems, cutting spans by UTF-16 offsets, and does not search", async () => {
  const text = `😀 foo:bar from: in:"Zed Q" has:link`;
  // "😀" is two UTF-16 code units, so "foo:bar" spans 3..10 and "from:" 11..16.
  commands.parseQuery.mockResolvedValue({
    chips: [{ token: 4, label: "Has a link" }],
    problems: [{ Invalid: { start: 3, end: 10, reason: "UnknownFilter" } }, { Incomplete: { start: 11, end: 16 } }, { NoMatch: { token: 3 } }],
  });
  renderPalette();
  await type(text);
  const problems = await screen.findByRole("list", { name: "Problems" });
  expect(
    within(problems)
      .getAllByRole("listitem")
      .map((item) => item.textContent),
  ).toEqual(["foo:bar is not a filter", "from: needs a value", `Nothing matches “in:"Zed Q"”`]);
  expect([...problems.querySelectorAll("mark")].map((mark) => mark.textContent)).toEqual(["foo:bar", "from:"]);
  expect(within(screen.getByRole("list", { name: "Filters" })).getByRole("listitem").textContent).toBe("Has a link");
  expect(commands.search).not.toHaveBeenCalled();
  // With no result list to forward keys to, ⌘S still reaches the palette's commands.
  fireEvent.keyDown(screen.getByRole("textbox", { name: "Search messages" }), { key: "s", code: "KeyS", metaKey: true });
  expect(await screen.findByRole("textbox", { name: "Save search as" })).toBeTruthy();
});

const li = { Participant: 3 };
/** `from:alex` at token 1 is ambiguous until resolved. */
const parseAmbiguous = () =>
  commands.parseQuery.mockImplementation(async (_text: string, resolved: unknown[]) =>
    resolved.length
      ? { chips: [{ token: 1, label: "From Alex Li" }], problems: [] }
      : {
          chips: [],
          problems: [
            {
              Ambiguous: {
                token: 1,
                candidates: [
                  { target: { Participant: 2 }, label: "Alex Kim", detail: "+15555550101" },
                  { target: li, label: "Alex Li", detail: "alex@example.com" },
                ],
              },
            },
          ],
        },
  );

it("searches the selected conversation on ⌘F, its in: filter pinned to it, and keeps the pin while typing", async () => {
  commands.getConversation.mockResolvedValue(summary(5, { title: 'The "Book" club' }));
  commands.search.mockResolvedValue(page([hit(1)], null, { total: 1 }));
  selectConversation(5);
  renderPalette();
  const findKey = () => fireEvent.keyDown(document.body, { key: "f", code: "KeyF", metaKey: true });
  // ⌘F does nothing until the selected conversation has loaded.
  await waitFor(() => expect(findKey()).toBe(false));
  const input = await screen.findByRole<HTMLInputElement>("textbox", { name: "Search messages" });
  expect(input.value).toBe('in:"The " ');
  const resolved = [{ token: 0, target: { Conversation: 5 } }];
  await waitFor(() => expect(commands.search).toHaveBeenCalledWith({ text: 'in:"The " ', resolved, sort: "Relevance", time_zone: zone }));
  fireEvent.change(input, { target: { value: 'in:"The " dinner' } });
  await waitFor(() => expect(commands.search).toHaveBeenLastCalledWith({ text: 'in:"The " dinner', resolved, sort: "Relevance", time_zone: zone }));
});

it("resolves an ambiguous filter with the picked candidate, and drops the pick when the token changes", async () => {
  parseAmbiguous();
  commands.search.mockResolvedValue(page([], null, { total: 0 }));
  renderPalette();
  const input = await type("hi from:alex");
  const picker = await screen.findByRole("group", { name: "Which “from:alex”?" });
  fireEvent.click(within(picker).getByRole("button", { name: /Alex Li/ }));
  await waitFor(() =>
    expect(commands.search).toHaveBeenCalledWith({ text: "hi from:alex", resolved: [{ token: 1, target: li }], sort: "Relevance", time_zone: zone }),
  );
  expect(commands.parseQuery).toHaveBeenLastCalledWith("hi from:alex", [{ token: 1, target: li }], zone);
  expect(await screen.findByText("From Alex Li")).toBeTruthy();

  fireEvent.change(input, { target: { value: "hi from:alexa" } });
  await waitFor(() => expect(commands.parseQuery).toHaveBeenLastCalledWith("hi from:alexa", [], zone));
  // Restoring the old text does not bring the pick back.
  fireEvent.change(input, { target: { value: "hi from:alex" } });
  expect(await screen.findByRole("group", { name: "Which “from:alex”?" })).toBeTruthy();
  expect(screen.queryByText("From Alex Li")).toBeNull();
});

it("renders each hit with its sender, conversation, time, matched field, and UTF-16 snippet highlights", async () => {
  const snippet = {
    text: "café 😀 naïve café",
    highlights: [
      [0, 4],
      [8, 13],
      [14, 18],
    ] as [number, number][],
  };
  commands.search.mockResolvedValue(
    page([hit(1, { snippet }), hit(2, { sender: null, from_me: true, matched: "LinkTitle", recently_deleted: true })], null, { total: 2 }),
  );
  renderPalette();
  await type("cafe");
  const [first, second] = await screen.findAllByRole("option");
  expect([...first!.querySelectorAll("mark")].map((mark) => mark.textContent)).toEqual(["café", "naïve", "café"]);
  expect(first!.textContent).toContain("Alex KimBook club");
  expect(first!.textContent).toContain("Message");
  expect(first!.querySelector("time")?.getAttribute("datetime")).toBe("2026-01-02T12:00:00.000Z");
  expect(second!.textContent).toMatch(/^YouBook club.*hit 2Link titleRecently deleted in Messages$/);
  expect(screen.getByText("2 results")).toBeTruthy();
});

it("pages with searchPage(session, next) until next is null, following an empty page", async () => {
  commands.search.mockResolvedValue(page([hit(1), hit(2)], 2, { total: 5 }));
  commands.searchPage.mockImplementation(async (_session: string, offset: number) =>
    offset === 2 ? page([], 4, { total: 5, offset: 2 }) : page([hit(5)], null, { total: 5, offset: 4 }),
  );
  renderPalette();
  await type("hit");
  await waitFor(() => expect(options()).toEqual(["hit 1", "hit 2", "hit 5"].map((text) => expect.stringContaining(text))));
  expect(commands.searchPage.mock.calls).toEqual([
    ["s1", 2],
    ["s1", 4],
  ]);
  expect(screen.getByText("5 results")).toBeTruthy();
});

it("runs the search again when its session has expired", async () => {
  commands.search.mockResolvedValueOnce(page([hit(1)], 1, { total: 2 })).mockResolvedValueOnce(page([hit(1)], 1, { total: 2, session: "s2" }));
  commands.searchPage.mockImplementation(async (session: string) => {
    if (session === "s1") throw { code: "search.session_expired", retryable: false };
    return page([hit(2)], null, { total: 2, offset: 1, session });
  });
  renderPalette();
  await type("hit");
  await waitFor(() => expect(options()).toHaveLength(2));
  expect(commands.search).toHaveBeenCalledTimes(2);
  expect(commands.searchPage.mock.calls).toEqual([
    ["s1", 1],
    ["s2", 1],
  ]);
  expect(screen.queryByRole("alert")).toBeNull();
});

it("shows other search failures accessibly", async () => {
  commands.search.mockRejectedValue({ code: "search.db", retryable: false });
  renderPalette();
  await type("hit");
  expect((await screen.findByRole("alert")).textContent).toContain("search.db");
});

it("shows typo suggestions in their own group, never among the results", async () => {
  commands.search.mockResolvedValue(page([hit(1)], null, { total: 1 }));
  commands.suggestTerms.mockResolvedValue([{ term: "helo", replacement: "hello" }]);
  renderPalette();
  const input = await type("helo world");
  const group = await screen.findByRole("group", { name: "Did you mean" });
  expect(options()).toEqual([expect.stringContaining("hit 1")]);
  expect(commands.suggestTerms).toHaveBeenCalledWith("helo world");
  // Typed after the suggestion was computed, and kept: the replacement applies to the latest text.
  fireEvent.change(input, { target: { value: "helo world again" } });
  fireEvent.click(within(group).getByRole("button", { name: "hello" }));
  expect((input as HTMLInputElement).value).toBe("hello world again");
});

it("cycles the sort with ⌘⇧S", async () => {
  commands.search.mockResolvedValue(page([hit(1)], null, { total: 1 }));
  renderPalette();
  const input = await type("hit");
  await waitFor(() => expect(commands.search).toHaveBeenCalledTimes(1));
  const cycle = () => fireEvent.keyDown(input, { key: "S", code: "KeyS", metaKey: true, shiftKey: true });
  cycle();
  await waitFor(() => expect(commands.search).toHaveBeenLastCalledWith(expect.objectContaining({ sort: "Newest" })));
  cycle();
  await waitFor(() => expect(commands.search).toHaveBeenLastCalledWith(expect.objectContaining({ sort: "Oldest" })));
  cycle();
  expect(await screen.findByRole("button", { name: "Sort: Relevance" })).toBeTruthy();
});

it("saves the query with ⌘S, shows a taken name, and refetches saved searches after saving and deleting", async () => {
  commands.search.mockResolvedValue(page([hit(1)], null, { total: 1 }));
  commands.saveSearch
    .mockRejectedValueOnce({ code: "search.name_taken", retryable: false })
    .mockResolvedValueOnce({ id: 7, name: "Mine", text: "hit", created_at: 1 });
  commands.listSavedSearches.mockResolvedValue([{ id: 7, name: "Mine", text: "hit", created_at: 1 }]);
  commands.deleteSavedSearch.mockResolvedValue(null);
  renderPalette();
  const input = await type("hit");
  await screen.findAllByRole("option");
  fireEvent.keyDown(input, { key: "s", code: "KeyS", metaKey: true });
  const name = await screen.findByRole("textbox", { name: "Save search as" });
  fireEvent.change(name, { target: { value: "Mine" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect((await screen.findByRole("alert")).textContent).toBe("A saved search is already named “Mine”.");
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Save search as" })).toBeNull());
  expect(commands.saveSearch.mock.calls).toEqual([
    ["Mine", "hit"],
    ["Mine", "hit"],
  ]);

  fireEvent.change(input, { target: { value: "" } });
  const saved = await screen.findByRole("region", { name: "Saved searches" });
  await within(saved).findByRole("button", { name: "Mine" });
  const lists = commands.listSavedSearches.mock.calls.length;
  fireEvent.click(within(saved).getByRole("button", { name: "Delete Mine" }));
  await waitFor(() => expect(commands.listSavedSearches.mock.calls.length).toBe(lists + 1));
  expect(commands.deleteSavedSearch).toHaveBeenCalledWith(7);
  fireEvent.click(within(saved).getByRole("button", { name: "Mine" }));
  expect((input as HTMLInputElement).value).toBe("hit");
});

it("previews the focused hit and opens it with Enter at its message, leaving an empty query for the next search", async () => {
  commands.search.mockResolvedValue(page([hit(21, { conversation: 4 })], null, { total: 1 }));
  renderPalette();
  const input = await type("hit");
  await screen.findAllByRole("option");
  fireEvent.keyDown(input, { key: "ArrowDown" });
  const preview = screen.getByRole("complementary", { name: "Preview" });
  expect(await within(preview).findByText("message 21")).toBeTruthy();
  press(input, "Enter");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(getSelection()).toMatchObject({ conversation: 4, focus: 21, compose: false });
  expect(((await openPalette()) as HTMLInputElement).value).toBe("");
});

it("lists conversations whose name matches above the messages, selects the first row, and opens one with Enter", async () => {
  commands.search.mockResolvedValue(page([hit(1)], null, { total: 1 }));
  // Arriving after the hits, as they may in the app: the first row must still be the first conversation.
  commands.searchConversations.mockImplementation(async () => {
    await sleep(30);
    return [
      { conversation: 6, title: "Aidan Park", members: "Aidan Park" },
      { conversation: 7, title: "World aiding", members: "Aidan Park, Sam Lee" },
    ];
  });
  renderPalette();
  const input = await type("aid");
  await waitFor(() => expect(options()).toEqual(["Aidan ParkConversation", "World aidingAidan Park, Sam LeeConversation", expect.stringContaining("hit 1")]));
  expect(commands.searchConversations).toHaveBeenCalledWith("aid");
  expect(screen.getByRole("group", { name: "Conversations" })).toBeTruthy();
  expect(screen.getByRole("group", { name: "Messages" })).toBeTruthy();
  await waitFor(() => expect(screen.getByRole("option", { selected: true }).textContent).toContain("Aidan Park"));
  fireEvent.keyDown(input, { key: "ArrowDown" });
  press(input, "Enter");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(getSelection()).toMatchObject({ conversation: 7, compose: true });
  expect(((await openPalette()) as HTMLInputElement).value).toBe("");
});

it("opens the first conversation with Enter when it heads the list again after more typing", async () => {
  commands.search.mockResolvedValue(page([hit(1)], null, { total: 1 }));
  // Slow enough that the next query's list stands empty for a moment, as it does in the app.
  commands.searchConversations.mockImplementation(async () => {
    await sleep(60);
    return [{ conversation: 6, title: "Aidan Park", members: "Aidan Park" }];
  });
  renderPalette();
  const input = await type("aid");
  await waitFor(() => expect(input.getAttribute("aria-activedescendant")).toBe(screen.getByRole("option", { selected: true }).id));
  fireEvent.change(input, { target: { value: "aida" } });
  await waitFor(() => expect(within(screen.getByRole("listbox")).queryAllByRole("option")).toEqual([]));
  // A key typed while the list is empty: the autocomplete forgets its row, and must take the next list's first one.
  fireEvent.keyDown(input, { key: "n" });
  fireEvent.change(input, { target: { value: "aidan" } });
  await waitFor(() => expect(screen.getByRole("option", { selected: true }).textContent).toContain("Aidan Park"));
  press(input, "Enter");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(getSelection()).toMatchObject({ conversation: 6, compose: true });
});

it("keeps a recently deleted hit in the labeled preview on Enter, and Escape still closes", async () => {
  const before = getSelection();
  commands.search.mockResolvedValue(page([hit(30, { conversation: 9, recently_deleted: true })], null, { total: 1 }));
  // Message-store's context keeps a recently deleted focus message; the preview shows it.
  commands.messageContext.mockResolvedValue({ conversation: summary(9), messages: [message(29), message(30, { state: "RecentlyDeleted" })], focus: 30 });
  renderPalette();
  const input = await type("hit");
  await screen.findAllByRole("option");
  fireEvent.keyDown(input, { key: "ArrowDown" });
  press(input, "Enter");
  const preview = screen.getByRole("complementary", { name: "Preview" });
  expect(await within(preview).findByText("message 30")).toBeTruthy();
  expect(within(preview).getByText("Recently deleted in Messages", { selector: "p" })).toBeTruthy();
  expect(screen.getByRole("dialog")).toBeTruthy();
  expect(getSelection()).toBe(before);
  fireEvent.keyDown(input, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  // Nothing was opened, so the query is still there to come back to.
  expect(((await openPalette()) as HTMLInputElement).value).toBe("hit");
});

it("shows a failed load of saved searches as an error with Retry, not as an empty list", async () => {
  commands.listSavedSearches
    .mockRejectedValueOnce({ code: "search.db", retryable: false })
    .mockResolvedValue([{ id: 7, name: "Mine", text: "hit", created_at: 1 }]);
  renderPalette();
  await openPalette();
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain("Saved searches did not load");
  expect(screen.queryByText(/Type to search/)).toBeNull();
  fireEvent.click(within(alert).getByRole("button", { name: "Retry" }));
  expect(await screen.findByRole("button", { name: "Mine" })).toBeTruthy();
});

it("never previews a hit from a replaced session at the same position", async () => {
  commands.search.mockResolvedValueOnce(page([hit(1)], null, { total: 1 })).mockResolvedValueOnce(page([hit(9)], null, { total: 1, session: "s2" }));
  renderPalette();
  const input = await type("hit");
  await screen.findAllByRole("option");
  fireEvent.keyDown(input, { key: "ArrowDown" });
  const preview = () => screen.getByRole("complementary", { name: "Preview" });
  expect(await within(preview()).findByText("message 1")).toBeTruthy();
  fireEvent.keyDown(input, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  fire("messageStoreChanged", { conversations: [1] });
  await openPalette();
  await waitFor(() => expect(options()).toEqual([expect.stringContaining("hit 9")]));
  expect(within(preview()).queryByText("message 1")).toBeNull();
});

it("replaces previous-generation hits and the preview after message-store-reset", async () => {
  commands.search.mockResolvedValueOnce(page([hit(1)], null, { total: 1 })).mockResolvedValue(page([hit(2)], null, { total: 1, session: "s2" }));
  renderPalette();
  const input = await type("hit");
  await screen.findAllByRole("option");
  fireEvent.keyDown(input, { key: "ArrowDown" });
  expect(await within(screen.getByRole("complementary", { name: "Preview" })).findByText("message 1")).toBeTruthy();
  act(() => fire("messageStoreReset"));
  await waitFor(() => expect(options()).toEqual([expect.stringContaining("hit 2")]));
  expect(commands.search).toHaveBeenCalledTimes(2);
  expect(screen.queryByText("message 1")).toBeNull();
});

it("drops picks after message-store-reset, since they name previous-generation participants", async () => {
  parseAmbiguous();
  commands.search.mockResolvedValue(page([hit(1)], null, { total: 1 }));
  renderPalette();
  await type("hi from:alex");
  fireEvent.click(within(await screen.findByRole("group", { name: "Which “from:alex”?" })).getByRole("button", { name: /Alex Li/ }));
  await screen.findAllByRole("option");
  act(() => fire("messageStoreReset"));
  expect(await screen.findByRole("group", { name: "Which “from:alex”?" })).toBeTruthy();
  expect(commands.parseQuery).toHaveBeenLastCalledWith("hi from:alex", [], zone);
  expect(screen.queryAllByRole("option")).toEqual([]);
});
