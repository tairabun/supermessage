import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Providers, queryClient } from "../../../app/providers";
import type { AutomationStatus, Draft, MessageView_Serialize as MessageView, Operation_Serialize as Operation, Service, Settings } from "../../../bindings";
import { closeThread, getSelection, openThread, selectConversation } from "../../conversations/selection";
import { alex, message } from "../../conversations/testing";
import { dispatchKeydown } from "../../shell/registry";
import { Composer, useUnsent } from "..";

type DragDrop = { type: "enter" | "drop"; paths: string[] } | { type: "over" | "leave" };
const { commands, listeners, webview } = vi.hoisted(() => ({
  webview: { drag: (_payload: DragDrop) => {} },
  commands: {
    chooseFiles: vi.fn(async (): Promise<string[]> => []),
    attachFile: vi.fn(async (id: string, path: string) => `/staged/${id}/${path.split("/").pop()}`),
    attachData: vi.fn(async (id: string, name: string, _data: number[]) => `/staged/${id}/${name}`),
    discardAttachment: vi.fn(async () => null),
    sendAttachment: vi.fn(),
    getDraft: vi.fn<(conversation: string) => Promise<Draft | null>>(),
    saveDraft: vi.fn(),
    discardDraft: vi.fn(),
    sendMessage: vi.fn(),
    replyToMessage: vi.fn(),
    sendMention: vi.fn(),
    loadThread: vi.fn(),
    requestAccessibility: vi.fn(async () => false),
    retrySend: vi.fn(),
    dismissSend: vi.fn(),
    listOperations: vi.fn<() => Promise<Operation[]>>(),
    getAutomationStatus: vi.fn<() => Promise<AutomationStatus>>(),
    requestAutomation: vi.fn(),
    getSettings: vi.fn<() => Promise<Settings>>(),
  },
  listeners: [] as ((event: { payload: unknown }) => void)[],
}));
vi.mock("../../../bindings", () => ({
  commands,
  events: {
    settingsChanged: { listen: async () => () => {} },
    // Imported through the shell, which renders conversations.
    messageStoreChanged: { listen: async () => () => {} },
    messageStoreReset: { listen: async () => () => {} },
    thumbnailReady: { listen: async () => () => {} },
    sourceStatusChanged: { listen: async () => () => {} },
    messageStoreCoverageChanged: { listen: async () => () => {} },
    updateAvailable: { listen: async () => () => {} },
    menuCommandSelected: { listen: async () => () => {} },
    assistantChanged: { listen: async () => () => {} },
    assistantDelta: { listen: async () => () => {} },
    assistantModelChanged: { listen: async () => () => {} },
    sendingOperationChanged: {
      listen: async (callback: (event: { payload: unknown }) => void) => {
        listeners.push(callback);
        return () => {};
      },
    },
  },
}));

vi.mock("@tauri-apps/api/core", () => ({ convertFileSrc: (path: string) => `asset://localhost${path}` }));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async (handler: (event: { payload: DragDrop }) => void) => {
      webview.drag = (payload) => handler({ payload });
      return () => {};
    },
  }),
}));

const KEY = "dm:+15555550101";
const members = [alex, { participant: 2, address: "+15555550102", name: "Sam Lee" }, { participant: 3, address: "sam@example.com", name: "Sam Lee" }];
const OTHER = "dm:+15555550102";
const settings = (send_shortcut: Settings["send_shortcut"]): Settings => ({
  send_shortcut,
  keyboard_overrides: {},
  favorite_emoji: Array(10).fill(null) as Settings["favorite_emoji"],
  open_at_login: false,
  crash_reports: true,
  onboarding_completed: true,
});
const operation = (id: string, state: Operation["state"], extra: Partial<Operation> = {}): Operation => ({
  id,
  conversation: KEY,
  body: `body ${id}`,
  state,
  failure: state === "Failed" ? "AutomationFailed" : null,
  service: null,
  retry_of: null,
  created_at: 0,
  updated_at: 0,
  attachment: null,
  ...extra,
});
const png = () => new File([new Uint8Array([1, 2, 3])], "image.png", { type: "image/png" });
/** A clipboard holding `files`, and `text` as its plain text. */
const pasted = (file?: File, text = "") => ({ files: file ? [file] : [], getData: (type: string) => (type === "text/plain" ? text : "") });
const attached = () => within(screen.getByRole("list", { name: "Attachments" })).getAllByRole("listitem");
/** Drops the files and waits until the last of them shows above the field. */
async function drop(...paths: string[]) {
  act(() => webview.drag({ type: "drop", paths }));
  await waitFor(() => expect(attached().at(-1)?.textContent).toBe(`${paths.at(-1)!.split("/").pop()}✕`));
}
const deferred = () => {
  let resolve!: () => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<null>((done, fail) => {
    resolve = () => done(null);
    reject = fail;
  });
  return { promise, resolve, reject };
};
/** The conversation's sends as the timeline lists them after `shown`, its newest messages: each one's text, then what is under its bubble. */
function Sends({ shown = [] }: { shown?: MessageView[] }) {
  const unsent = useUnsent({ key: KEY, services: ["IMessage"] });
  return (
    <ul aria-label="Sends">
      {unsent(shown).map(({ key, message, status }) => (
        <li key={key} data-thread={message.reply_to?.guid}>
          <p>{message.body}</p>
          {status}
        </li>
      ))}
    </ul>
  );
}
const sends = () => within(screen.getByRole("list", { name: "Sends" })).queryAllByRole("listitem");
/** The composer for `conversation` beside the sends of `KEY`, as the timeline lists them after `shown`. */
const withSends = (conversation = KEY, shown?: MessageView[]) => (
  <>
    {view(conversation)}
    <Providers>
      <Sends shown={shown} />
    </Providers>
  </>
);
// The list stands in for the sidebar's, where Escape takes the focus.
const view = (conversation: string, services: Service[] = ["IMessage"]) => (
  <Providers>
    <div role="listbox" aria-label="Conversations" tabIndex={-1} />
    <section data-region="composer">
      <Composer conversation={conversation} services={services} members={members} />
    </section>
  </Providers>
);

