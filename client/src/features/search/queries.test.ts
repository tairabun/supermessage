import { InfiniteQueryObserver, QueryObserver } from "@tanstack/react-query";
import type { EventCallback } from "@tauri-apps/api/event";
import { afterEach, expect, it, vi } from "vitest";
import { queryClient } from "../../app/providers";
import type { SearchRequest } from "../../bindings";

const { fire, events, commands } = vi.hoisted(() => {
  const callbacks = new Map<string, EventCallback<unknown>>();
  const event = (name: string) => ({
    listen: async (callback: EventCallback<unknown>) => {
      callbacks.set(name, callback);
      return () => {};
    },
  });
  return {
    events: { messageStoreChanged: event("changed"), messageStoreReset: event("reset") },
    fire: (name: string, payload: unknown = null) => callbacks.get(name)!({ event: name, id: 0, payload }),
    commands: {
      parseQuery: vi.fn(async () => ({ chips: [], problems: [] })),
      search: vi.fn(async () => ({ session: "s1", total: 0, offset: 0, next: null, hits: [] })),
      suggestTerms: vi.fn(async () => []),
    },
  };
});
vi.mock("../../bindings", () => ({ commands, events }));

const { parseQuery, savedSearchesQuery, searchPageQuery, searchQuery, suggestQuery } = await import("./queries");

const page = { session: "s1", total: 0, offset: 50, next: null, hits: [] };
const request: SearchRequest = { text: "hi", resolved: [], sort: "Relevance", time_zone: "UTC" };
const keys = {
  parse: parseQuery("hi", [], "UTC").queryKey,
  search: searchQuery(request).queryKey,
  page: searchPageQuery("s1", 50).queryKey,
  suggest: suggestQuery("hi").queryKey,
  saved: savedSearchesQuery.queryKey,
};

afterEach(() => {
  queryClient.clear();
  vi.clearAllMocks();
});

it("keys queries as [domain, command, ...args]", () => {
  expect(keys).toEqual({
    parse: ["search", "parse_query", "hi", [], "UTC"],
    search: ["search", "search", request],
    page: ["search", "search_page", "s1", 50],
    suggest: ["search", "suggest_terms", "hi"],
    saved: ["search", "list_saved_searches"],
  });
});

it("message-store-changed marks parses, searches, and suggestions stale without refetching them", async () => {
  const observers = [
    new QueryObserver(queryClient, parseQuery("hi", [], "UTC")),
    new InfiniteQueryObserver(queryClient, searchQuery(request)),
    new QueryObserver(queryClient, suggestQuery("hi")),
  ];
  const unsubscribe = observers.map((observer) => observer.subscribe(() => {}));
  await vi.waitFor(() => expect(observers.map((observer) => observer.getCurrentResult().status)).toEqual(["success", "success", "success"]));
  queryClient.setQueryData(keys.page, page);
  queryClient.setQueryData(keys.saved, []);
  fire("changed", { conversations: [1] });
  await new Promise((done) => setTimeout(done));
  const invalidated = Object.entries(keys).filter(([, key]) => queryClient.getQueryState(key)?.isInvalidated);
  expect(invalidated.map(([name]) => name)).toEqual(["parse", "search", "suggest"]);
  expect([commands.parseQuery, commands.search, commands.suggestTerms].map((command) => command.mock.calls.length)).toEqual([1, 1, 1]);
  unsubscribe.forEach((stop) => stop());
});

it("message-store-reset removes every generation-scoped query and keeps saved searches", () => {
  // Untagged, so any key can be seeded.
  Object.values(keys).forEach((key: readonly unknown[]) => queryClient.setQueryData(key, {}));
  fire("reset");
  expect(
    Object.entries(keys)
      .filter(([, key]) => queryClient.getQueryData(key) !== undefined)
      .map(([name]) => name),
  ).toEqual(["saved"]);
});
