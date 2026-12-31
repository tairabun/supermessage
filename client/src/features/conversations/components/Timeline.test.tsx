import type { InfiniteData } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterAll, afterEach, beforeAll, expect, it, vi } from "vitest";
import { Providers, queryClient } from "../../../app/providers";
import type { AttachmentView_Serialize as AttachmentView, MessageView_Serialize as MessageView } from "../../../bindings";
import { settingsQuery } from "../../shell";
import { dispatchKeydown, registerCommand } from "../../shell/registry";
import { registerConversationCommands } from "../commands";
import { formatListTime } from "../format";
import { timelineKey, type TimelinePage } from "../queries";
import { closeThread, focusComposer, getSelection, openAtMessage, openThread, selectConversation } from "../selection";
import { alex, message, summary } from "../testing";
import { MessageContext } from "./MessageContext";
import { EmojiShortcutHints } from "./EmojiShortcutHints";
import { selectLatestMessage, Timeline, type Unsent } from "./Timeline";

const { commands } = vi.hoisted(() => ({
  commands: {
    getConversation: vi.fn(),
    loadTimeline: vi.fn(),
    loadTimelineNewer: vi.fn(),
    loadThread: vi.fn(),
    messageContext: vi.fn(),
    getThumbnail: vi.fn(),
    readAudioMessage: vi.fn(),
    openAttachment: vi.fn(async () => null),
    openLink: vi.fn(async () => null),
    getMessageActions: vi.fn(),
    performMessageAction: vi.fn(),
    tapbackEmoji: vi.fn(),
    // The Mac is in Tokyo, wherever the webview started: times are shown there.
    getTimeZone: vi.fn(async () => "Asia/Tokyo"),
    editMessage: vi.fn(),
    requestAccessibility: vi.fn(async () => false),
    markConversationRead: vi.fn(async () => null),
  },
}));
vi.mock("../../../bindings", () => ({ commands, events: new Proxy({}, { get: () => ({ listen: async () => () => {} }) }) }));
/** What Messages offered for the last menu, as the menu keeps it from one launch to the next. */
const offeredLast = (actions: string[]) => localStorage.setItem("message-actions", JSON.stringify(actions));
vi.mock("@tauri-apps/api/core", () => ({ convertFileSrc: (path: string) => `asset://localhost${path}` }));

const cursor = (id: number) => ({ sent_at: 1000 + id, id });
const attachment = (id: number, availability: AttachmentView["availability"], name: string): AttachmentView => ({
  id,
  part: 0,
  name,
  mime_type: null,
  uti: null,
  total_bytes: null,
  availability,
});

let unregister: () => void;
const scrollIntoView = vi.fn();
beforeAll(() => {
  // jsdom lays nothing out; a tall viewport lets the virtualizer render every message.
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, value: 4000 });
  Element.prototype.scrollIntoView = scrollIntoView;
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
  localStorage.clear();
  vi.clearAllMocks();
});

function renderTimeline() {
  render(
    <Providers>
      <section data-region="timeline">
        <Timeline />
      </section>
    </Providers>,
  );
}

/** Each entry's text, without the time above messages more than an hour apart or the decorative pictures. */
const texts = () =>
  [...document.querySelectorAll("[data-index]")].map((item) => {
    const entry = item.cloneNode(true) as Element;
    entry.querySelectorAll('time, [aria-hidden="true"]').forEach((element) => element.remove());
    return entry.textContent;
  });

it("opens at a message: loads its context, then pages older and newer from there", async () => {
  commands.getConversation.mockResolvedValue(summary(1));
  commands.messageContext.mockResolvedValue({ conversation: summary(1), messages: [20, 21, 22].map((id) => message(id)), focus: 21 });
  commands.loadTimeline.mockResolvedValue({ messages: [19, 18].map((id) => message(id)), next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [23].map((id) => message(id)), next: null });
  renderTimeline();
  act(() => openAtMessage(1, 21));

  await waitFor(() => expect(texts()).toEqual([18, 19, 20, 21, 22, 23].map((id) => `message ${id}`)));
  expect(commands.messageContext).toHaveBeenCalledWith(21, 10, 10);
  expect(commands.loadTimeline).toHaveBeenCalledWith(1, cursor(20), 50);
  expect(commands.loadTimelineNewer).toHaveBeenCalledWith(1, cursor(22), 50);
  expect(commands.messageContext.mock.invocationCallOrder[0]).toBeLessThan(commands.loadTimeline.mock.invocationCallOrder[0]!);
  expect(commands.loadTimeline).toHaveBeenCalledTimes(1);
  expect(commands.loadTimelineNewer).toHaveBeenCalledTimes(1);
});

it("keeps focus on the message opened at while an older page loads above it", async () => {
  // A short viewport, so the virtualizer renders only some rows and the older page shifts them all.
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, value: 600 });
  const ids = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, index) => message(from + index));
  commands.getConversation.mockResolvedValue(summary(1));
  commands.messageContext.mockResolvedValue({ conversation: summary(1), messages: ids(90, 110), focus: 100 });
  commands.loadTimeline.mockResolvedValue({ messages: ids(40, 89).reverse(), next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  renderTimeline();
  act(() => openAtMessage(1, 100));
  await waitFor(() => expect(queryClient.getQueryData<InfiniteData<TimelinePage>>(timelineKey(1))?.pages).toHaveLength(2));
  await waitFor(() => expect(document.activeElement?.getAttribute("data-message")).toBe("100"));
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, value: 4000 });
});