beforeEach(() => {
  commands.getDraft.mockResolvedValue({ conversation: KEY, body: "hello", updated_at: 0 });
  commands.saveDraft.mockResolvedValue(null);
  commands.discardDraft.mockResolvedValue(null);
  commands.sendMessage.mockResolvedValue(null);
  commands.sendAttachment.mockResolvedValue(null);
  commands.replyToMessage.mockResolvedValue(null);
  commands.sendMention.mockResolvedValue(null);
  commands.retrySend.mockResolvedValue(null);
  commands.dismissSend.mockResolvedValue(null);
  commands.listOperations.mockResolvedValue([]);
  commands.getAutomationStatus.mockResolvedValue("Granted");
  commands.requestAutomation.mockResolvedValue("Granted");
  commands.getSettings.mockResolvedValue(settings("return"));
  document.addEventListener("keydown", dispatchKeydown);
});

afterEach(() => {
  document.removeEventListener("keydown", dispatchKeydown);
  act(() => closeThread());
  cleanup();
  queryClient.clear();
  vi.clearAllMocks();
});

/** Shows `message`'s thread, as the timeline's Reply… does, which holds what `thread` lists (the message alone by default); the composer then answers in it. */
async function answer(message: MessageView, thread = [message]) {
  commands.loadThread.mockResolvedValue(thread);
  act(() => openThread(message));
  await waitFor(() => expect(screen.getByRole("textbox", { name: "Message" }).getAttribute("placeholder")).toBe("Reply"));
}

async function renderComposer(services?: Service[]) {
  render(view(KEY, services));
  const input = await screen.findByRole("textbox", { name: "Message" });
  await waitFor(() => expect(commands.getSettings).toHaveBeenCalled());
  await waitFor(() => expect(commands.getAutomationStatus).toHaveBeenCalled());
  return input;
}

const sleep = (ms: number) => act(() => new Promise((resolve) => setTimeout(resolve, ms)));

it("loads the draft, the caret after it, and saves it 300 ms after the last keystroke and on blur", async () => {
  const input = await renderComposer();
  expect(input).toMatchObject({ value: "hello", selectionStart: 5, selectionEnd: 5 });
  fireEvent.change(input, { target: { value: "hello t" } });
  fireEvent.change(input, { target: { value: "hello there" } });
  await sleep(100);
  expect(commands.saveDraft).not.toHaveBeenCalled();
  await waitFor(() => expect(commands.saveDraft).toHaveBeenCalledExactlyOnceWith(KEY, "hello there"));
  fireEvent.change(input, { target: { value: "hello there!" } });
  fireEvent.blur(input);
  await waitFor(() => expect(commands.saveDraft).toHaveBeenLastCalledWith(KEY, "hello there!"));
  await sleep(400);
  expect(commands.saveDraft).toHaveBeenCalledTimes(2);
});

it("sends once per action with one id, disabled until the command returns, and no draft save follows it", async () => {
  const sent = deferred();
  commands.sendMessage.mockReturnValue(sent.promise);
  const input = await renderComposer();
  fireEvent.change(input, { target: { value: "on my way" } });
  fireEvent.keyDown(input, { key: "Enter" });
  fireEvent.keyDown(input, { key: "Enter" });
  fireEvent.click(screen.getByRole("button", { name: "Send" }));
  await waitFor(() => expect(commands.sendMessage).toHaveBeenCalledOnce());
  const [id, conversation, body] = commands.sendMessage.mock.calls[0]!;
  expect(id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
  expect([conversation, body]).toEqual([KEY, "on my way"]);
  expect(screen.getByRole("button", { name: "Send" })).toHaveProperty("disabled", true);
  sent.resolve();
  await waitFor(() => expect(input).toHaveProperty("value", ""));
  await sleep(400);
  // The unsaved text is stored right before the send (which deletes it); the debounced save never runs.
  expect(commands.saveDraft).toHaveBeenCalledExactlyOnceWith(KEY, "on my way");
  expect(commands.saveDraft.mock.invocationCallOrder[0]).toBeLessThan(commands.sendMessage.mock.invocationCallOrder[0]!);

  fireEvent.change(input, { target: { value: "again" } });
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(commands.sendMessage).toHaveBeenCalledTimes(2));
  expect(commands.sendMessage.mock.calls[1]![0]).not.toBe(id);
});

it("shows a message as sent at once: its bubble is there and the field empty before any command answers", async () => {
  const saved = deferred();
  commands.saveDraft.mockReturnValue(saved.promise);
  // Another send's change reads the list while this one is still being queued: its bubble stays.
  commands.listOperations.mockResolvedValue([operation("f", "Failed")]);
  render(
    <>
      {view(KEY)}
      <Providers>
        <Sends />
      </Providers>
    </>,
  );
  const input = await screen.findByRole("textbox", { name: "Message" });
  await waitFor(() => expect(sends().map((item) => item.firstChild?.textContent)).toEqual(["body f"]));
  fireEvent.change(input, { target: { value: "on my way" } });
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(sends().map((item) => item.firstChild?.textContent)).toEqual(["body f", "on my way"]));
  expect(input).toHaveProperty("value", "");
  expect(commands.sendMessage).not.toHaveBeenCalled();
  act(() => listeners.forEach((listener) => listener({ payload: { id: "f", conversation: KEY, state: "Failed" } })));
  await waitFor(() => expect(commands.listOperations).toHaveBeenCalledTimes(2));
  await sleep(0);
  expect(sends().map((item) => item.firstChild?.textContent)).toEqual(["body f", "on my way"]);

  // Once the command has answered, the list is the queue's own again.
  commands.listOperations.mockResolvedValue([operation("f", "Failed"), operation("x", "Attempting", { body: "on my way" })]);
  saved.resolve();
  await waitFor(() => expect(commands.sendMessage).toHaveBeenCalledOnce());
  await waitFor(() => expect(commands.listOperations).toHaveBeenCalledTimes(3));
  await sleep(0);
  expect(sends().map((item) => item.firstChild?.textContent)).toEqual(["body f", "on my way"]);
});

it("keeps the text as a draft when the send fails", async () => {
  commands.sendMessage.mockRejectedValue({ code: "sending.db", retryable: false });
  render(
    <>
      {view(KEY)}
      <Providers>
        <Sends />
      </Providers>
    </>,
  );
  const input = await screen.findByRole("textbox", { name: "Message" });
  fireEvent.change(input, { target: { value: "on my way" } });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(await screen.findByRole("alert")).toHaveProperty("textContent", "Not sent (sending.db)");
  // The text is back in the field, and the bubble it was shown as is gone.
  expect(input).toHaveProperty("value", "on my way");
  await waitFor(() => expect(sends()).toEqual([]));
  await waitFor(() => expect(commands.saveDraft).toHaveBeenLastCalledWith(KEY, "on my way"));
  expect(commands.saveDraft.mock.invocationCallOrder.at(-1)).toBeGreaterThan(commands.sendMessage.mock.invocationCallOrder[0]!);
});

