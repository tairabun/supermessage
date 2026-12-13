import { infiniteQueryOptions, queryOptions, useInfiniteQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { onEvent } from "../../app/events";
import { queryClient } from "../../app/providers";
import { commands, events } from "../../bindings";
import type { Listed } from "../conversations";

/** The chat, newest page first; each further page is the one before it. */
export const chatQuery = infiniteQueryOptions({
  queryKey: ["assistant", "get_chat"],
  queryFn: ({ pageParam }) => commands.getChat(pageParam),
  initialPageParam: null as number | null,
  getNextPageParam: (page) => page.older ?? undefined,
});

/**
 * The chat as the conversation list rows it, once the chat has loaded: when it last changed, and the
 * start of its latest message without its citations.
 */
export function useAssistantRow(): Listed | null {
  const items = useInfiniteQuery(chatQuery).data?.pages[0]?.items;
  return useMemo(() => {
    if (!items) return null;
    const latest = items.findLast(({ item }) => (item.type === "user" || item.type === "assistant") && item.text !== "")?.item;
    const preview = latest && "text" in latest ? latest.text.replace(/\s*\[m\d+\]/g, "").slice(0, 140) : "Ask about your messages";
    return { at: items.at(-1)?.created_at ?? null, preview };
  }, [items]);
}

/** The text of the answer being written; client state, set by its event and cleared when the chat changes. */
export const deltaQuery = queryOptions({
  queryKey: ["assistant", "delta"],
  queryFn: () => "",
});

/** The reader's model: where it is, its name, and whether a key is kept for it; `null` until one is chosen. */
export const modelQuery = queryOptions({
  queryKey: ["assistant", "get_model"],
  queryFn: () => commands.getModel(),
});

onEvent(events.assistantModelChanged, () => void queryClient.invalidateQueries({ queryKey: modelQuery.queryKey }));
onEvent(events.assistantDelta, (text) => queryClient.setQueryData(deltaQuery.queryKey, text));
onEvent(events.assistantChanged, () => {
  queryClient.setQueryData(deltaQuery.queryKey, "");
  void queryClient.invalidateQueries({ queryKey: chatQuery.queryKey });
});