it("takes focus as it opens at a message, and leaves it where the reader went while that message loaded", async () => {
  commands.getConversation.mockResolvedValue(summary(1));
  let load!: () => void;
  commands.messageContext.mockReturnValue(new Promise((resolve) => (load = () => resolve({ conversation: summary(1), messages: [message(1), message(2)], focus: 1 }))));
  commands.loadTimeline.mockResolvedValue({ messages: [], next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  const composer = document.body.appendChild(document.createElement("textarea"));
  renderTimeline();
  act(() => openAtMessage(1, 1));
  expect(document.activeElement).toBe(screen.getByRole("list").parentElement);
  act(() => composer.focus());
  await act(async () => load());
  await waitFor(() => expect(texts()).toHaveLength(2));
  expect(document.activeElement).toBe(composer);
  composer.remove();
});

it("leads back to the newest message with a button or ⌘J while the reader is away from it, leaving focus in the composer", async () => {
  const button = () => screen.queryByRole("button", { name: "Jump to latest message" });
  commands.getConversation.mockResolvedValue(summary(1));
  commands.messageContext.mockResolvedValue({ conversation: summary(1), messages: [message(20), message(21)], focus: 21 });
  commands.loadTimeline.mockImplementation(async (_id: number, before: unknown) => ({ messages: before ? [] : [message(100), message(99)], next: null }));
  // The newer page never arrives, so the timeline stays paged away from the newest message.
  commands.loadTimelineNewer.mockReturnValue(new Promise(() => {}));
  const composer = document.body.appendChild(document.createElement("textarea"));
  const unregisterFocus = registerCommand({ id: "composer.focus", title: "Focus Composer", scope: "global", run: () => composer.focus() });
  renderTimeline();
  for (const jump of [() => fireEvent.click(button()!), () => fireEvent.keyDown(document.activeElement!, { key: "j", code: "KeyJ", metaKey: true })]) {
    act(() => openAtMessage(1, 21));
    await waitFor(() => expect(document.activeElement?.getAttribute("data-message")).toBe("21"));
    await waitFor(() => expect(button()).toBeTruthy());
    jump();
    await waitFor(() => expect(texts()).toEqual(["message 99", "message 100"]));
    expect(button()).toBeNull();
    expect(document.activeElement).toBe(composer);
  }

  // Scrolled up from the newest message the button shows too, and going back loads nothing again.
  Object.defineProperty(screen.getByRole("list").parentElement, "scrollHeight", { configurable: true, value: 5000 });
  fireEvent.scroll(screen.getByRole("list").parentElement!);
  await waitFor(() => expect(button()).toBeTruthy());
  // A thread over the timeline shows none, its own or the timeline's under it.
  commands.loadThread.mockResolvedValue([message(100)]);
  act(() => openThread(message(100)));
  expect(button()).toBeNull();
  act(() => closeThread());
  expect(button()).toBeTruthy();
  const loads = commands.loadTimeline.mock.calls.length;
  fireEvent.click(button()!);
  await waitFor(() => expect(button()).toBeNull());
  expect(texts()).toEqual(["message 99", "message 100"]);
  expect(commands.loadTimeline).toHaveBeenCalledTimes(loads);
  unregisterFocus();
  composer.remove();
});

it("marks an unread conversation read once the window is active", async () => {
  const focused = vi.spyOn(document, "hasFocus").mockReturnValue(false);
  commands.getConversation.mockResolvedValue(summary(4, { unread: true }));
  commands.loadTimeline.mockResolvedValue({ messages: [message(1)], next: null });
  renderTimeline();
  act(() => selectConversation(4));
  await waitFor(() => expect(texts()).toEqual(["message 1"]));
  expect(commands.markConversationRead).not.toHaveBeenCalled();

  focused.mockReturnValue(true);
  act(() => void window.dispatchEvent(new Event("focus")));
  expect(commands.markConversationRead).toHaveBeenCalledWith("dm:4", message(1).sent_at);
  focused.mockRestore();
});

it("does not mark a conversation read from a thread or the timeline behind it", async () => {
  const focused = vi.spyOn(document, "hasFocus").mockReturnValue(false);
  commands.getConversation.mockResolvedValue(summary(1, { unread: true }));
  commands.loadTimeline.mockResolvedValue({ messages: [message(2), message(1)], next: null });
  commands.loadThread.mockResolvedValue([message(1)]);
  renderTimeline();
  act(() => selectConversation(1));
  await waitFor(() => expect(texts()).toEqual(["message 1", "message 2"]));
  act(() => openThread(message(1)));
  await waitFor(() => expect(screen.getAllByRole("list", { hidden: true })).toHaveLength(2));
  focused.mockReturnValue(true);
  act(() => void window.dispatchEvent(new Event("focus")));
  expect(commands.markConversationRead).not.toHaveBeenCalled();
  act(() => closeThread());
  await waitFor(() => expect(commands.markConversationRead).toHaveBeenCalledWith("dm:1", message(2).sent_at));
  focused.mockRestore();
});

it("waits for the newest page before marking a conversation read from history", async () => {
  const focused = vi.spyOn(document, "hasFocus").mockReturnValue(true);
  const conversation = summary(5, { unread: true });
  commands.getConversation.mockResolvedValue(conversation);
  commands.messageContext.mockResolvedValue({ conversation, messages: [message(20)], focus: 20 });
  commands.loadTimeline.mockResolvedValue({ messages: [], next: null });
  let finish!: (value: unknown) => void;
  commands.loadTimelineNewer.mockReturnValue(new Promise((resolve) => (finish = resolve)));
  renderTimeline();
  act(() => openAtMessage(5, 20));
  await waitFor(() => expect(commands.loadTimelineNewer).toHaveBeenCalled());
  expect(commands.markConversationRead).not.toHaveBeenCalled();
  await act(async () => finish({ messages: [message(21)], next: null }));
  await waitFor(() => expect(commands.markConversationRead).toHaveBeenCalledWith("dm:5", message(21).sent_at));
  focused.mockRestore();
});

it("renders senders, events, unsent and edited messages, reactions, replies, and my latest receipt", async () => {
  commands.getConversation.mockResolvedValue(summary(2, { is_group: true }));
  commands.messageContext.mockResolvedValue({
    conversation: summary(2, { is_group: true }),
    messages: [
      message(1, { event: { Renamed: { name: "Trip" } }, body: null }),
      message(2, { reactions: [{ part: 0, kind: "Love", emoji: null, from_me: true, sender: null }] }),
      message(3, { state: "Unsent", body: null }),
      message(4, { from_me: true, sender: null, edited_at: 5, reply_to: { guid: "guid-2", message: 2, preview: "message 2" } }),
      message(5, { from_me: true, sender: null, delivered_at: 6, read_at: 7 }),
    ],
    focus: 3,
  });
  commands.loadTimeline.mockResolvedValue({ messages: [], next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  renderTimeline();
  act(() => openAtMessage(2, 3));

  await waitFor(() =>
    expect(texts()).toEqual([
      "Alex Kim named the conversation “Trip”.",
      "Alex Kimmessage 2❤️",
      "Unsent message",
      "message 2message 4Edited",
      `message 5Read ${formatListTime(7, "Asia/Tokyo")}`,
    ]),
  );
  expect(screen.getByRole("note").textContent).toBe("Alex Kim named the conversation “Trip”.");
  expect(screen.getByLabelText("You: ❤️")).toBeTruthy();
});

it("shows the user's messages on their way after the newest, each until its message is here, and raises one just sent", async () => {
  const animate = vi.fn();
  Element.prototype.animate = animate;
  const mine = (id: number, extra: Partial<MessageView> = {}) => message(id, { from_me: true, sender: null, ...extra });
  const send = (key: string, sent_at = 0): Unsent => ({ key, message: mine(0, { guid: key, body: `send ${key}`, sent_at }), status: <p>under {key}</p> });
  const shown = (...sends: Unsent[]) => (
    <Providers>
      <section data-region="timeline">
        <Timeline unsent={() => sends} />
      </section>
    </Providers>
  );
  commands.getConversation.mockResolvedValue(summary(1));
  commands.loadTimeline.mockResolvedValue({ messages: [mine(2), message(1)], next: null });
  const { rerender } = render(shown(send("a")));
  act(() => selectConversation(1));
  // One that comes with its conversation is just there; it continues the user's run, so only it ends in a tail.
  await waitFor(() => expect(texts()).toEqual(["message 1", "message 2", "send aunder a"]));
  expect(animate).not.toHaveBeenCalled();
  expect([...document.querySelectorAll("[data-index]")].map((row) => row.querySelector("[data-tail]") !== null)).toEqual([true, false, true]);
  // Nothing selects it: ↑ from the composer goes to the newest message.
  act(() => selectLatestMessage());
  expect(document.activeElement?.textContent).toBe("message 2");
  expect(document.querySelector("[data-send]")?.getAttribute("tabindex")).toBeNull();

  // One just sent rises: the list from where it was, and the bubble from its corner.
  rerender(shown(send("a"), send("b", Date.now())));
  expect(texts().at(-1)).toBe("send bunder b");

  // Every row slides, the new one's bubble growing: three rows before it, itself, then its bubble.
  expect(animate.mock.contexts.map((element) => (element as HTMLElement).dataset.send ?? (element as HTMLElement).dataset.index ?? "bubble")).toEqual(["0", "1", "a", "b", "bubble"]);
  expect(animate.mock.calls.at(-1)![0]).toMatchObject({ opacity: [0, 1] });

  // A send takes the receipt's place under the user's latest message, which has it back once the send is gone.
  commands.loadTimeline.mockResolvedValue({ messages: [mine(2, { delivered_at: 5 }), message(1)], next: null });
  await act(() => queryClient.invalidateQueries({ queryKey: timelineKey(1) }));
  expect(texts()).toEqual(["message 1", "message 2", "send aunder a", "send bunder b"]);
  rerender(shown());
  expect(texts()).toEqual(["message 1", "message 2Delivered"]);
  expect(animate).toHaveBeenCalledTimes(5);
  // @ts-expect-error jsdom has no animations; the stub ends with the test.
  delete Element.prototype.animate;
});

it("shows a reply on its way in its thread at once, where it rises, and lifts it out of the conversation underneath", async () => {
  const animate = vi.fn();
  Element.prototype.animate = animate;
  const send = (key: string, extra: Partial<MessageView> = {}): Unsent => ({ key, message: message(0, { guid: key, from_me: true, sender: null, body: `send ${key}`, sent_at: Date.now(), ...extra }) });
  const shown = (...sends: Unsent[]) => (
    <Providers>
      <section data-region="timeline">
        <Timeline unsent={() => sends} />
      </section>
    </Providers>
  );
  commands.getConversation.mockResolvedValue(summary(1));
  commands.loadTimeline.mockResolvedValue({ messages: [message(2), message(1)], next: null });
  commands.loadThread.mockResolvedValue([message(1)]);
  const { rerender } = render(shown());
  act(() => selectConversation(1));
  await waitFor(() => expect(texts()).toEqual(["message 1", "message 2"]));
  act(() => openThread(message(1)));
  const thread = () => document.querySelector<HTMLElement>('[data-thread="raised"]');
  await waitFor(() => expect(thread()).not.toBeNull());
  animate.mockClear();

  // A reply in this thread and a message that is none, both just sent: the thread shows the reply alone,
  // after its messages; the conversation shows both, the reply lifted out of it as the thread's own are.
  rerender(shown(send("a"), send("b", { reply_to: { guid: "guid-1", message: 1, preview: "message 1" } })));
  const rows = (within: string) => [...document.querySelectorAll(`${within} [data-index]`)].map((row) => row.querySelector("[data-bubble]")!.textContent);
  expect(rows("[data-thread]")).toEqual(["message 1", "send b"]);
  expect(rows("[inert]")).toEqual(["message 1", "message 2", "send a", "send b"]);
  expect(rows("[inert]").filter((_, index) => document.querySelectorAll("[inert] [data-index]")[index]!.hasAttribute("data-lifted"))).toEqual(["message 1", "send b"]);
  // At mid-height the thread's rows make room and the reply's bubble grows where it is.
  const risen = animate.mock.contexts.filter((element) => (element as Element).closest("[data-thread]")).map((element) => (element as HTMLElement).dataset.index ?? "bubble");
  expect(risen).toEqual(["0", "bubble"]);
  expect(getSelection().thread).toBe("guid-1");
  act(() => closeThread());
  // @ts-expect-error jsdom has no animations; the stub ends with the test.
  delete Element.prototype.animate;
});

it("stays at the newest messages, its sends in place and no button back to them, while a message that arrived is a page still to load", async () => {
  const mine = (id: number, extra: Partial<MessageView> = {}) => message(id, { from_me: true, sender: null, ...extra });
  const page = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, index) => (to - index === 100 ? mine(100, { delivered_at: 5 }) : message(to - index)));
  commands.getConversation.mockResolvedValue(summary(1));
  // Two pages: the newest fifty, then the fifty before them.
  commands.loadTimeline.mockImplementation(async (_id, before) => (before ? { messages: page(1, 50), next: null } : { messages: page(51, 100), next: cursor(51) }));
  const waiting: Unsent = { key: "a", message: mine(0, { guid: "a", body: "send a", sent_at: 0 }) };
  let sends = [waiting];
  render(
    <Providers>
      <section data-region="timeline">
        <Timeline unsent={() => sends} />
      </section>
    </Providers>,
  );
  act(() => selectConversation(1));
  await waitFor(() => expect(commands.loadTimeline).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(texts().slice(-2)).toEqual(["message 100", "send a"]));

  // Read again, the same two pages end where they did, with one message more after them.
  let read!: (page: unknown) => void;
  commands.loadTimelineNewer.mockImplementation(async (_id, after) => (after.id === 50 ? { messages: page(51, 100).reverse(), next: cursor(100) } : new Promise((resolve) => (read = resolve))));
  await act(() => queryClient.invalidateQueries({ queryKey: timelineKey(1) }));
  await waitFor(() => expect(read).toBeDefined());
  expect(texts().slice(-2)).toEqual(["message 100", "send a"]);
  expect(screen.queryByRole("button", { name: "Jump to latest message" })).toBeNull();
  sends = [];
  await act(async () => read({ messages: [mine(101, { body: "send a" })], next: null }));
  await waitFor(() => expect(texts().slice(-2)).toEqual(["message 100", "send a"]));
  expect(document.querySelector("[data-send]")).toBeNull();
});

it("shows sent and received documents as file cards, never Quick Look images, and opens the original", async () => {
  const name = "a.very.long.report.with.several.dots.in.the.filename.PDF";
  const pdf = { ...attachment(7, "Available", name), mime_type: "application/pdf", total_bytes: 5_000_000 };
  const archive = { ...attachment(8, "Available", "project.zip"), total_bytes: 1500 };
  const unnamed = { ...attachment(9, "Available", "Scan"), uti: "com.adobe.pdf" };
  commands.getConversation.mockResolvedValue(summary(1));
  commands.loadTimeline.mockResolvedValue({
    messages: [
      message(1, { body: null, from_me: true, sender: null, attachments: [pdf] }),
      message(2, { body: null, attachments: [archive, unnamed] }),
    ],
    next: null,
  });
  commands.getThumbnail.mockResolvedValue({ Ready: { path: "/thumbnails/page-one.png" } });
  renderTimeline();
  act(() => selectConversation(1));

  const card = await screen.findByRole("button", { name: `${name}, PDF Document · 5 MB` });
  expect(card.querySelector("strong")?.textContent).toBe(name);
  expect(within(card).getByText("PDF Document · 5 MB")).toBeTruthy();
  expect(card.querySelector("img")).toBeNull();
  const zip = screen.getByRole("button", { name: "project.zip, ZIP File · 1.5 KB" });
  expect(screen.getByRole("button", { name: "Scan, PDF Document" })).toBeTruthy();
  expect(commands.getThumbnail).not.toHaveBeenCalled();

  fireEvent.click(card);
  expect(commands.openAttachment).toHaveBeenCalledWith(7);
  zip.focus();
  fireEvent.keyDown(zip, { key: " ", code: "Space" });
  expect(commands.openAttachment).toHaveBeenCalledWith(8);
});

it("keeps media previews when only the MIME type, UTI or filename identifies the attachment", async () => {
  const attachments = [
    { ...attachment(7, "Available", "Photo"), uti: "public.heic" },
    { ...attachment(8, "Available", "Movie"), mime_type: "video/quicktime" },
    attachment(9, "Available", "song.M4A"),
  ];
  commands.getConversation.mockResolvedValue(summary(1));
  commands.loadTimeline.mockResolvedValue({ messages: [message(1, { body: null, attachments })], next: null });
  commands.getThumbnail.mockResolvedValue({ Ready: { path: "/thumbnails/media.png" } });
  renderTimeline();
  act(() => selectConversation(1));
  for (const name of ["Photo", "Movie", "song.M4A"]) {
    const tile = await screen.findByRole("button", { name });
    expect(tile.querySelector("img")).toBeTruthy();
  }
});

it("shows unavailable attachments as labeled placeholders and thumbnails through convertFileSrc", async () => {
  commands.getConversation.mockResolvedValue(summary(1));
  commands.loadTimeline.mockResolvedValue({
    messages: [
      message(1, {
        body: null,
        attachments: [attachment(7, "Available", "photo.jpg"), attachment(8, "NotDownloaded", "video.mov"), attachment(9, "Missing", "doc.pdf")],
      }),
    ],
    next: null,
  });
  commands.getThumbnail.mockResolvedValue({ Ready: { path: "/thumbnails/abc.png" } });
  renderTimeline();
  act(() => selectConversation(1));

  const photo = await screen.findByRole("button", { name: "photo.jpg" });
  await waitFor(() => expect(photo.querySelector("img")?.getAttribute("src")).toBe("asset://localhost/thumbnails/abc.png"));
  expect(commands.loadTimeline).toHaveBeenCalledWith(1, null, 50);
  expect(commands.getThumbnail).toHaveBeenCalledWith(7, "Large");
  expect(commands.getThumbnail).toHaveBeenCalledTimes(1);
  expect(screen.getByRole("button", { name: "video.mov, Not downloaded" }).textContent).toBe("video.movNot downloaded");
  expect(screen.getByRole("button", { name: "doc.pdf, Missing" })).toBeTruthy();

  // Space on a focused tile opens the original; elsewhere it does nothing.
  photo.focus();
  fireEvent.keyDown(photo, { key: " ", code: "Space" });
  expect(commands.openAttachment).toHaveBeenCalledWith(7);
  photo.blur();
  fireEvent.keyDown(document.body, { key: " ", code: "Space" });
  expect(commands.openAttachment).toHaveBeenCalledTimes(1);
});

it("plays an audio message in its bubble with its button or Space, and shows one that cannot be read as a file", async () => {
  // jsdom neither decodes nor plays audio: the recording is 71 seconds long, and the player changes as WebKit's does.
  vi.stubGlobal("OfflineAudioContext", class {
    decodeAudioData = async () => ({ duration: 71, getChannelData: () => Float32Array.of(0, 0.5, -1) });
  });
  URL.createObjectURL = () => "blob:recording";
  URL.revokeObjectURL = () => {};
  let paused = true;
  vi.spyOn(HTMLMediaElement.prototype, "paused", "get").mockImplementation(() => paused);
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(async function (this: HTMLMediaElement) {
    paused = false;
    this.dispatchEvent(new Event("play"));
  });
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(function (this: HTMLMediaElement) {
    paused = true;
    this.dispatchEvent(new Event("pause"));
  });
  const recording = (id: number): AttachmentView => ({ ...attachment(id, "Available", "Audio Message.caf"), uti: "com.apple.coreaudio-format" });
  commands.getConversation.mockResolvedValue(summary(1));
  commands.loadTimeline.mockResolvedValue({ messages: [message(1, { body: null, attachments: [recording(7), recording(8)] })], next: null });
  commands.readAudioMessage.mockImplementation(async (id: number) => (id === 7 ? [1, 2, 3] : Promise.reject({ code: "conversations.attachment_unavailable" })));
  commands.getThumbnail.mockResolvedValue("Pending");
  renderTimeline();
  act(() => selectConversation(1));

  // Its length and waveform come from the recording; no thumbnail is asked for.
  const audio = await screen.findByRole("group", { name: "Audio message" });
  await waitFor(() => expect(audio.textContent).toBe("01:11"));
  expect([...audio.querySelectorAll("i")].slice(0, 4).map((bar) => bar.style.height)).toEqual(["0%", "50%", "100%", "0%"]);
  fireEvent.click(within(audio).getByRole("button", { name: "Play" }));
  await within(audio).findByRole("button", { name: "Pause" });

  // Space on the focused message pauses it, where it would open a file.
  audio.focus();
  fireEvent.keyDown(audio, { key: " ", code: "Space" });
  await within(audio).findByRole("button", { name: "Play" });
  expect(commands.openAttachment).not.toHaveBeenCalled();

  expect(await screen.findByRole("button", { name: "Audio Message.caf, Preparing preview" })).toBeTruthy();
  expect(commands.getThumbnail).toHaveBeenCalledExactlyOnceWith(8, "Large");
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("renders a message's context for the search preview, focus highlighted", async () => {
  commands.messageContext.mockResolvedValue({ conversation: summary(1, { title: "Alex Kim" }), messages: [message(1), message(2)], focus: 2 });
  render(
    <Providers>
      <MessageContext message={2} />
    </Providers>,
  );
  const context = await screen.findByRole("region", { name: "Messages with Alex Kim" });
  expect(context.querySelector("[data-focused]")?.textContent).toBe("message 2");
  expect(commands.messageContext).toHaveBeenCalledWith(2, 10, 10);
});

it("stops paging after a failed load until the reader retries", async () => {
  commands.getConversation.mockResolvedValue(summary(3));
  commands.messageContext.mockResolvedValue({ conversation: summary(3), messages: [message(30)], focus: 30 });
  commands.loadTimeline.mockRejectedValueOnce({ code: "message_store.db", retryable: false }).mockResolvedValue({ messages: [message(29)], next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  // Opened before rendering, so no other conversation's timeline takes the failing response.
  openAtMessage(3, 30);
  renderTimeline();

  const retry = await screen.findByRole("button", { name: "Retry" });
  await new Promise((done) => setTimeout(done, 50));
  expect(commands.loadTimeline).toHaveBeenCalledTimes(1);
  expect(commands.loadTimelineNewer).not.toHaveBeenCalled();
  fireEvent.click(retry);
  await waitFor(() => expect(texts()).toEqual(["message 29", "message 30"]));
  expect(screen.queryByRole("alert")).toBeNull();
});

it("describes every group event in one line", async () => {
  commands.getConversation.mockResolvedValue(summary(4, { is_group: true }));
  const events = [
    { Renamed: { name: "Trip" } },
    { Renamed: { name: null } },
    { MemberAdded: { address: "sam@example.com" } },
    { MemberRemoved: { address: "sam@example.com" } },
    { MemberLeft: { address: "sam@example.com" } },
    "PhotoChanged",
  ] as const;
  commands.messageContext.mockResolvedValue({
    conversation: summary(4, { is_group: true }),
    messages: events.map((event, index) => message(index + 1, { event, body: null, from_me: index === 1, sender: index === 1 ? null : message(0).sender })),
    focus: 1,
  });
  commands.loadTimeline.mockResolvedValue({ messages: [], next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  renderTimeline();
  act(() => openAtMessage(4, 1));

  await waitFor(() =>
    expect(screen.getAllByRole("note").map((note) => note.textContent)).toEqual([
      "Alex Kim named the conversation “Trip”.",
      "You removed the name from the conversation.",
      "Alex Kim added sam@example.com to the conversation.",
      "Alex Kim removed sam@example.com from the conversation.",
      "sam@example.com left the conversation.",
      "Alex Kim changed the group photo.",
    ]),
  );
});

it("opens a message's menu whole before Messages answers, and keeps its emoji as it opened", async () => {
  offeredLast(["Heart", "🎉", "Add Emoji as Tapback", "Reply…", "Edit", "Copy"]);
  commands.getConversation.mockResolvedValue(summary(1));
  const messages = [message(1, { reactions: [{ part: 0, kind: "Emoji", emoji: "👀", from_me: true, sender: null }] }), message(2, { from_me: true, sender: null, sent_at: Date.now() })];
  commands.messageContext.mockResolvedValue({ conversation: summary(1), messages, focus: 1 });
  commands.loadTimeline.mockResolvedValue({ messages: [], next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  commands.performMessageAction.mockResolvedValue(null);
  commands.tapbackEmoji.mockResolvedValue(null);
  let answer!: (actions: string[]) => void;
  commands.getMessageActions.mockReturnValue(new Promise((resolve) => (answer = resolve)));
  const items = () => screen.getAllByRole("menuitem").map((item) => item.getAttribute("aria-label") ?? item.textContent);
  const open = async (id: number) => {
    fireEvent.contextMenu(document.querySelector(`[data-message="${id}"]`)!);
    await screen.findByRole("menu");
    return items();
  };
  const choose = async (name: string) => {
    fireEvent.click(screen.getByRole("menuitem", { name }));
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  };
  renderTimeline();
  act(() => openAtMessage(1, 1));
  await waitFor(() => expect(texts()).toHaveLength(2));

  // Someone else's message has no Edit, though the last menu had. The emoji the reader left on it comes
  // first, and Messages' own action for it takes it off.
  expect(await open(1)).toEqual(["Heart", "👀", "🎉", "Add Emoji as Tapback", "Reply…", "Copy"]);
  await choose("👀");
  expect(commands.performMessageAction).toHaveBeenCalledWith("guid-1", "👀");

  // The reader's own message of a moment ago has Edit. Messages' answer brings its tapbacks and items;
  // the emoji stay as they opened, and its own are kept for the next menu and the next launch.
  expect(await open(2)).toEqual(["Heart", "🎉", "Add Emoji as Tapback", "Reply…", "Edit", "Copy"]);
  const offered = ["Heart", "Thumbs up", "🔥", "Add Emoji as Tapback", "Reply…", "Edit", "Copy"];
  answer(offered);
  await waitFor(() => expect(items()).toEqual(["Heart", "Thumbs up", "🎉", "Add Emoji as Tapback", "Reply…", "Edit", "Copy"]));
  expect(JSON.parse(localStorage.getItem("message-actions")!)).toEqual(offered);
  // Messages offers no 🎉 for this message, so it is left as the picker leaves one.
  await choose("🎉");
  expect(commands.tapbackEmoji).toHaveBeenCalledWith("guid-2", "🎉");
  expect(commands.performMessageAction).toHaveBeenCalledOnce();
  expect(await open(1)).toContain("🔥");
});

it("selects messages with ↑ and ↓, and acts on one from Messages' menu on Return or a secondary click", async () => {
  commands.getConversation.mockResolvedValue(summary(1));
  commands.messageContext.mockResolvedValue({
    conversation: summary(1),
    messages: [
      message(1, { links: [{ id: 7, part: 0, url: "https://maps.apple.com/?q=cafe", domain: "maps.apple.com", title: "Cafe", site_name: null }] }),
      message(2, { event: "PhotoChanged", body: null }),
      message(3, { reactions: [{ part: 0, kind: "Like", emoji: null, from_me: true, sender: null }] }),
    ],
    focus: 1,
  });
  commands.loadTimeline.mockResolvedValue({ messages: [], next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  offeredLast(["Heart", "Thumbs up", "✅", "Add Emoji as Tapback", "Reply…", "Copy", "Show Times"]);
  commands.getMessageActions.mockResolvedValue(["Heart", "Thumbs up", "✅", "Add Emoji as Tapback", "Reply…", "Copy", "Show Times"]);
  commands.performMessageAction.mockResolvedValue(null);
  const writeText = vi.fn(async () => {});
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  const press = (key: string) => fireEvent.keyDown(document.activeElement!, { key, code: key });
  const selected = () => document.activeElement?.closest("[data-message]")?.getAttribute("data-message") ?? null;
  const choose = async (name: string) => fireEvent.click(await screen.findByRole("menuitem", { name }));
  renderTimeline();
  act(() => openAtMessage(1, 1));
  await waitFor(() => expect(texts()).toHaveLength(3));
  // The message opened at (search's Enter) is selected and focused, so Return opens its menu at once.
  expect(selected()).toBe("1");

  // The composer's ↑ selects the newest message; ↑ and ↓ then step over the group event.
  act(() => selectLatestMessage());
  expect(selected()).toBe("3");
  press("ArrowUp");
  expect(selected()).toBe("1");
  // ↑ into the message before lands on its last part, the link card, and that is the one ⌘Return opens.
  expect(document.activeElement).toBe(document.querySelector('[data-message="1"] [data-part="l7"]'));
  expect(document.querySelector('[aria-current][data-message="1"]')).toBeTruthy();
  fireEvent.keyDown(document.activeElement!, { key: "Enter", code: "Enter", metaKey: true });
  expect(commands.openLink).toHaveBeenCalledWith(7);
  // The text has no link or attachment, so ⌘Return does nothing there.
  press("ArrowUp");
  expect(document.activeElement).toBe(document.querySelector('[data-message="1"] [data-part="text"]'));
  fireEvent.keyDown(document.activeElement!, { key: "Enter", code: "Enter", metaKey: true });
  expect(commands.openLink).toHaveBeenCalledOnce();
  // ↓ steps over the link, then to the next message, without a menu.
  press("ArrowDown");
  press("ArrowDown");
  expect(selected()).toBe("3");
  fireEvent.keyDown(document.activeElement!, { key: "Enter", code: "Enter", metaKey: true });
  expect(commands.openLink).toHaveBeenCalledOnce();
  expect(screen.queryByRole("menu")).toBeNull();

  // ↓ past the newest returns to the composer, which ends the selection; its ↑ selects the newest again.
  const composer = document.body.appendChild(document.createElement("textarea"));
  const unregisterFocus = registerCommand({ id: "composer.focus", title: "Focus Composer", scope: "global", run: () => composer.focus() });
  // A held Escape, as one still down after closing the menu, stays on the message.
  fireEvent.keyDown(document.activeElement!, { key: "Escape", code: "Escape", repeat: true });
  expect(selected()).toBe("3");
  press("ArrowDown");
  expect(document.activeElement).toBe(composer);
  expect(document.querySelector('[aria-current][data-message="3"]')).toBeNull();
  act(() => selectLatestMessage());
  expect(selected()).toBe("3");
  unregisterFocus();
  composer.remove();

  // ← moves to the selected conversation in the list, which ends the selection.
  const list = document.body.appendChild(document.createElement("div"));
  list.innerHTML = '<div role="listbox" aria-label="Conversations"><div role="option" aria-selected="true" tabindex="-1"></div></div>';
  press("ArrowLeft");
  expect(document.activeElement).toBe(list.querySelector('[role="option"]'));
  expect(document.querySelector('[aria-current][data-message="3"]')).toBeNull();
  list.remove();
  act(() => selectLatestMessage());

  // Return brings the message into view and opens the menu with what Messages offers, focused on its
  // first item; arrows move as it is drawn (← and → along a row of tapbacks, ↑ and ↓ between rows,
  // wrapping), and Return chooses a tapback, which runs in Messages.
  const row = document.activeElement;
  press("Enter");
  expect(scrollIntoView.mock.contexts).toEqual([row]);
  expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
  const menu = await screen.findByRole("menu", { name: "Message actions" });
  const items = () => within(menu).getAllByRole("menuitem").map((item) => item.getAttribute("aria-label") ?? item.textContent);
  await waitFor(() => expect(items()).toEqual(["Heart", "Thumbs up", "✅", "Add Emoji as Tapback", "Reply…", "Copy", "Show Times"]));
  expect(commands.getMessageActions).toHaveBeenCalledWith("guid-3");
  const focused = () => document.activeElement?.getAttribute("aria-label") ?? document.activeElement?.textContent;
  await waitFor(() => expect(focused()).toBe("Heart"));
  const steps = ["ArrowLeft", "ArrowRight", "ArrowRight", "ArrowDown", "ArrowDown", "ArrowUp", "ArrowUp", "ArrowUp", "ArrowDown", "ArrowRight"];
  expect(steps.map((key) => (press(key), focused()))).toEqual(["Heart", "Thumbs up", "Thumbs up", "Add Emoji as Tapback", "Reply…", "✅", "Heart", "Show Times", "Heart", "Thumbs up"]);
  expect(selected()).toBeNull();
  press("Enter");
  fireEvent.keyUp(document.activeElement!, { key: "Enter", code: "Enter" });
  expect(commands.performMessageAction).toHaveBeenCalledWith("guid-3", "Thumbs up");
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  expect(selected()).toBe("3");
  // A Return still held does not open the menu again.
  fireEvent.keyDown(document.activeElement!, { key: "Enter", code: "Enter", repeat: true });
  expect(screen.queryByRole("menu")).toBeNull();

  // Copy and Show Times happen here; Show Times becomes Hide Times.
  press("Enter");
  await choose("Copy");
  expect(writeText).toHaveBeenCalledWith("message 3");
  const times = () => document.querySelectorAll("[data-message] time").length;
  const before = times();
  press("Enter");
  await choose("Show Times");
  await waitFor(() => expect(times()).toBe(before + 2));
  press("Enter");
  expect(await screen.findByRole("menuitem", { name: "Hide Times" })).toBeTruthy();
  press("Escape");
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  await waitFor(() => expect(selected()).toBe("3"));

  // A secondary click opens the menu of the message clicked; a refused action explains itself.
  commands.performMessageAction.mockRejectedValueOnce({ code: "sending.accessibility_denied", retryable: false });
  fireEvent.contextMenu(document.querySelector('[data-message="1"]')!);
  await choose("Heart");
  expect(commands.performMessageAction).toHaveBeenLastCalledWith("guid-1", "Heart");
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  expect((await screen.findByRole("alert")).textContent).toContain("Privacy & Security → Accessibility");
  expect(commands.requestAccessibility).toHaveBeenCalledOnce();
});

it("selects a message's text, attachments, and links one at a time, and ⌘Return opens the one selected", async () => {
  commands.getConversation.mockResolvedValue(summary(1));
  commands.messageContext.mockResolvedValue({
    conversation: summary(1),
    messages: [
      message(1, { attachments: [attachment(5, "Available", "photo.jpg")], links: [{ id: 7, part: 0, url: "https://example.com/a", domain: "example.com", title: "Example", site_name: null }] }),
      message(2, { body: null, attachments: [attachment(6, "Available", "clip.mov")] }),
    ],
    focus: 1,
  });
  commands.loadTimeline.mockResolvedValue({ messages: [], next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  commands.getThumbnail.mockResolvedValue({ Ready: { path: "/thumbnails/abc.png" } });
  const press = (key: string, extra: object = {}) => fireEvent.keyDown(document.activeElement!, { key, code: key, ...extra });
  const shaded = () => [...document.querySelectorAll("[data-focused]")].map((element) => element.getAttribute("data-part"));
  renderTimeline();
  act(() => openAtMessage(1, 1));
  await waitFor(() => expect(texts()).toHaveLength(2));
  // The message opened at starts on its text, and only its text is shaded.
  expect(shaded()).toEqual(["text"]);

  press("ArrowDown");
  expect(document.activeElement).toBe(document.querySelector('[data-part="a5"]'));
  expect(shaded()).toEqual(["a5"]);
  press("Enter", { metaKey: true });
  expect(commands.openAttachment).toHaveBeenCalledWith(5);

  press("ArrowDown");
  expect(document.activeElement).toBe(document.querySelector('[data-part="l7"]'));
  expect(shaded()).toEqual(["l7"]);
  press("Enter", { metaKey: true });
  expect(commands.openLink).toHaveBeenCalledWith(7);

  // A message with only an attachment has that one part, and ↑ returns to the previous message's link.
  press("ArrowDown");
  expect(document.activeElement).toBe(document.querySelector('[data-message="2"] [data-part="a6"]'));
  expect(shaded()).toEqual(["a6"]);
  press("Enter", { metaKey: true });
  expect(commands.openAttachment).toHaveBeenCalledWith(6);
  press("ArrowUp");
  expect(document.activeElement).toBe(document.querySelector('[data-part="l7"]'));
  expect(commands.openAttachment).toHaveBeenCalledTimes(2);
  expect(commands.openLink).toHaveBeenCalledOnce();
});

it("replies and adds any emoji here, never in Messages' own interface", async () => {
  commands.getConversation.mockResolvedValue(summary(1));
  commands.messageContext.mockResolvedValue({ conversation: summary(1), messages: [message(1), message(2)], focus: 1 });
  commands.loadTimeline.mockResolvedValue({ messages: [], next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  offeredLast(["Heart", "🇯🇵", "1️⃣", "Add Emoji as Tapback", "Reply…", "Copy"]);
  commands.getMessageActions.mockResolvedValue(["Heart", "🇯🇵", "1️⃣", "Add Emoji as Tapback", "Reply…", "Copy"]);
  commands.tapbackEmoji.mockResolvedValueOnce(null).mockRejectedValueOnce({ code: "sending.action_unavailable", retryable: false });
  // WebKit keeps focus out of what an open menu hides from the rest of the window; jsdom only marks it.
  const composer = document.body.appendChild(document.createElement("textarea"));
  const unregisterFocus = registerCommand({ id: "composer.focus", title: "Focus Composer", scope: "global", run: () => composer.hasAttribute("aria-hidden") || composer.focus() });
  const choose = async (name: string) => fireEvent.click(await screen.findByRole("menuitem", { name }));
  const selected = () => document.activeElement?.closest("[data-message]")?.getAttribute("data-message") ?? null;
  renderTimeline();
  act(() => openAtMessage(1, 1));
  await waitFor(() => expect(texts()).toHaveLength(2));

  // Add Emoji as Tapback opens Supermessage's picker on the message; the emoji chosen there is left
  // through Messages in the background, and focus returns to the message. The menu opens under the
  // bubble, and the picker in its place. A flag and a keycap sit with Messages' other recent emoji.
  const side = (overlay: HTMLElement) => overlay.closest("[data-placement]")!.getAttribute("data-placement");
  fireEvent.contextMenu(document.querySelector('[data-message="2"]')!);
  expect(side(await screen.findByRole("menu"))).toBe("bottom");
  const recent = () => within(screen.getByRole("group", { name: "Recent emoji" })).getAllByRole("menuitem");
  await waitFor(() => expect(recent().map((item) => item.getAttribute("aria-label"))).toEqual(["🇯🇵", "1️⃣", "Add Emoji as Tapback"]));
  await choose("Add Emoji as Tapback");
  const search = await screen.findByRole("searchbox", { name: "Search emoji" });
  expect(side(search)).toBe("bottom");
  expect(document.querySelector('[aria-current][data-message="2"]')).toBeTruthy();
  fireEvent.change(search, { target: { value: "party popper" } });
  fireEvent.click(await screen.findByRole("option", { name: "party popper" }));
  expect(commands.tapbackEmoji).toHaveBeenCalledWith("guid-2", "🎉");
  await waitFor(() => expect(screen.queryByRole("searchbox")).toBeNull());
  await waitFor(() => expect(selected()).toBe("2"));

  // An emoji Messages refuses explains itself; Escape closes the picker without choosing. Both open
  // above a bubble with no room for the picker under it.
  const bubble = document.querySelector<HTMLElement>('[data-message="2"] [data-bubble]')!;
  const rect = vi.spyOn(bubble, "getBoundingClientRect").mockReturnValue(new DOMRect(0, window.innerHeight - 100, 200, 40));
  fireEvent.contextMenu(document.querySelector('[data-message="2"]')!);
  expect(side(await screen.findByRole("menu"))).toBe("top");
  await choose("Add Emoji as Tapback");
  expect(side(await screen.findByRole("searchbox", { name: "Search emoji" }))).toBe("top");
  rect.mockRestore();
  fireEvent.change(await screen.findByRole("searchbox", { name: "Search emoji" }), { target: { value: "unicorn" } });
  fireEvent.click(await screen.findByRole("option", { name: "unicorn" }));
  expect((await screen.findByRole("alert")).textContent).toBe("Messages can't do that for this message.");
  fireEvent.contextMenu(document.querySelector('[data-message="2"]')!);
  await choose("Add Emoji as Tapback");
  fireEvent.keyDown(await screen.findByRole("searchbox", { name: "Search emoji" }), { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("searchbox")).toBeNull());
  expect(commands.tapbackEmoji).toHaveBeenCalledTimes(2);

  // Reply… shows the message's thread, as in Messages, for the composer to answer in: the message is
  // there at once, before the thread is read, raised out of the conversation, which is left without it.
  commands.loadThread.mockReturnValue(new Promise(() => {}));
  fireEvent.contextMenu(document.querySelector('[data-message="1"]')!);
  await choose("Reply…");
  await waitFor(() => expect(getSelection()).toMatchObject({ thread: "guid-1", compose: true }));
  const ids = (selector: string) => [...document.querySelectorAll(selector)].map((row) => row.getAttribute("data-message"));
  expect(ids('[data-thread="raised"] [data-message]')).toEqual(["1"]);
  expect(ids("[inert] [data-lifted]")).toEqual(["1"]);
  expect(commands.performMessageAction).not.toHaveBeenCalled();
  // Showing another conversation ends the reply.
  act(() => selectConversation(2));
  expect(getSelection().thread).toBeNull();
  act(() => focusComposer(false));
  unregisterFocus();
  composer.remove();
});

it("edits a message's text in its bubble, and sends the edit through Messages only once it is saved", async () => {
  commands.getConversation.mockResolvedValue(summary(1));
  commands.messageContext.mockResolvedValue({ conversation: summary(1), messages: [message(1), message(2, { from_me: true, sender: null })], focus: 1 });
  commands.loadTimeline.mockResolvedValue({ messages: [], next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  commands.getMessageActions.mockResolvedValue(["Heart", "Reply…", "Edit", "Copy"]);
  // Each edit waits for Messages until it is settled here.
  let settle: { resolve: (value: null) => void; reject: (error: unknown) => void };
  commands.editMessage.mockImplementation(() => new Promise((resolve, reject) => (settle = { resolve, reject })));
  const selected = () => document.activeElement?.closest("[data-message]")?.getAttribute("data-message") ?? null;
  const edit = async () => {
    fireEvent.contextMenu(document.querySelector('[data-message="2"]')!);
    fireEvent.click(await screen.findByRole("menuitem", { name: "Edit" }));
    const field = await screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Edit message" });
    await waitFor(() => expect(document.activeElement).toBe(field));
    return field;
  };
  renderTimeline();
  act(() => openAtMessage(1, 1));
  await waitFor(() => expect(texts()).toHaveLength(2));

  // Edit turns the bubble into a field holding its text, with the caret after it; nothing runs in Messages yet.
  let field = await edit();
  expect([field.value, field.selectionStart]).toEqual(["message 2", 9]);
  expect(document.querySelector('[data-message="2"] p')).toBeNull();
  // Its keys are its own: ← moves the caret and a held Return, the one that chose Edit, sends nothing.
  fireEvent.keyDown(field, { key: "ArrowLeft" });
  fireEvent.keyDown(field, { key: "Enter", repeat: true });
  fireEvent.contextMenu(field);
  expect(screen.queryByRole("menu")).toBeNull();
  expect(document.activeElement).toBe(field);
  // Escape ends the edit with the message as it was, and selected again.
  fireEvent.change(field, { target: { value: "never sent" } });
  fireEvent.keyDown(field, { key: "Escape" });
  await waitFor(() => expect(selected()).toBe("2"));
  expect(texts()[1]).toBe("message 2");

  // Return sends the edit; until Messages has taken it the text is read-only and its buttons are off.
  field = await edit();
  fireEvent.change(field, { target: { value: " " } });
  fireEvent.keyDown(field, { key: "Enter" });
  fireEvent.change(field, { target: { value: "message two" } });
  fireEvent.keyDown(field, { key: "Enter" });
  expect(commands.editMessage).toHaveBeenCalledExactlyOnceWith("guid-2", "message two");
  await waitFor(() => expect(field.readOnly).toBe(true));
  expect(screen.getByRole("button", { name: "Send edit" })).toHaveProperty("disabled", true);
  fireEvent.keyDown(field, { key: "Enter" });
  fireEvent.keyDown(field, { key: "Escape" });
  expect(commands.editMessage).toHaveBeenCalledOnce();
  expect(document.activeElement).toBe(field);
  await act(async () => settle.resolve(null));
  await waitFor(() => expect(screen.queryByRole("textbox")).toBeNull());
  expect(selected()).toBe("2");

  // An edit Messages refuses stays in its field, explained, to be sent again or cancelled; one that
  // changes nothing ends without Messages.
  field = await edit();
  fireEvent.change(field, { target: { value: "too late" } });
  fireEvent.click(screen.getByRole("button", { name: "Send edit" }));
  await act(async () => settle.reject({ code: "sending.action_unavailable", retryable: false }));
  expect((await screen.findByRole("alert")).textContent).toBe("Messages can't do that for this message.");
  expect([field.value, field.readOnly]).toEqual(["too late", false]);
  fireEvent.click(screen.getByRole("button", { name: "Cancel edit" }));
  await waitFor(() => expect(screen.queryByRole("textbox")).toBeNull());
  field = await edit();
  fireEvent.keyDown(field, { key: "Enter" });
  await waitFor(() => expect(screen.queryByRole("textbox")).toBeNull());
  expect(commands.editMessage).toHaveBeenCalledTimes(2);
  expect(commands.performMessageAction).not.toHaveBeenCalled();
});

it("types an emoji shortcut's emoji in a text field, or leaves it as a tapback on the selected message", async () => {
  commands.getConversation.mockResolvedValue(summary(1));
  commands.messageContext.mockResolvedValue({ conversation: summary(1), messages: [message(1), message(2)], focus: 1 });
  commands.loadTimeline.mockResolvedValue({ messages: [], next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  commands.tapbackEmoji.mockReset().mockResolvedValue(null);
  queryClient.setQueryData(settingsQuery.queryKey, { favorite_emoji: ["😂", null, null, null, null, null, null, null, null, "👍"] } as never);
  const press = (target: Element, key: string, repeat = false) => fireEvent.keyDown(target, { key, code: `Digit${key}`, metaKey: true, ctrlKey: true, repeat });
  // jsdom has no editing commands; WebKit's insertText types at the caret, over the selection, and ⌘Z undoes it.
  const execCommand = vi.fn(() => true);
  document.execCommand = execCommand;
  renderTimeline();
  act(() => openAtMessage(1, 2));
  await waitFor(() => expect(document.activeElement?.closest("[data-message]")?.getAttribute("data-message")).toBe("2"));

  // ⌃⌘1 and ⌃⌘0 leave their emoji on the selected message, once however long held; a shortcut with no emoji does nothing.
  press(document.activeElement!, "1");
  press(document.activeElement!, "1", true);
  press(document.activeElement!, "0");
  press(document.activeElement!, "2");
  expect(commands.tapbackEmoji.mock.calls).toEqual([
    ["guid-2", "😂"],
    ["guid-2", "👍"],
  ]);

  // In a text field it is typed as a key would; never in a read-only one.
  const field = document.body.appendChild(document.createElement("textarea"));
  field.focus();
  press(field, "1");
  expect(execCommand.mock.calls).toEqual([["insertText", false, "😂"]]);
  field.readOnly = true;
  press(field, "1");
  expect(execCommand).toHaveBeenCalledTimes(1);
  // Focus outside the timeline leaves no tapback.
  field.remove();
  press(document.body, "1");
  expect(commands.tapbackEmoji).toHaveBeenCalledTimes(2);
});

it("shows a tapback on its bubble the moment it is left, until the store holds it or Messages did not leave it", async () => {
  const theirs = { part: 0, kind: "Love" as const, emoji: null, from_me: false, sender: alex };
  const mine = (emoji: string | null) => ({ part: 0, kind: emoji === null ? ("Love" as const) : ("Emoji" as const), emoji, from_me: true, sender: null });
  commands.getConversation.mockResolvedValue(summary(1));
  commands.messageContext.mockResolvedValue({ conversation: summary(1), messages: [message(1), message(2, { reactions: [theirs] })], focus: 2 });
  commands.loadTimeline.mockResolvedValue({ messages: [], next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  commands.getMessageActions.mockResolvedValue(["Heart", "Add Emoji as Tapback", "Copy"]);
  commands.performMessageAction.mockResolvedValue(null);
  queryClient.setQueryData(settingsQuery.queryKey, { favorite_emoji: ["😂", "🎉", null, null, null, null, null, null, null, null] } as never);
  // Messages answers each emoji when the test has it answer.
  const answers: { resolve: (value: null) => void; reject: (error: unknown) => void }[] = [];
  commands.tapbackEmoji.mockReset().mockImplementation(() => new Promise((resolve, reject) => answers.push({ resolve, reject })));
  const press = (key: string) => fireEvent.keyDown(document.activeElement!, { key, code: `Digit${key}`, metaKey: true, ctrlKey: true });
  const shown = () => [...document.querySelectorAll('[data-message="2"] [aria-label="Reactions"] li')].map((item) => `${item.getAttribute("aria-label")}${item.hasAttribute("data-fresh") ? ", fresh" : ""}`);
  // What the store holds for the message, as the timeline reads it after an import; the cache tells its readers a moment later.
  const stores = (reactions: MessageView["reactions"]) =>
    act(async () => {
      queryClient.setQueryData<InfiniteData<TimelinePage>>(
        timelineKey(1),
        (data) => data && { ...data, pages: data.pages.map((page) => ({ ...page, messages: page.messages.map((stored) => (stored.id === 2 ? { ...stored, reactions } : stored)) })) },
      );
      await new Promise((told) => setTimeout(told, 5));
    });
  const heart = async () => {
    fireEvent.contextMenu(document.querySelector('[data-message="2"]')!);
    fireEvent.click(await screen.findByRole("menuitem", { name: "Heart" }));
  };
  renderTimeline();
  act(() => openAtMessage(1, 2));
  await waitFor(() => expect(document.activeElement?.closest("[data-message]")?.getAttribute("data-message")).toBe("2"));
  expect(shown()).toEqual(["Alex Kim: ❤️"]);

  // ⌃⌘1 shows its emoji as the reader's own before Messages has answered; ⌃⌘2 right after takes its place.
  press("1");
  await waitFor(() => expect(shown()).toEqual(["Alex Kim: ❤️", "You: 😂, fresh"]));
  press("2");
  await waitFor(() => expect(shown()).toEqual(["Alex Kim: ❤️", "You: 🎉, fresh"]));
  // Messages leaves the first and the store reads it, while the second is still on its way: the second stays.
  await act(async () => answers[0]!.resolve(null));
  await stores([theirs, mine("😂")]);
  expect(shown()).toEqual(["Alex Kim: ❤️", "You: 🎉, fresh"]);
  // Messages leaves the second, which stays until the store holds it; the store's then takes its place.
  await act(async () => answers[1]!.resolve(null));
  await stores([theirs, mine("😂")]);
  expect(shown()).toEqual(["Alex Kim: ❤️", "You: 🎉, fresh"]);
  await stores([theirs, mine("🎉")]);
  expect(shown()).toEqual(["Alex Kim: ❤️", "You: 🎉"]);
  expect(screen.queryByRole("alert")).toBeNull();

  // The emoji the message has from the reader stays as it is: Messages is still asked, and keeps it.
  press("2");
  await act(async () => answers[2]!.resolve(null));
  expect(shown()).toEqual(["Alex Kim: ❤️", "You: 🎉"]);

  // One Messages did not leave is taken off again, and the reader is told.
  press("1");
  await waitFor(() => expect(shown()).toEqual(["Alex Kim: ❤️", "You: 😂, fresh"]));
  await act(async () => answers[3]!.reject({ code: "sending.message_not_shown", retryable: true }));
  await waitFor(() => expect(shown()).toEqual(["Alex Kim: ❤️", "You: 🎉"]));
  expect(screen.getByRole("alert").textContent).toBe("Messages didn't open this message. Please try again.");

  // A tapback of the menu shows at once too, and chosen again on the message that has it, is taken off at once.
  await heart();
  await waitFor(() => expect(shown()).toEqual(["Alex Kim: ❤️", "You: ❤️, fresh"]));
  await stores([theirs, mine(null)]);
  expect(shown()).toEqual(["Alex Kim: ❤️", "You: ❤️"]);
  await heart();
  await waitFor(() => expect(shown()).toEqual(["Alex Kim: ❤️"]));
  expect(commands.performMessageAction.mock.calls).toEqual([
    ["guid-2", "Heart"],
    ["guid-2", "Heart"],
  ]);
});

it("shows the emoji shortcuts that would act, with their keys, as soon as ⌃⌘ is held", async () => {
  commands.getConversation.mockResolvedValue(summary(1));
  commands.messageContext.mockResolvedValue({ conversation: summary(1), messages: [message(1), message(2)], focus: 1 });
  commands.loadTimeline.mockResolvedValue({ messages: [], next: null });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  queryClient.setQueryData(settingsQuery.queryKey, { favorite_emoji: ["😂", null, "🎉", null, null, null, null, null, null, "👍"] } as never);
  render(
    <Providers>
      <section data-region="timeline">
        <Timeline />
      </section>
      <EmojiShortcutHints />
    </Providers>,
  );
  const hints = () => screen.queryByRole("status", { name: "Emoji shortcuts" });
  const hold = (target: Element) => {
    fireEvent.keyDown(target, { key: "Control", ctrlKey: true });
    fireEvent.keyDown(target, { key: "Meta", ctrlKey: true, metaKey: true });
  };
  const release = (target: Element) => fireEvent.keyUp(target, { key: "Meta", ctrlKey: true });

  // With nothing for them to act on, holding shows nothing.
  await waitFor(() => expect(screen.getByRole("list")).toBeTruthy());
  act(() => (document.activeElement as HTMLElement).blur());
  hold(document.body);
  expect(hints()).toBeNull();
  release(document.body);

  act(() => openAtMessage(1, 2));
  await waitFor(() => expect(document.activeElement?.closest("[data-message]")).toBeTruthy());
  const row = document.activeElement!;
  // They show at once, each set slot by its key, stay through a key pressed with ⌃⌘, and go with another modifier or when ⌘ is let go.
  hold(row);
  expect([...hints()!.querySelectorAll("[aria-label]")].map((hint) => hint.getAttribute("aria-label"))).toEqual(["1 😂", "3 🎉", "0 👍"]);
  fireEvent.keyDown(row, { key: "1", code: "Digit1", ctrlKey: true, metaKey: true, repeat: true });
  expect(hints()).toBeTruthy();
  fireEvent.keyDown(row, { key: "Shift", ctrlKey: true, metaKey: true, shiftKey: true });
  expect(hints()).toBeNull();
  fireEvent.keyUp(row, { key: "Shift", ctrlKey: true, metaKey: true });
  expect(hints()).toBeTruthy();
  release(row);
  expect(hints()).toBeNull();
});

it("shows a thread over its conversation, selects within it, and closes back to the message it was opened from", async () => {
  const reply = (id: number) => message(id, { replies: 2, reply_to: { guid: "guid-1", message: 1, preview: "message 1" } });
  commands.getConversation.mockResolvedValue(summary(5));
  commands.loadTimeline.mockResolvedValue({ messages: [reply(4), reply(3), message(2), message(1, { replies: 2 })], next: null });
  commands.loadThread.mockResolvedValue([message(1, { replies: 2 }), reply(3), reply(4)]);
  const press = (key: string) => fireEvent.keyDown(document.activeElement!, { key, code: key });
  const selected = () => document.activeElement?.closest("[data-message]")?.getAttribute("data-message") ?? null;
  const thread = () => document.querySelector<HTMLElement>("[data-thread]");
  const shown = () => [...thread()!.querySelectorAll("[data-bubble]")].map((bubble) => bubble.parentElement!.textContent);
  renderTimeline();
  act(() => selectConversation(5));
  // The original counts its replies, and so does the quote over a reply that does not follow it.
  await waitFor(() => expect(texts()).toEqual(["message 12 Replies", "message 2", "message 12 Repliesmessage 3", "message 4"]));

  // → shows the thread of the selected message: its original and replies alone, with nothing linking on.
  act(() => selectLatestMessage());
  press("ArrowRight");
  await waitFor(() => expect(shown()).toEqual(["message 1", "message 3", "message 4"]));
  expect(commands.loadThread).toHaveBeenCalledExactlyOnceWith(5, "guid-1");
  expect(getSelection()).toMatchObject({ thread: "guid-1", compose: true });
  expect(document.querySelector("[inert]")).toBe(document.querySelectorAll('[role="list"]')[0]!.parentElement);

  // The composer's ↑, ↑ and ↓ select in the thread, where → shows nothing further; Escape closes it,
  // back to the message it was opened from.
  act(() => selectLatestMessage());
  press("ArrowUp");
  expect([selected(), thread()!.contains(document.activeElement)]).toEqual(["3", true]);
  press("ArrowRight");
  expect(getSelection().thread).toBe("guid-1");
  press("Escape");
  expect([thread(), getSelection().thread, document.querySelector("[inert]")]).toEqual([null, null, null]);
  await waitFor(() => expect(selected()).toBe("4"));

  // A click on a count shows its thread; one on a bubble there keeps it, and one beside them closes it.
  fireEvent.click(screen.getAllByRole("button", { name: "2 Replies" })[0]!);
  await waitFor(() => expect(shown()).toHaveLength(3));
  fireEvent.click(thread()!.querySelector("[data-bubble] p")!);
  expect(thread()).not.toBeNull();
  fireEvent.click(thread()!.querySelector("[data-message]")!);
  expect(thread()).toBeNull();

  // Opening the conversation at a message shows that message, not the thread.
  commands.messageContext.mockResolvedValue({ conversation: summary(5), messages: [message(2)], focus: 2 });
  commands.loadTimelineNewer.mockResolvedValue({ messages: [], next: null });
  fireEvent.click(screen.getAllByRole("button", { name: "2 Replies" })[0]!);
  await waitFor(() => expect(thread()).not.toBeNull());
  act(() => openAtMessage(5, 2));
  expect(thread()).toBeNull();
  act(() => selectConversation(2));
  act(() => selectConversation(5));
  await screen.findAllByRole("button", { name: "2 Replies" });

  // A thread whose messages are all gone closes.
  commands.loadThread.mockResolvedValue([]);
  fireEvent.click(screen.getAllByRole("button", { name: "2 Replies" })[0]!);
  await waitFor(() => expect(thread()).not.toBeNull());
  await act(() => queryClient.invalidateQueries({ queryKey: ["conversations", "load_thread", 5] }));
  await waitFor(() => expect(thread()).toBeNull());
  act(() => focusComposer(false));
});