it("never loses a newer draft typed while a send is pending", async () => {
  const sent = deferred();
  commands.sendMessage.mockReturnValue(sent.promise);
  const input = await renderComposer();
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(commands.sendMessage).toHaveBeenCalledOnce());
  fireEvent.change(input, { target: { value: "newer" } });
  await sleep(400);
  expect(commands.saveDraft).not.toHaveBeenCalled();
  sent.resolve();
  await waitFor(() => expect(commands.saveDraft).toHaveBeenCalledExactlyOnceWith(KEY, "newer"));
  expect(commands.saveDraft.mock.invocationCallOrder[0]).toBeGreaterThan(commands.sendMessage.mock.invocationCallOrder[0]!);
  expect(input).toHaveProperty("value", "newer");
});

it("never submits one conversation's text to another when switching", async () => {
  commands.getDraft.mockImplementation(async (conversation) => ({ conversation, body: `draft of ${conversation}`, updated_at: 0 }));
  const sent = deferred();
  commands.sendMessage.mockReturnValue(sent.promise);
  const { rerender } = render(view(KEY));
  let input = await screen.findByRole("textbox", { name: "Message" });
  fireEvent.change(input, { target: { value: "typed in A" } });
  rerender(view(OTHER));
  await waitFor(() => expect(commands.saveDraft).toHaveBeenCalledWith(KEY, "typed in A"));
  input = await screen.findByDisplayValue(`draft of ${OTHER}`);

  rerender(view(KEY));
  input = await screen.findByDisplayValue("typed in A");
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(commands.sendMessage).toHaveBeenCalledOnce());
  rerender(view(OTHER));
  await screen.findByDisplayValue(`draft of ${OTHER}`);
  sent.resolve();
  await sleep(50);
  expect(commands.sendMessage.mock.calls.map(([, conversation, body]) => [conversation, body])).toEqual([[KEY, "typed in A"]]);
  expect(commands.saveDraft.mock.calls.every(([conversation]) => conversation === KEY)).toBe(true);
});

it("sends on ⌘Return when the setting says so, and Shift+Return never sends", async () => {
  commands.getSettings.mockResolvedValue(settings("cmd_return"));
  const input = await renderComposer();
  fireEvent.keyDown(input, { key: "Enter" });
  fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
  expect(commands.sendMessage).not.toHaveBeenCalled();
  fireEvent.keyDown(input, { key: "Enter", metaKey: true });
  await waitFor(() => expect(commands.sendMessage).toHaveBeenCalledExactlyOnceWith(expect.any(String), KEY, "hello"));
});

it("never sends on a held Return or one an input method takes", async () => {
  const input = await renderComposer();
  fireEvent.keyDown(input, { key: "Enter", repeat: true });
  fireEvent.keyDown(input, { key: "Enter", isComposing: true });
  fireEvent.keyDown(input, { key: "Enter", keyCode: 229 });
  await sleep(50);
  expect(commands.sendMessage).not.toHaveBeenCalled();
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(commands.sendMessage).toHaveBeenCalledOnce());
});

it("shows a reply as sent at once, in its thread, while Messages' reply thread sends it", async () => {
  commands.getAutomationStatus.mockResolvedValue("NotAsked");
  const sent = deferred();
  commands.replyToMessage.mockReturnValueOnce(sent.promise);
  const { rerender } = render(withSends());
  const input = await screen.findByRole("textbox", { name: "Message" });
  await answer(message(7, { body: "Dinner at 8?" }));
  fireEvent.change(input, { target: { value: "See you there" } });
  fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
  await waitFor(() => expect(commands.replyToMessage).toHaveBeenCalledWith("guid-7", "See you there", []));
  // Before Messages answers its bubble is there, a reply in that thread, and the field is empty and
  // takes the next one. The thread shown says what is answered, as in Messages: nothing over the field does.
  expect(sends().map((item) => [item.textContent, item.dataset.thread])).toEqual([["See you there", "guid-7"]]);
  expect(input).toMatchObject({ value: "", readOnly: false, placeholder: "Reply" });
  expect(screen.queryByText(/reply to|replying to|sending/i)).toBeNull();
  await waitFor(() => expect(commands.discardDraft).toHaveBeenCalledWith(KEY));
  // A reply needs no Automation, and never also goes out as a plain message.
  expect(commands.requestAutomation).not.toHaveBeenCalled();
  expect(commands.sendMessage).not.toHaveBeenCalled();

  // The next reply shows as soon, and goes to Messages once the one before it has.
  fireEvent.change(input, { target: { value: "Bringing wine" } });
  fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
  await waitFor(() => expect(sends().map((item) => item.textContent)).toEqual(["See you there", "Bringing wine"]));
  expect(commands.replyToMessage).toHaveBeenCalledOnce();
  await act(async () => sent.resolve());
  await waitFor(() => expect(commands.replyToMessage).toHaveBeenLastCalledWith("guid-7", "Bringing wine", []));

  // Each leaves once its message is in the timeline: the user's, with its text, in that thread.
  const mine = (id: number, body: string, thread: string) =>
    message(id, { from_me: true, sender: null, body, sent_at: Date.now(), reply_to: { guid: thread, message: null, preview: null } });
  rerender(withSends(KEY, [mine(8, "See you there", "guid-6"), message(9, { body: "Bringing wine", sent_at: Date.now(), reply_to: { guid: "guid-7", message: 7, preview: null } })]));
  expect(sends().map((item) => item.textContent)).toEqual(["See you there", "Bringing wine"]);
  rerender(withSends(KEY, [mine(10, "Bringing wine", "guid-7")]));
  expect(sends().map((item) => item.textContent)).toEqual(["See you there"]);
});

