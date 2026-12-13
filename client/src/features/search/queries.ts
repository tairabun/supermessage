import { infiniteQueryOptions, queryOptions, useMutation, useQueryClient } from "@tanstack/react-query";
import { onEvent } from "../../app/events";
import { queryClient } from "../../app/providers";
import { commands, events, type Resolution, type SearchRequest, type SessionId } from "../../bindings";

/** The displayed time zone, for `after:` and `before:`. */
export const timeZone = (): string => Intl.DateTimeFormat().resolvedOptions().timeZone;

export const parseQuery = (text: string, resolved: Resolution[]) =>
  queryOptions({
    queryKey: ["search", "parse_query", text, resolved],
    queryFn: () => commands.parseQuery(text, resolved, timeZone()),
  });

export const searchPageQuery = (session: SessionId, offset: number) =>
  queryOptions({
    queryKey: ["search", "search_page", session, offset],
    queryFn: () => commands.searchPage(session, offset),
  });

const fetchPage = (session: SessionId, offset: number) => queryClient.fetchQuery(searchPageQuery(session, offset));

/**
 * The first page from `search`, each later one from `searchPage(session, next)` until `next` is
 * `null`. A page can be empty before the end (its documents were deleted), so an empty page is
 * followed straight on. Never refetched on focus: an open session must not change under the reader.
 */
export const searchQuery = (request: SearchRequest) =>
  infiniteQueryOptions({
    queryKey: ["search", "search", request],
    queryFn: async ({ pageParam }) => {
      let page = pageParam ? await fetchPage(pageParam.session, pageParam.offset) : await commands.search(request);
      while (page.hits.length === 0 && page.next !== null) page = await fetchPage(page.session, page.next);
      return page;
    },
    initialPageParam: null as { session: SessionId; offset: number } | null,
    getNextPageParam: ({ session, next }) => (next === null ? undefined : { session, offset: next }),
    refetchOnWindowFocus: false,
  });

export const suggestQuery = (text: string) =>
  queryOptions({
    queryKey: ["search", "suggest_terms", text],
    queryFn: () => commands.suggestTerms(text),
  });

export const conversationsQuery = (text: string) =>
  queryOptions({
    queryKey: ["search", "search_conversations", text],
    queryFn: () => commands.searchConversations(text),
  });

export const savedSearchesQuery = queryOptions({
  queryKey: ["search", "list_saved_searches"],
  queryFn: () => commands.listSavedSearches(),
});

/** Saving or deleting refetches the list, whether or not it succeeded. */
function useSavedSearchMutation<V, R>(mutationFn: (variables: V) => Promise<R>) {
  const client = useQueryClient();
  return useMutation({ mutationFn, onSettled: () => client.invalidateQueries({ queryKey: savedSearchesQuery.queryKey }) });
}

export const useSaveSearch = () => useSavedSearchMutation(({ name, text }: { name: string; text: string }) => commands.saveSearch(name, text));
export const useDeleteSavedSearch = () => useSavedSearchMutation((id: number) => commands.deleteSavedSearch(id));

// Stale without refetching: new names resolve and new messages and conversations appear on the next keystroke, while
// the open result list never changes under the reader.
onEvent(events.messageStoreChanged, () =>
  ["parse_query", "search", "suggest_terms", "search_conversations"].forEach((command) => void queryClient.invalidateQueries({ queryKey: ["search", command], refetchType: "none" })),
);

// Every id and session is stale after a reset; saved searches are only text and survive it.
onEvent(events.messageStoreReset, () =>
  ["parse_query", "search", "search_page", "suggest_terms", "search_conversations"].forEach((command) => queryClient.removeQueries({ queryKey: ["search", command] })),
);
