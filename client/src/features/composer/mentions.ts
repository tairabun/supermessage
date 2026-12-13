import type { Person_Serialize as Person } from "../../bindings";

/**
 * Each name an `@` can be followed by to mention a member, lowercased, with that member's whole name:
 * the whole name, and its first and last words, as Messages matches them. A name two members share
 * names no one (`null`); a member with several addresses is one person.
 */
function names(members: Person[]): Map<string, string | null> {
  const known = new Map<string, string | null>();
  for (const name of new Set(members.flatMap(({ name }) => name?.trim() || []))) {
    const words = name.split(/\s+/);
    for (const form of new Set([name, words[0]!, words.at(-1)!].map((form) => form.toLowerCase()))) known.set(form, known.has(form) ? null : name);
  }
  return known;
}

/**
 * The `@name`s in `text` that Messages makes mentions of once it is sent from its own field, as
 * ranges of it: an `@` that starts a word, directly followed by a name of one member, in any case,
 * the longest that fits.
 */
export function mentionsIn(text: string, members: Person[]): [start: number, end: number][] {
  const known = [...names(members)].flatMap(([form, name]) => (name ? [form] : [])).sort((a, b) => b.length - a.length);
  return [...text.matchAll(/(?<![\p{L}\p{N}])@/gu)].flatMap(({ index }) => {
    const form = known.find((form) => text.slice(index + 1, index + 1 + form.length).toLowerCase() === form);
    return form ? [[index, index + 1 + form.length]] : [];
  });
}

/** The `@name` being typed where `text` ends (the text up to the caret), and where its `@` is. */
export function mentionTyped(text: string): { at: number; name: string } | undefined {
  const typed = /(?<![\p{L}\p{N}])@([^\s@]*)$/u.exec(text);
  return typed ? { at: typed.index, name: typed[1]! } : undefined;
}

/**
 * The members a word of whose name starts with `typed`, each once, with the `@name` choosing them
 * types: their first name, or their whole name when another member shares it. A member no name
 * tells apart, or with none, cannot be mentioned.
 */
export function mentionable(typed: string, members: Person[]): { person: Person; mention: string }[] {
  const known = names(members);
  const listed = new Set<string>();
  return members.flatMap((person) => {
    const name = person.name?.trim() ?? "";
    const words = name.split(/\s+/);
    const form = [words[0]!, name].find((form) => known.get(form.toLowerCase()));
    if (!form || listed.has(name) || !words.some((word) => word.toLowerCase().startsWith(typed.toLowerCase()))) return [];
    listed.add(name);
    return [{ person, mention: `@${form}` }];
  });
}