it("lists the people an @ can mention and types the chosen one's name, never sending or leaving the field", async () => {
  const input = (await renderComposer()) as HTMLTextAreaElement;
  input.focus();
  const listed = () => within(screen.getByRole("listbox", { name: "People to mention" })).getAllByRole("option");
  const chosen = () => listed().find((option) => option.getAttribute("aria-selected") === "true")!.textContent;
  fireEvent.change(input, { target: { value: "hello @" } });
  // Each person once, however many addresses they have, the first chosen.
  expect(listed().map((option) => option.textContent)).toEqual(["Alex Kim+1 (555) 555-0101", "Sam Lee+1 (555) 555-0102"]);
  expect(input.getAttribute("aria-activedescendant")).toBe(listed()[0]!.id);
  fireEvent.keyDown(input, { key: "ArrowUp" });
  expect(chosen()).toContain("Sam Lee");
  fireEvent.keyDown(input, { key: "ArrowDown" });
  expect(chosen()).toContain("Alex Kim");
  fireEvent.change(input, { target: { value: "hello @le" } });
  expect(listed().map((option) => option.textContent)).toEqual(["Sam Lee+1 (555) 555-0102"]);

  // Escape closes the list for that @ and nothing more; another @ lists again, and Return types the name.
  fireEvent.keyDown(input, { key: "Escape" });
  expect(screen.queryByRole("listbox", { name: "People to mention" })).toBeNull();
  fireEvent.change(input, { target: { value: "hello @lee" } });
  expect(screen.queryByRole("listbox", { name: "People to mention" })).toBeNull();
  expect(document.activeElement).toBe(input);
  fireEvent.change(input, { target: { value: "hello" } });
  fireEvent.change(input, { target: { value: "hello @s" } });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(input).toMatchObject({ value: "hello @Sam ", selectionStart: 11 });
  expect(screen.queryByRole("listbox", { name: "People to mention" })).toBeNull();
  // The name is marked in the field as a mention, and a click chooses as Return does.
  expect([...document.querySelectorAll("mark")].map((mark) => mark.textContent)).toEqual(["@Sam"]);
  fireEvent.change(input, { target: { value: "hello @Sam @" } });
  fireEvent.mouseDown(listed()[0]!);
  expect(input.value).toBe("hello @Sam @Alex ");
  expect(document.activeElement).toBe(input);
  expect(commands.sendMessage).not.toHaveBeenCalled();
  expect(commands.sendMention).not.toHaveBeenCalled();
  // No one is listed for a name no member has, or one typed in full, which Return sends.
  for (const text of ["hello @zed", "hello @sam", "hello @Alex Kim"]) {
    fireEvent.change(input, { target: { value: text } });
    expect(screen.queryByRole("listbox", { name: "People to mention" })).toBeNull();
  }
});

it("sends a message that mentions people through Messages' own field, with the @names it marked", async () => {
  commands.getAutomationStatus.mockResolvedValue("NotAsked");
  const sent = deferred();
  commands.sendMention.mockReturnValueOnce(sent.promise);
  const { rerender } = render(withSends());
  const input = (await screen.findByRole("textbox", { name: "Message" })) as HTMLTextAreaElement;
  fireEvent.change(input, { target: { value: "@sam and @ALEX KIM, see sam@example.com @zed" } });
  fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
  await waitFor(() => expect(commands.sendMention).toHaveBeenCalledExactlyOnceWith(KEY, "@sam and @ALEX KIM, see sam@example.com @zed", ["@sam", "@ALEX KIM"]));
  // It shows as sent at once, like a reply, the field free for the next; it needs no Automation, and is never also queued.
  expect(input).toMatchObject({ value: "", readOnly: false });
  expect(screen.queryByText("Sending…")).toBeNull();
  // Its bubble holds the text as typed until its message arrives, which Messages words its own way:
  // the user's, with a mention, sent since, and in no thread.
  expect(sends().map((item) => item.textContent)).toEqual(["@sam and @ALEX KIM, see sam@example.com @zed"]);
  const mine = (extra: Partial<MessageView>) => message(8, { from_me: true, sender: null, body: "Sam and Alex", sent_at: Date.now(), mentions: [{ start: 0, end: 3, address: "+15555550102" }], ...extra });
  for (const other of [mine({ mentions: [] }), mine({ sent_at: 1 }), mine({ reply_to: { guid: "guid-7", message: 7, preview: null } })]) {
    rerender(withSends(KEY, [other]));
    expect(sends()).toHaveLength(1);
  }
  rerender(withSends(KEY, [mine({})]));
  expect(sends()).toEqual([]);
  await act(async () => sent.resolve());
  await waitFor(() => expect(commands.discardDraft).toHaveBeenCalledWith(KEY));
  expect(commands.sendMention).toHaveBeenCalledOnce();
  expect(commands.sendMessage).not.toHaveBeenCalled();
  expect(commands.requestAutomation).not.toHaveBeenCalled();

  // A reply names its mentions too.
  await answer(message(7, { body: "Dinner at 8?" }));
  fireEvent.change(input, { target: { value: "ask @Sam" } });
  fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
  await waitFor(() => expect(commands.replyToMessage).toHaveBeenCalledWith("guid-7", "ask @Sam", ["@Sam"]));
});

it("keeps a message whose mentions Messages did not make, to be changed and sent again", async () => {
  const sent = deferred();
  commands.sendMention.mockReturnValueOnce(sent.promise);
  const input = (await renderComposer()) as HTMLTextAreaElement;
  fireEvent.change(input, { target: { value: "@Sam hi" } });
  fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
  await waitFor(() => expect(commands.sendMention).toHaveBeenCalledOnce());
  // It answered no message: a thread shown since closes as it comes back, so it is not sent into one.
  await answer(message(7));
  sent.reject({ code: "sending.action_unavailable", retryable: false });
  expect((await screen.findByRole("alert")).textContent).toBe("Not sent (sending.action_unavailable)");
  await waitFor(() => expect(input).toMatchObject({ value: "@Sam hi", readOnly: false }));
  expect(getSelection().thread).toBeNull();
  await waitFor(() => expect(commands.saveDraft).toHaveBeenCalledWith(KEY, "@Sam hi"));
  // Without the mention it is an ordinary message, queued as any other, whose own failure is the one shown.
  commands.sendMessage.mockRejectedValueOnce({ code: "sending.not_found", retryable: false });
  fireEvent.change(input, { target: { value: "Sam hi" } });
  fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
  await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Not sent (sending.not_found)"));
  fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
  await waitFor(() => expect(commands.sendMessage).toHaveBeenLastCalledWith(expect.any(String), KEY, "Sam hi"));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(commands.sendMention).toHaveBeenCalledOnce();
});

it("answers a message that itself answers one as its thread's original, while the library has it", async () => {
  const input = await renderComposer();
  // A thread that does not list its original is answered through its first reply.
  for (const [id, original, guid] of [[8, 7, "guid-7"], [9, null, "guid-9"]] as const) {
    await answer(message(id, { body: "Sounds good", reply_to: { guid: `guid-${id - 1}`, message: original, preview: null } }));
    fireEvent.change(input, { target: { value: "See you there" } });
    fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
    await waitFor(() => expect(commands.replyToMessage).toHaveBeenLastCalledWith(guid, "See you there", []));
    await waitFor(() => expect((input as HTMLTextAreaElement).value).toBe(""));
  }
});

