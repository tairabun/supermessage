import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { MessageView_Serialize as MessageView } from "../../../bindings";
import { Providers, queryClient } from "../../../app/providers";
import { selectConversation } from "../selection";
import { message, summary } from "../testing";
import { ConversationHeader } from "./ConversationHeader";
import { MessageBubble } from "./MessageBubble";

const { commands } = vi.hoisted(() => ({ commands: { getThumbnail: vi.fn(), getConversation: vi.fn(), openLink: vi.fn(async () => null) } }));
vi.mock("../../../bindings", () => ({ commands, events: new Proxy({}, { get: () => ({ listen: async () => () => {} }) }) }));

afterEach(() => {
  cleanup();
  queryClient.clear();
});

const HOUR = 3_600_000;
const sam = { participant: 2, address: "+18585046588", name: null };

/** Renders `messages` as a timeline would and returns each message's row. */
function rows(messages: MessageView[], group = true, onThread?: (message: MessageView) => void) {
  const { container } = render(
    <Providers>
      {messages.map((view, index) => (
        <MessageBubble
          key={view.id}
          message={view}
          previous={messages[index - 1]}
          next={messages[index + 1]}
          group={group}
          oldest={index === 0}
          onThread={onThread && (() => onThread(view))}
        />
      ))}
    </Providers>,
  );
  return [...container.querySelectorAll<HTMLElement>("[data-starts], [data-tail], [data-from-me]")];
}

/** What a row says, without its decorative picture. */
function said(row: HTMLElement) {
  const copy = row.cloneNode(true) as Element;
  copy.querySelectorAll('[aria-hidden="true"]').forEach((element) => element.remove());
  return copy.textContent;
}

it("shows each person a message mentions in bold, in its text", () => {
  const mentions = [
    { start: 7, end: 11, address: "+15555550101" },
    { start: 16, end: 19, address: "+18585046588" },
  ];
  const [row] = rows([message(1, { body: "Héy 👋 Alex and Sam!", mentions })]);
  expect([...row!.querySelectorAll("strong")].map((mention) => mention.textContent)).toEqual(["Alex", "Sam"]);
  expect(row!.querySelector("[data-part=text]")!.textContent).toBe("Héy 👋 Alex and Sam!");
});

it("names a group's sender at the start of their run and shows their picture and a tail at its end", () => {
  const [first, second, other] = rows([message(1), message(2), message(3, { sender: sam })]);
  expect(first!.dataset.starts).toBe("true");
  expect(first!.dataset.tail).toBeUndefined();
  expect(first!.textContent).toBe("Alex Kimmessage 1");
  expect(first!.querySelector('[aria-hidden="true"]')).toBeNull();

  expect(second!.dataset.starts).toBeUndefined();
  expect(second!.dataset.tail).toBe("true");
  expect(second!.querySelector('[aria-hidden="true"]')!.textContent).toBe("AK");

  // No contact name: the number as Messages writes it, and a silhouette instead of initials.
  expect(said(other!)).toBe("+1 (858) 504-6588message 3");
  expect(other!.querySelector("svg")).toBeTruthy();
});

it("shows no names or pictures in a one-to-one conversation or on the user's own messages", () => {
  const [theirs, mine] = rows([message(1), message(2, { from_me: true, sender: null })], false);
  expect(theirs!.textContent).toBe("message 1");
  expect(theirs!.querySelector('[aria-hidden="true"]')).toBeNull();
  expect(mine!.dataset.fromMe).toBe("true");
  expect(mine!.dataset.starts).toBe("true");
  expect(rows([message(3, { from_me: true, sender: null })], true)[0]!.querySelector('[aria-hidden="true"]')).toBeNull();
});

it("puts a time above the oldest message and any message more than an hour after the last", () => {
  rows([message(1, { sent_at: 0 }), message(2, { sent_at: HOUR }), message(3, { sent_at: 2 * HOUR + 1 })]);
  const times = [...document.querySelectorAll("time")].map((time) => time.dateTime);
  expect(times).toEqual([new Date(0).toISOString(), new Date(2 * HOUR + 1).toISOString()]);
});

