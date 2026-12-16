import type { EventCallback } from "@tauri-apps/api/event";
import type { ContactDetails_Serialize as ContactDetails } from "../../bindings";
import { afterEach, expect, it, vi } from "vitest";
import { queryClient } from "../../app/providers";
import { summary } from "./testing";

const { fire, events } = vi.hoisted(() => {
  const callbacks = new Map<string, EventCallback<unknown>>();
  const event = (name: string) => ({
    listen: async (callback: EventCallback<unknown>) => {
      callbacks.set(name, callback);
      return () => {};
    },
  });
  return {
    events: { messageStoreChanged: event("changed"), messageStoreReset: event("reset"), messageStoreCoverageChanged: event("coverage"), thumbnailReady: event("thumbnail") },
    fire: (name: string, payload: unknown = null) => callbacks.get(name)!({ event: name, id: 0, payload }),
  };
});
vi.mock("../../bindings", () => ({ commands: {}, events }));

const { contactDetailsQuery, contextQuery, conversationQuery, rows, sidebarQuery, thumbnailQuery, timelineKey } = await import("./queries");

const keys = {
  sidebar: sidebarQuery().queryKey,
  unread: sidebarQuery(true).queryKey,
  timeline1: timelineKey(1),
  timeline2: timelineKey(2),
  conversation1: conversationQuery(1).queryKey,
  conversation2: conversationQuery(2).queryKey,
  context: contextQuery(10).queryKey,
  thumbSmall: thumbnailQuery(5, "Small").queryKey,
  thumbLarge: thumbnailQuery(5, "Large").queryKey,
};

function seed() {
  Object.values(keys).forEach((key) => queryClient.setQueryData(key, {}));
}

const invalidated = () =>
  Object.entries(keys)
    .filter(([, key]) => queryClient.getQueryState(key)?.isInvalidated)
    .map(([name]) => name);

afterEach(() => queryClient.clear());

it("keys queries as [domain, command, ...args]", () => {
  expect(keys).toEqual({
    sidebar: ["conversations", "list_conversations", "all"],
    unread: ["conversations", "list_conversations", "unread"],
    timeline1: ["conversations", "load_timeline", 1],
    timeline2: ["conversations", "load_timeline", 2],
    conversation1: ["conversations", "get_conversation", 1],
    conversation2: ["conversations", "get_conversation", 2],
    context: ["conversations", "message_context", 10],
    thumbSmall: ["conversations", "get_thumbnail", 5, "Small"],
    thumbLarge: ["conversations", "get_thumbnail", 5, "Large"],
  });
});

it("message-store-changed invalidates both sidebar lists, contexts, and only the listed conversations", () => {
  seed();
  fire("changed", { conversations: [1] });
  expect(invalidated()).toEqual(["sidebar", "unread", "timeline1", "conversation1", "context"]);
});

it("thumbnail-ready invalidates only that attachment and size", () => {
  seed();
  fire("thumbnail", { attachment: 5, size: "Large" });
  expect(invalidated()).toEqual(["thumbLarge"]);
});

it("message-store-reset removes every conversations query, since every id is stale", () => {
  seed();
  queryClient.setQueryData(["app_shell", "get_settings"], {});
  fire("reset");
  expect(Object.values(keys).filter((key) => queryClient.getQueryData(key) !== undefined)).toEqual([]);
  expect(queryClient.getQueryData(["app_shell", "get_settings"])).toEqual({});
});

it("refreshes contact profiles on edits and permission changes and removes them on reset", () => {
  const key = contactDetailsQuery(1).queryKey;
  for (const event of ["changed", "coverage"]) {
    const details: ContactDetails = { photo: null, fields: [] };
    queryClient.setQueryData<ContactDetails | null>(key, () => details);
    fire(event, { conversations: [1] });
    expect(queryClient.getQueryState(key)?.isInvalidated).toBe(true);
  }
  fire("reset");
  expect(queryClient.getQueryData(key)).toBeUndefined();
});

it("rows the Assistant's chat among the conversations by its latest message, after the pinned ones", () => {
  const conversations = [summary(1, { pinned: true, last_message_at: 10 }), summary(2, { last_message_at: 3000 }), summary(3, { last_message_at: 1000 })];
  const order = (at: number | null, more = false) => rows(conversations, { at, preview: "" }, more).map(({ id }) => id);
  expect(rows(conversations, null, false)).toBe(conversations);
  expect(order(2000)).toEqual([1, 2, "assistant", 3]);
  expect(order(9000)).toEqual([1, "assistant", 2, 3]);
  // Before its first message it comes first, where the reader finds it.
  expect(order(null)).toEqual([1, "assistant", 2, 3]);
  // Older than every loaded conversation, it is last, or on a page still to load.
  expect(order(500)).toEqual([1, 2, 3, "assistant"]);
  expect(order(500, true)).toEqual([1, 2, 3]);
});