it("answers in the thread shown, send after send, until Escape closes it", async () => {
  const reply = message(8, { reply_to: { guid: "guid-7", message: 7, preview: "Dinner at 8?" } });
  commands.loadThread.mockResolvedValue([message(7, { body: "Dinner at 8?" }), reply]);
  const input = await renderComposer();
  act(() => selectConversation(1));
  act(() => openThread(reply));
  // The thread's original is answered, whichever of its messages showed it, and the field takes focus.
  await waitFor(() => expect(input.getAttribute("placeholder")).toBe("Reply"));
  expect(commands.loadThread).toHaveBeenCalledWith(1, "guid-7");
  expect(document.activeElement).toBe(input);
  for (const body of ["See you there", "Bringing wine"]) {
    fireEvent.change(input, { target: { value: body } });
    fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
    await waitFor(() => expect(commands.replyToMessage).toHaveBeenLastCalledWith("guid-7", body, []));
    await waitFor(() => expect((input as HTMLTextAreaElement).value).toBe(""));
    expect(input.getAttribute("placeholder")).toBe("Reply");
  }
  expect(getSelection().thread).toBe("guid-7");

  fireEvent.keyDown(input, { key: "Escape", code: "Escape" });
  expect(getSelection().thread).toBeNull();
  expect(input.getAttribute("placeholder")).toBe("iMessage");
  expect(document.activeElement).toBe(input);
});

it("sends nothing while the thread shown is still being read, so no reply goes unthreaded", async () => {
  let read!: (thread: MessageView[]) => void;
  commands.loadThread.mockReturnValueOnce(new Promise((resolve) => (read = resolve)));
  const input = await renderComposer();
  act(() => openThread(message(7)));
  fireEvent.keyDown(input, { key: "Enter" });
  await sleep(50);
  expect(commands.sendMessage).not.toHaveBeenCalled();
  expect(input).toHaveProperty("value", "hello");
  await act(async () => read([message(7)]));
  await waitFor(() => expect(input.getAttribute("placeholder")).toBe("Reply"));
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(commands.replyToMessage).toHaveBeenCalledWith("guid-7", "hello", []));
  expect(commands.sendMessage).not.toHaveBeenCalled();
});

it("brings a reply that was not sent back to the field, in its thread, until Escape ends it without leaving the field", async () => {
  const sent = deferred();
  commands.replyToMessage.mockRejectedValueOnce({ code: "sending.accessibility_denied", retryable: false }).mockReturnValueOnce(sent.promise);
  render(withSends());
  const input = await screen.findByRole("textbox", { name: "Message" });
  await answer(message(7, { body: null }));
  fireEvent.change(input, { target: { value: "Nice photo" } });
  fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
  expect((await screen.findByRole("alert")).textContent).toBe("Not sent (sending.accessibility_denied)");
  expect(commands.requestAccessibility).toHaveBeenCalledOnce();
  // Its bubble is gone and its text back in the field, a draft again; its thread, still shown, says what it answers.
  await waitFor(() => expect(input).toHaveProperty("value", "Nice photo"));
  expect(sends()).toEqual([]);
  expect(getSelection().thread).toBe("guid-7");
  expect(screen.queryByText(/Replying to/)).toBeNull();
  await waitFor(() => expect(commands.saveDraft).toHaveBeenCalledWith(KEY, "Nice photo"));

  // Sent again and not sent again with its thread closed and more typed meanwhile: the thread shows
  // again, so the same message is answered, and the text comes back ahead of what was typed.
  fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
  await waitFor(() => expect(commands.replyToMessage).toHaveBeenCalledTimes(2));
  expect(screen.queryByRole("alert")).toBeNull();
  act(() => closeThread());
  fireEvent.change(input, { target: { value: " of you" } });
  sent.reject({ code: "sending.reply_unconfirmed", retryable: false });
  // A reply Messages may have sent says so, in place of "Not sent".
  expect((await screen.findByRole("alert")).textContent).toBe("This reply may have been sent. Check Messages before sending it again.");
  await waitFor(() => expect(input).toHaveProperty("value", "Nice photo of you"));
  expect(getSelection().thread).toBe("guid-7");

  // Escape ends it: the thread closes and the failure goes, without leaving the field, and the text
  // then goes out as a plain message.
  input.focus();
  fireEvent.keyDown(input, { key: "Escape", code: "Escape" });
  expect(getSelection().thread).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(document.activeElement).toBe(input);
  fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
  await waitFor(() => expect(commands.sendMessage).toHaveBeenCalledWith(expect.any(String), KEY, "Nice photo of you"));
  expect(commands.replyToMessage).toHaveBeenCalledTimes(2);
});

it("answers the thread shown as each reply is sent, whatever is still on its way, in the order sent", async () => {
  const [first, second] = [deferred(), deferred()];
  commands.replyToMessage.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
  const { rerender } = render(view(KEY));
  const input = await screen.findByRole("textbox", { name: "Message" });
  await answer(message(7));
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(commands.replyToMessage).toHaveBeenCalledWith("guid-7", "hello", []));
  // Another thread, shown while that one is on its way, is answered next, once Messages has sent the first.
  await answer(message(8, { body: "Bring wine?" }));
  fireEvent.change(input, { target: { value: "Red" } });
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(input).toHaveProperty("value", ""));
  expect(commands.replyToMessage).toHaveBeenCalledOnce();
  first.resolve();
  await waitFor(() => expect(commands.replyToMessage).toHaveBeenLastCalledWith("guid-8", "Red", []));
  expect(getSelection().thread).toBe("guid-8");

  // One that lands once another conversation is shown changes nothing there.
  rerender(view(OTHER));
  await screen.findByDisplayValue("hello");
  await answer(message(9, { body: "Lunch?" }));
  second.resolve();
  await sleep(50);
  expect(getSelection().thread).toBe("guid-9");
  expect(screen.getByDisplayValue("hello").getAttribute("placeholder")).toBe("Reply");
  expect(commands.sendMessage).not.toHaveBeenCalled();
});

