import type { ReactNode } from "react";

/** `text` with each of `ranges`, UTF-16 ranges of it in order, set in a `Tag` element. */
export function marked(text: string, ranges: [start: number, end: number][], Tag: "mark" | "strong" = "mark"): ReactNode[] {
  let at = 0;
  const parts = ranges.flatMap(([start, end]) => {
    const part = [text.slice(at, start), <Tag key={start}>{text.slice(start, end)}</Tag>];
    at = end;
    return part;
  });
  return [...parts, text.slice(at)];
}
