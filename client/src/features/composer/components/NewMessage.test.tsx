import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Providers, queryClient } from "../../../app/providers";
import type { ConversationSummary_Serialize as ConversationSummary, RecipientSuggestion_Serialize as Recipient } from "../../../bindings";
import { getSelection, selectConversation, startNewMessage } from "../../conversations/selection";
import { summary } from "../../conversations/testing";
import { NewMessage } from "./NewMessage";
import { MAX_RECIPIENTS, toAddress } from "./Recipients";

const { commands, listeners } = vi.hoisted(() => ({
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
  commands: {
    suggestRecipients: vi.fn<(query: string, limit: number) => Promise<Recipient[]>>(),
    findConversation: vi.fn<(addresses: string[]) => Promise<ConversationSummary | null>>(),
    startConversation: vi.fn(),
    prepareConversation: vi.fn(async () => null),
    listOperations: vi.fn(async () => []),
    loadTimeline: vi.fn(async () => ({ messages: [], older: null, newer: null })),
    sendMessage: vi.fn(),
    getAutomationStatus: vi.fn(async () => "Granted"),
    requestAutomation: vi.fn(),
    requestAccessibility: vi.fn(async () => false),
  },
}));
vi.mock("../../../bindings", () => ({
  commands,
  events: Object.fromEntries(
    ["assistantChanged", "assistantDelta", "assistantModelChanged", "menuCommandSelected", "messageStoreChanged", "messageStoreCoverageChanged", "messageStoreReset", "sendingOperationChanged", "settingsChanged", "sourceStatusChanged", "thumbnailReady", "updateAvailable"].map((name) => [
      name,
      {
        listen: async (listener: (event: { payload: unknown }) => void) => {
          listeners.set(name, listener);
          return () => {};
        },
      },
    ]),
  ),
}));

const alex: Recipient = { address: "+15555550101", name: "Alex Kim" };

beforeEach(() => {
  commands.suggestRecipients.mockImplementation(async (query) => ("alex".startsWith(query.toLowerCase()) ? [alex] : []));
  commands.findConversation.mockResolvedValue(null);
  commands.startConversation.mockResolvedValue(null);
  commands.sendMessage.mockResolvedValue(null);
  act(() => selectConversation(3));
  act(() => startNewMessage());
  render(
    <Providers>
      <NewMessage />
    </Providers>,
  );
});

afterEach(() => {
  cleanup();
  queryClient.clear();
  vi.clearAllMocks();
});

const to = () => screen.getByRole("textbox", { name: "To" }) as HTMLInputElement;
const message = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
const recipients = () => within(screen.getByRole("list", { name: "Recipients" })).queryAllByRole("button").map((b) => b.textContent);
const type = (field: HTMLElement, text: string) => fireEvent.change(field, { target: { value: text } });
const key = (field: HTMLElement, key: string) => fireEvent.keyDown(field, { key });

async function add(text: string, choice: RegExp | string = text): Promise<void> {
  type(to(), text);
  fireEvent.click(await screen.findByRole("option", { name: choice }));
}

async function write(body: string): Promise<void> {
  type(message(), body);
  key(message(), "Enter");
}

it("takes numbers and email addresses as sending does", () => {
  expect(toAddress(" +1 (555) 555-0101 ")).toBe("+15555550101");
  expect(toAddress("Sam@Example.com")).toBe("sam@example.com");
  for (const text of ["", "Alex", "12", "a@b,c@d", "1234567890123456"]) expect(toAddress(text)).toBeNull();
});

it("adds contacts by name, numbers as typed, each once, and Backspace takes the last off", async () => {
  expect(document.activeElement).toBe(to());
  await add("Al", /Alex Kim/);
  expect(commands.suggestRecipients).toHaveBeenLastCalledWith("Al", 8);
  await add("+1 (555) 555-0199", "+1 (555) 555-0199");
  type(to(), "alex");
  expect(await screen.findByRole("option", { name: /Alex Kim/ }).catch(() => null)).toBeNull();
  type(to(), "");
  expect(recipients()).toEqual(["Alex Kim", "+1 (555) 555-0199"]);
  key(to(), "Backspace");
  expect(recipients()).toEqual(["Alex Kim"]);
  fireEvent.click(screen.getByRole("button", { name: "Remove Alex Kim" }));
  expect(recipients()).toEqual([]);
});