it("keeps a reply on its way shown, and the field free, also on coming back to its conversation", async () => {
  const sent = deferred();
  commands.replyToMessage.mockReturnValueOnce(sent.promise);
  const { rerender } = render(withSends());
  const input = await screen.findByRole("textbox", { name: "Message" });
  await answer(message(7, { body: "Dinner at 8?" }));
  fireEvent.change(input, { target: { value: "See you there" } });
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(sends().map((item) => item.textContent)).toEqual(["See you there"]));

  rerender(withSends(OTHER));
  await screen.findByDisplayValue("hello");
  rerender(withSends(KEY));
  await waitFor(() => expect(screen.getByRole("textbox", { name: "Message" })).toMatchObject({ value: "", readOnly: false }));
  expect(sends().map((item) => item.textContent)).toEqual(["See you there"]);
  // Sent, it stays shown while its message reaches the timeline.
  await act(async () => sent.resolve());
  expect(sends().map((item) => item.textContent)).toEqual(["See you there"]);
  expect(commands.replyToMessage).toHaveBeenCalledOnce();
  expect(commands.sendMessage).not.toHaveBeenCalled();
});

it("reports replies that failed while another conversation was shown once their own is, and sends them again as a reply", async () => {
  const sent = deferred();
  commands.replyToMessage.mockReturnValueOnce(sent.promise).mockRejectedValueOnce({ code: "sending.message_not_shown", retryable: true });
  const { rerender } = render(view(KEY));
  let input = await screen.findByRole("textbox", { name: "Message" });
  await answer(message(7, { body: "Dinner at 8?" }));
  for (const body of ["See you there", "Bringing wine"]) {
    fireEvent.change(input, { target: { value: body } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(input).toHaveProperty("value", ""));
  }
  expect(commands.replyToMessage).toHaveBeenCalledOnce();
  // Showing another conversation closes the thread its selection held.
  act(() => closeThread());
  rerender(view(OTHER));
  await screen.findByDisplayValue("hello");
  sent.reject({ code: "sending.message_not_shown", retryable: true });
  await sleep(50);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(getSelection().thread).toBeNull();
  expect(screen.getByRole("textbox", { name: "Message" })).toHaveProperty("value", "hello");

  // Back in its conversation: both texts in the field, a line each in the order sent, their thread shown, and why they were not sent.
  rerender(view(KEY));
  input = screen.getByRole("textbox", { name: "Message" });
  await waitFor(() => expect(input).toHaveProperty("value", "See you there\nBringing wine"));
  expect(getSelection().thread).toBe("guid-7");
  expect(screen.getByRole("alert")).toHaveProperty("textContent", "Not sent (sending.message_not_shown)");
  await waitFor(() => expect(commands.saveDraft).toHaveBeenCalledWith(KEY, "See you there\nBringing wine"));
  await waitFor(() => expect(input.getAttribute("placeholder")).toBe("Reply"));
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(commands.replyToMessage).toHaveBeenCalledTimes(3));
  expect(commands.replyToMessage).toHaveBeenLastCalledWith("guid-7", "See you there\nBringing wine", []);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(commands.sendMessage).not.toHaveBeenCalled();
});

it("asks for Automation before the first send when it was never asked", async () => {
  commands.getAutomationStatus.mockResolvedValue("NotAsked");
  const input = await renderComposer();
  fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(commands.sendMessage).toHaveBeenCalledOnce());
  expect(commands.requestAutomation.mock.invocationCallOrder[0]).toBeLessThan(commands.sendMessage.mock.invocationCallOrder[0]!);
});

it("attaches dropped files and pasted pictures above the field, each removable, and leaves a text paste alone", async () => {
  commands.attachFile.mockImplementationOnce(async () => Promise.reject({ code: "sending.attachment_unavailable" }));
  const input = await renderComposer();
  act(() => webview.drag({ type: "enter", paths: ["/Users/me/Folder"] }));
  expect(input.getAttribute("placeholder")).toBe("Drop to attach");
  act(() => webview.drag({ type: "over" }));
  expect(input.getAttribute("placeholder")).toBe("Drop to attach");
  await drop("/Users/me/Folder", "/Users/me/notes.pdf");
  expect(input.getAttribute("placeholder")).toBe("iMessage");
  expect(screen.getByRole("alert")).toHaveProperty("textContent", "Couldn't attach 1 item: only files can be sent");
  expect(commands.discardAttachment).toHaveBeenCalledExactlyOnceWith(commands.attachFile.mock.calls[0]![0]);
  expect(attached().map((item) => item.textContent)).toEqual(["notes.pdf✕"]);
  expect(document.activeElement).toBe(input);

  // Text is left to the field, also text that carries a picture of itself; a picture may carry its address.
  expect(fireEvent.paste(input, { clipboardData: pasted() })).toBe(true);
  expect(fireEvent.paste(input, { clipboardData: pasted(png(), "Q3 numbers\tup 4%") })).toBe(true);
  expect(commands.attachData).not.toHaveBeenCalled();
  expect(fireEvent.paste(input, { clipboardData: pasted(png(), "https://example.com/image.png") })).toBe(false);
  const picture = await screen.findByRole("img", { name: "image.png" });
  const [id, name, data] = commands.attachData.mock.calls[0]!;
  expect([name, data]).toEqual(["image.png", [1, 2, 3]]);
  expect(picture.getAttribute("src")).toBe(`asset://localhost/staged/${id}/image.png`);
  expect(screen.queryByRole("alert")).toBeNull();

  fireEvent.click(screen.getByRole("button", { name: "Remove notes.pdf" }));
  await waitFor(() => expect(attached()).toHaveLength(1));
  expect(commands.discardAttachment).toHaveBeenLastCalledWith(commands.attachFile.mock.calls[1]![0]);
});

it("attaches the files chosen in the open panel, and none when it is cancelled", async () => {
  const input = await renderComposer();
  const attach = screen.getByRole("button", { name: "Attach files" });
  fireEvent.click(attach);
  await waitFor(() => expect(document.activeElement).toBe(input));
  expect(commands.attachFile).not.toHaveBeenCalled();
  expect(screen.queryByRole("list", { name: "Attachments" })).toBeNull();

  commands.chooseFiles.mockResolvedValueOnce(["/Users/me/photo.png", "/Users/me/notes.pdf"]);
  act(() => attach.focus());
  fireEvent.click(attach);
  await waitFor(() => expect(attached().map((item) => item.textContent)).toEqual(["✕", "notes.pdf✕"]));
  expect(commands.attachFile.mock.calls.map(([, path]) => path)).toEqual(["/Users/me/photo.png", "/Users/me/notes.pdf"]);
  expect(screen.getByRole("img", { name: "photo.png" })).toBeTruthy();
  expect(document.activeElement).toBe(input);
});

