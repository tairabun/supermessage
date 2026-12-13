/** The fields this app reads of emojibase's compact dataset, which is in keyboard order. */
declare module "emojibase-data/en/compact.json" {
  const emoji: { unicode: string; label: string; tags?: string[]; group?: number }[];
  export default emoji;
}