it("holds at most 31 people, 32 with the reader", async () => {
  for (let n = 0; n < MAX_RECIPIENTS + 1; n++) {
    type(to(), `+1555555${String(n).padStart(4, "0")}`);
    key(to(), ",");
  }
  expect(recipients()).toHaveLength(MAX_RECIPIENTS);
  expect(screen.getByRole("status").textContent).toBe("A conversation can have up to 32 people, including you.");
  await write("Hi all");
  await waitFor(() => expect(commands.startConversation).toHaveBeenCalled());
  expect(commands.startConversation.mock.lastCall![0]).toHaveLength(MAX_RECIPIENTS);
});

it("shows the message at once, starts the conversation through Messages, and shows it as soon as the store has it", async () => {
  await add("Al", /Alex Kim/);
  type(to(), "sam@example.com");
  let started = (_: null) => {};
  commands.startConversation.mockReturnValue(new Promise((resolve) => (started = resolve)));
  await write("Hello there");
  // Before any command has answered, the message is a bubble and out of the field.
  expect(screen.getByText("Hello there").closest("[data-bubble]")).not.toBeNull();
  expect(message().value).toBe("");
  await waitFor(() => expect(commands.startConversation).toHaveBeenCalledWith(["+15555550101", "sam@example.com"], "Hello there"));
  await act(async () => started(null));
  expect(getSelection().newMessage).toBe(true);
  // No clock is waited on: the store's next change brings the conversation.
  commands.findConversation.mockResolvedValue(summary(9));
  act(() => listeners.get("messageStoreChanged")!({ payload: { conversations: [9] } }));
  await waitFor(() => expect(getSelection().conversation).toBe(9));
  expect(getSelection().newMessage).toBe(false);
  expect(commands.loadTimeline).toHaveBeenCalled();
});

it("has Messages show its New Message while the message is written, once for each choice of people with no conversation", async () => {
  await add("Al", /Alex Kim/);
  fireEvent.focus(message());
  await waitFor(() => expect(commands.prepareConversation).toHaveBeenCalledWith(["+15555550101"]));
  fireEvent.focus(message());
  type(to(), "sam@example.com");
  commands.findConversation.mockResolvedValue(summary(4));
  fireEvent.focus(message());
  await waitFor(() => expect(commands.findConversation).toHaveBeenLastCalledWith(["+15555550101", "sam@example.com"]));
  expect(commands.prepareConversation).toHaveBeenCalledTimes(1);
});

it("sends into the conversation those people already have", async () => {
  await add("Al", /Alex Kim/);
  commands.findConversation.mockResolvedValue(summary(4, { key: "dm:+15555550101" }));
  await write("Hi");
  await waitFor(() => expect(commands.sendMessage).toHaveBeenCalledWith(expect.any(String), "dm:+15555550101", "Hi"));
  expect(commands.startConversation).not.toHaveBeenCalled();
  expect(getSelection().conversation).toBe(4);
});

it("keeps the message when Messages does not start the conversation", async () => {
  await add("Al", /Alex Kim/);
  commands.startConversation.mockRejectedValue({ code: "sending.action_unavailable" });
  await write("Hello");
  expect((await screen.findByRole("alert")).textContent).toBe("Messages couldn't start this conversation. Nothing was sent.");
  expect(message().value).toBe("Hello");
  expect(screen.queryByText("Hello", { selector: "[data-bubble] *" })).toBeNull();
  expect(getSelection().newMessage).toBe(true);
});

it("goes back to the conversation shown before on Escape with nobody chosen", () => {
  key(to(), "Escape");
  expect(getSelection()).toMatchObject({ conversation: 3, newMessage: false });
});

it("starts with the people it was opened to, the keyboard after them, and sends to them and whoever is chosen next", async () => {
  cleanup();
  act(() => selectConversation(3));
  act(() => startNewMessage([alex]));
  render(
    <Providers>
      <NewMessage />
    </Providers>,
  );
  expect(recipients()).toEqual(["Alex Kim"]);
  expect(document.activeElement).toBe(to());
  type(to(), "sam@example.com");
  await write("Hi both");
  expect(commands.findConversation).toHaveBeenCalledWith(["+15555550101", "sam@example.com"]);
  await waitFor(() => expect(commands.startConversation).toHaveBeenCalledWith(["+15555550101", "sam@example.com"], "Hi both"));
});

it("goes back on Escape while it holds only the people it was opened to", () => {
  cleanup();
  act(() => selectConversation(3));
  act(() => startNewMessage([alex]));
  render(
    <Providers>
      <NewMessage />
    </Providers>,
  );
  key(to(), "Escape");
  expect(getSelection()).toMatchObject({ conversation: 3, newMessage: false });
});