it("types the emoji chosen in the picker where the caret was, and gives the field its focus back", async () => {
  const input = (await renderComposer()) as HTMLTextAreaElement;
  input.setSelectionRange(1, 4);
  fireEvent.click(screen.getByRole("button", { name: "Emoji" }));
  const field = await screen.findByRole("searchbox", { name: "Search emoji" });
  fireEvent.change(field, { target: { value: "party popper" } });
  fireEvent.click(await screen.findByRole("option", { name: "party popper" }));
  expect(input.value).toBe("h🎉o");
  expect([input.selectionStart, input.selectionEnd]).toEqual([3, 3]);
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Emoji" })).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(input));
  expect([input.selectionStart, input.selectionEnd]).toEqual([3, 3]);
  // It is typed, so it is saved as the draft and sent as text.
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(commands.sendMessage).toHaveBeenCalledExactlyOnceWith(expect.any(String), KEY, "h🎉o"));

  // Escape closes the picker with nothing typed, and the field has the focus again.
  fireEvent.click(screen.getByRole("button", { name: "Emoji" }));
  fireEvent.keyDown(await screen.findByRole("searchbox", { name: "Search emoji" }), { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Emoji" })).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(input));
  expect(input.value).toBe("");
});

it("attaches a picture pasted outside the field, unless into another text field", async () => {
  const input = await renderComposer();
  const search = document.body.appendChild(document.createElement("input"));
  expect(fireEvent.paste(search, { clipboardData: pasted(png()) })).toBe(true);
  search.remove();
  expect(commands.attachData).not.toHaveBeenCalled();
  fireEvent.paste(screen.getByRole("listbox"), { clipboardData: pasted(png()) });
  await screen.findByRole("img", { name: "image.png" });
  expect(document.activeElement).toBe(input);
});

it("sends each file as a message of its own ahead of the text, and files alone under blank text", async () => {
  commands.getAutomationStatus.mockResolvedValue("NotAsked");
  const input = await renderComposer();
  await drop("/Users/me/a.pdf", "/Users/me/b.pdf");
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(commands.sendMessage).toHaveBeenCalledExactlyOnceWith(expect.any(String), KEY, "hello"));
  expect(commands.sendAttachment.mock.calls).toEqual(commands.attachFile.mock.calls.map(([id]) => [id, KEY]));
  const order = [commands.requestAutomation, commands.sendAttachment, commands.sendMessage].map((command) => command.mock.invocationCallOrder[0]!);
  expect(order).toEqual([...order].sort((a, b) => a - b));
  expect(commands.requestAutomation).toHaveBeenCalledOnce();
  await waitFor(() => expect(input).toHaveProperty("value", ""));
  expect(screen.queryByRole("list", { name: "Attachments" })).toBeNull();
  expect(commands.discardAttachment).not.toHaveBeenCalled();

  const send = screen.getByRole("button", { name: "Send" });
  expect(send).toHaveProperty("disabled", true);
  await drop("/Users/me/c.pdf");
  fireEvent.click(send);
  await waitFor(() => expect(commands.sendAttachment).toHaveBeenCalledTimes(3));
  await waitFor(() => expect(screen.queryByRole("list", { name: "Attachments" })).toBeNull());
  expect(commands.sendMessage).toHaveBeenCalledOnce();
});

it("keeps the files not queued, and the text, when a file fails", async () => {
  commands.sendAttachment.mockResolvedValueOnce(null).mockRejectedValueOnce({ code: "sending.attachment_unavailable", retryable: false });
  const input = await renderComposer();
  await drop("/Users/me/a.pdf", "/Users/me/b.pdf", "/Users/me/c.pdf");
  fireEvent.keyDown(input, { key: "Enter" });
  expect(await screen.findByRole("alert")).toHaveProperty("textContent", "Not sent (sending.attachment_unavailable)");
  await waitFor(() => expect(attached().map((item) => item.textContent)).toEqual(["b.pdf✕", "c.pdf✕"]));
  expect(input).toHaveProperty("value", "hello");
  expect(commands.sendMessage).not.toHaveBeenCalled();
});

it("sends files unthreaded and the text as the reply, and keeps each conversation's files", async () => {
  const input = await renderComposer();
  await answer(message(7));
  await drop("/Users/me/a.pdf");
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(commands.replyToMessage).toHaveBeenCalledOnce());
  expect(commands.sendAttachment.mock.invocationCallOrder[0]).toBeLessThan(commands.replyToMessage.mock.invocationCallOrder[0]!);
  expect(commands.requestAutomation).not.toHaveBeenCalled();
  cleanup();

  const { rerender } = render(view(KEY));
  await screen.findByRole("textbox", { name: "Message" });
  await drop("/Users/me/kept.pdf");
  rerender(view(OTHER));
  await waitFor(() => expect(screen.queryByRole("list", { name: "Attachments" })).toBeNull());
  rerender(view(KEY));
  await waitFor(() => expect(attached().map((item) => item.textContent)).toEqual(["kept.pdf✕"]));
});

it("shows the service it will send with", async () => {
  expect((await renderComposer(["Sms", "IMessage"])).getAttribute("placeholder")).toBe("iMessage");
  cleanup();
  queryClient.clear();
  expect((await renderComposer(["Sms"])).getAttribute("placeholder")).toBe("Text Message");
});

it("retries the last unsent message with ⌘⇧R, once per action", async () => {
  commands.listOperations.mockResolvedValue([operation("a", "Failed"), operation("b", "Unknown")]);
  const retried = deferred();
  commands.retrySend.mockReturnValue(retried.promise);
  await renderComposer();
  await waitFor(() => expect(commands.listOperations).toHaveBeenCalled());
  await sleep(0);
  fireEvent.keyDown(document.body, { key: "r", code: "KeyR", metaKey: true, shiftKey: true });
  fireEvent.keyDown(document.body, { key: "r", code: "KeyR", metaKey: true, shiftKey: true });
  expect(commands.retrySend).toHaveBeenCalledExactlyOnceWith(expect.any(String), "b");
  retried.resolve();
});

