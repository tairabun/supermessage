import { queryOptions } from "@tanstack/react-query";

/** An emoji with its name, its emojibase group, and the words that find it, each after a space. */
export interface Emoji {
  emoji: string;
  label: string;
  group: number;
  words: string;
}

/** Emojibase's group of skin tones and hair, which are parts of emoji. */
const COMPONENTS = 2;
/** Emoji that Messages' picker does not offer (macOS 26), so none can be left as a tapback. */
const UNLISTED = new Set(
  "🫫 🗨️ 🫹 🫺 🧑‍🤝‍🧑 👨‍👩‍👦 👨‍👩‍👧 👨‍👩‍👧‍👦 👨‍👩‍👦‍👦 👨‍👩‍👧‍👧 👨‍👨‍👦 👨‍👨‍👧 👨‍👨‍👧‍👦 👨‍👨‍👦‍👦 👨‍👨‍👧‍👧 👩‍👩‍👦 👩‍👩‍👧 👩‍👩‍👧‍👦 👩‍👩‍👦‍👦 👩‍👩‍👧‍👧 👨‍👦 👨‍👦‍👦 👨‍👧 👨‍👧‍👦 👨‍👧‍👧 👩‍👦 👩‍👦‍👦 👩‍👧 👩‍👧‍👦 👩‍👧‍👧 👪 🫌 🫝 🛙 🪋 🪌 🪍 ♀️ ♂️ ⚕️ 🇦🇨 🇧🇻 🇨🇵 🇩🇬 🇪🇦 🇭🇲 🇲🇫 🇸🇯 🇹🇦 🇺🇲".split(" "),
);

/** Every emoji Messages offers as a tapback, in keyboard order; the data loads when first asked for. */
export const emojiQuery = queryOptions({
  queryKey: ["conversations", "emoji"],
  staleTime: Infinity,
  queryFn: async (): Promise<Emoji[]> =>
    (await import("emojibase-data/en/compact.json")).default.flatMap(({ unicode, label, tags = [], group }) =>
      group === undefined || group === COMPONENTS || UNLISTED.has(unicode) ? [] : [{ emoji: unicode, label, group, words: ` ${[label, ...tags].join(" ").toLowerCase().replaceAll("-", " ")}` }],
    ),
});

/** The emoji every word of `text` finds: each must start a word of the emoji's name or of one of its keywords, where a hyphen parts words as a space does. */
export function searchEmoji(all: Emoji[], text: string): Emoji[] {
  const wanted = text.toLowerCase().split(/[\s-]+/).filter(Boolean);
  return all.filter(({ words }) => wanted.every((word) => words.includes(` ${word}`)));
}