it("starts a new run after a time, so the sender is named again", () => {
  const [, later] = rows([message(1, { sent_at: 0 }), message(2, { sent_at: 2 * HOUR })]);
  expect(later!.dataset.starts).toBe("true");
  expect(said(later!)).toBe("Alex Kimmessage 2");
});

it("ends a run before a group event, even one from the same sender", () => {
  const [before] = rows([message(1), message(2, { event: "PhotoChanged", body: null })]);
  expect(before!.dataset.tail).toBe("true");
});

it("colors the user's bubble by service", () => {
  const [imessage, sms] = rows([message(1, { from_me: true, sender: null }), message(2, { from_me: true, sender: null, service: "Sms" })]);
  expect(imessage!.dataset.service).toBeUndefined();
  expect(sms!.dataset.service).toBe("text");
});

it("quotes what a reply answers once per thread, and not directly under the original", () => {
  const reply = (id: number) => message(id, { reply_to: { guid: "guid-1", message: 1, preview: "message 1" } });
  rows([message(1), reply(2), reply(3), message(4, { sender: sam }), reply(5)], false);
  expect([...document.querySelectorAll("blockquote")].map((quote) => quote.parentElement!.textContent)).toEqual(["message 1message 5"]);
});

it("counts a thread's replies in a link under its original, and under its quote once there are several", () => {
  const reply = (id: number, to: number, replies: number) => message(id, { replies, reply_to: { guid: `guid-${to}`, message: to, preview: `message ${to}` } });
  const messages = [message(1, { replies: 2 }), reply(2, 1, 2), message(3, { replies: 1 }), message(4), reply(5, 1, 2), reply(6, 3, 1)];
  const onThread = vi.fn();
  rows(messages, false, onThread);
  expect([...document.querySelectorAll("[data-bubble]")].map((bubble) => bubble.parentElement!.textContent)).toEqual([
    "message 12 Replies",
    "message 2",
    "message 31 Reply",
    "message 4",
    "message 12 Repliesmessage 5",
    "message 3message 6",
  ]);
  fireEvent.click(screen.getAllByRole("button", { name: "2 Replies" })[1]!);
  expect(onThread).toHaveBeenCalledExactlyOnceWith(messages[4]);
  // Where nothing shows a thread (the thread itself, search's preview), nothing links to one.
  cleanup();
  rows(messages, false);
  expect(screen.queryByRole("button")).toBeNull();
});

it("shows a link-only message as its card and hides a link preview's data file", () => {
  const link = { id: 1, part: 0, url: "https://example.com/a", domain: "example.com", title: "Example", site_name: null };
  const preview = { id: 9, part: 0, name: "D0C8.pluginPayloadAttachment", mime_type: null, uti: null, total_bytes: null, availability: "Available" as const };
  const [only, withText] = rows(
    [message(1, { body: " https://example.com/a ", links: [link], attachments: [preview] }), message(2, { sender: sam, body: "see https://example.com/a", links: [link] })],
    false,
  );
  // The card stands in for the text, so it carries the whole URL.
  expect(only!.textContent).toBe("Examplehttps://example.com/a");
  expect(screen.queryByRole("button")).toBeNull();
  expect(withText!.textContent).toBe("see https://example.com/aExampleexample.com");
  // Clicking a card opens its link.
  fireEvent.click(screen.getAllByRole("link")[0]!);
  expect(commands.openLink).toHaveBeenCalledWith(1);
});

it("heads the timeline with the selected conversation's picture and name", async () => {
  commands.getConversation.mockResolvedValue(summary(7, { title: "+18585046588" }));
  render(
    <Providers>
      <ConversationHeader />
    </Providers>,
  );
  expect(screen.getByRole("banner").textContent).toBe("");
  act(() => selectConversation(7));
  expect((await screen.findByRole("heading")).textContent).toBe("+1 (858) 504-6588");
  expect(screen.getByRole("banner").querySelector('span[aria-hidden="true"]')!.textContent).toBe("AK");
});