it("renders pending, failed, and unknown sends without ever looking delivered", async () => {
  commands.listOperations.mockResolvedValue([
    operation("q", "Queued"),
    operation("f", "Failed"),
    operation("u", "Unknown"),
    operation("r", "Queued", { retry_of: "u" }),
    operation("p", "Queued", { body: "", attachment: "/staged/p/photo.png" }),
  ]);
  render(
    <Providers>
      <Sends />
    </Providers>,
  );
  const items = await screen.findAllByRole("listitem");
  const buttons = items.map((item) => [...item.querySelectorAll("button")].map((button) => button.textContent));
  expect(buttons).toEqual([[], ["Retry", "Dismiss"], ["Inspect", "Dismiss"], [], []]);
  expect(within(items[4]!).getByRole("img", { name: "photo.png" }).getAttribute("src")).toBe("asset://localhost/staged/p/photo.png");
  // Each bubble's text, then what is under it: nothing while it is on its way, as in Messages.
  expect(items.map((item) => [...item.querySelectorAll("p")].map((line) => line.textContent))).toEqual([
    ["body q"],
    ["body f", "Not sent · Messages couldn't send it."],
    ["body u", "May not have sent"],
    ["body r"],
    ["", ""],
  ]);
  fireEvent.click(screen.getByRole("button", { name: "Inspect" }));
  expect(screen.getByText(/may or may not have gone out/)).toBeDefined();

  const retried = deferred();
  commands.retrySend.mockReturnValue(retried.promise);
  const retry = screen.getByRole("button", { name: "Retry" });
  fireEvent.click(retry);
  fireEvent.click(retry);
  expect(commands.retrySend).toHaveBeenCalledExactlyOnceWith(expect.any(String), "f");
  await waitFor(() => expect(retry).toHaveProperty("disabled", true));
  retried.resolve();
  await waitFor(() => expect(retry).toHaveProperty("disabled", false));

  fireEvent.click(screen.getAllByRole("button", { name: "Dismiss" })[0]!);
  expect(commands.dismissSend).toHaveBeenCalledExactlyOnceWith("f");
  expect(screen.queryByRole("alert")).toBeNull();
});

it("announces a failed retry or dismiss apart from the send's status", async () => {
  commands.listOperations.mockResolvedValue([operation("f", "Failed")]);
  commands.retrySend.mockRejectedValue({ code: "sending.invalid_state", retryable: false });
  render(
    <Providers>
      <Sends />
    </Providers>,
  );
  fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
  expect(await screen.findByRole("alert")).toHaveProperty("textContent", "Couldn't retry (sending.invalid_state)");
  expect(screen.getByText(/^Not sent/)).toBeDefined();
});

it("takes a send on its way out of the list once its message is among the timeline's, the oldest send first", async () => {
  commands.listOperations.mockResolvedValue([
    operation("f", "Failed", { body: "ok", created_at: 500 }),
    operation("a", "Attempting", { body: "ok", created_at: 1000 }),
    operation("p", "Attempting", { body: "", attachment: "/staged/p/Café.png", created_at: 1000 }),
    operation("b", "Queued", { body: "ok", created_at: 2000 }),
  ]);
  const mine = (id: number, sent_at: number, extra: Partial<MessageView> = {}) => message(id, { from_me: true, sender: null, body: "ok", sent_at, ...extra });
  const shown = (messages: MessageView[]) => (
    <Providers>
      <Sends shown={messages} />
    </Providers>
  );
  const keys = () => sends().map((item) => item.querySelector("img")?.alt ?? item.firstChild?.textContent);
  // Not a message sent before it was queued, someone else's, or one with another text.
  const { rerender } = render(shown([mine(1, 999), message(2, { body: "ok", sent_at: 1500 }), mine(3, 1500, { body: "ok!" })]));
  await waitFor(() => expect(keys()).toEqual(["ok", "ok", "Café.png", "ok"]));
  // The first "ok" to arrive is the older send's; one that failed is never taken for sent.
  rerender(shown([mine(4, 2100)]));
  expect(sends().map((item) => item.textContent)).toEqual(["okNot sent · Messages couldn't send it.RetryDismiss", "", "ok"]);
  // A file's message holds that file alone, whichever form its name is stored in.
  rerender(shown([mine(4, 2100), mine(5, 2200), mine(6, 1100, { body: null, attachments: [{ id: 1, part: 0, name: "Café.png", mime_type: null, uti: null, total_bytes: null, availability: "Available" }] })]));
  expect(sends().map((item) => item.textContent)).toEqual(["okNot sent · Messages couldn't send it.RetryDismiss"]);
});

it("keeps an observed send listed, on its way, until its message is in the timeline, then reads it off the list", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout"], shouldAdvanceTime: true });
  commands.listOperations.mockResolvedValue([operation("u", "Unknown", { created_at: 1000 })]);
  const shown = (messages: MessageView[]) => (
    <Providers>
      <Sends shown={messages} />
    </Providers>
  );
  const { rerender } = render(shown([]));
  await waitFor(() => expect(sends().map((item) => item.textContent)).toEqual(["body uMay not have sentInspectRetryDismiss"]));
  // Observed, even after going unconfirmed: the queue no longer lists it, and nothing is read again yet.
  commands.listOperations.mockResolvedValue([]);
  act(() => listeners.forEach((listener) => listener({ payload: { id: "u", conversation: KEY, state: "Observed" } })));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(sends().map((item) => item.textContent)).toEqual(["body u"]);
  expect(commands.listOperations).toHaveBeenCalledOnce();
  // Another send's change reads the list, which keeps it; its message then takes its place.
  act(() => listeners.forEach((listener) => listener({ payload: { id: "x", conversation: KEY, state: "Dismissed" } })));
  await waitFor(() => expect(commands.listOperations).toHaveBeenCalledTimes(2));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(sends().map((item) => item.textContent)).toEqual(["body u"]);
  rerender(shown([message(9, { from_me: true, sender: null, body: "body u", sent_at: 1500 })]));
  expect(sends()).toEqual([]);
  // Ten seconds on it is read off the list, whatever the timeline shows.
  rerender(shown([]));
  expect(sends().map((item) => item.textContent)).toEqual(["body u"]);
  await act(() => vi.advanceTimersByTimeAsync(10_000));
  await waitFor(() => expect(sends()).toEqual([]));
  expect(commands.listOperations).toHaveBeenCalledTimes(3);
  vi.useRealTimers();
});

it("refetches a conversation's operations when one of them changes", async () => {
  render(
    <Providers>
      <Sends />
    </Providers>,
  );
  await waitFor(() => expect(commands.listOperations).toHaveBeenCalledOnce());
  act(() => listeners.forEach((listener) => listener({ payload: { id: "x", conversation: "dm:other", state: "Queued" } })));
  act(() => listeners.forEach((listener) => listener({ payload: { id: "a", conversation: KEY, state: "Failed" } })));
  await waitFor(() => expect(commands.listOperations).toHaveBeenCalledTimes(2));
});
