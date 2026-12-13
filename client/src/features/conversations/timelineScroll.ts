import { defaultRangeExtractor, useVirtualizer, type Virtualizer } from "@tanstack/react-virtual";
import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import type { MessageId } from "../../bindings";
import type { ScrollAnchor } from "./selection";

const ESTIMATED_ROW = 56;
/** How long after opening the timeline keeps re-applying its start position, unless the reader scrolls first. */
const SETTLE_MS = 1000;
/** How long after the reader's input a scroll still counts as theirs. */
const READER_SCROLL_MS = 250;
/** One arrow-key step, as WebKit scrolls. */
const ARROW_STEP = 40;
/** Dispatched on the scroller by `scrollTimeline`, so its scroll counts as the reader's. */
const ARROW_SCROLL = "arrowscroll";

/** Where a timeline opens: at a message, centered (`openAtMessage`), or where the reader left it. */
export type TimelineStart = { focus: MessageId } | ScrollAnchor;

/**
 * The timeline's virtualizer, newest message at the bottom. When pages load above or below, the
 * message at the top of the viewport stays where it is (`anchorTo: "end"` re-anchors on any change
 * at either edge); a new message scrolls into view only when `follow` (the latest page is loaded)
 * and the reader is already at the bottom.
 *
 * It positions itself at `start` once messages arrive. Rows are laid out at an estimated height and
 * measured over the next frames, and an older page can load in that time, so until the reader scrolls
 * (or a second passes) the start position is applied again whenever the messages change: by message,
 * never by a row number that a page loading above would shift. While the reader is at the bottom of
 * the latest page, they stay there as rows change height, and as the timeline's own height changes.
 *
 * The row of `keep` (the selected message) stays rendered out of view, so it keeps focus while a page
 * loading above shifts every row's index.
 */
export function useTimelineScroll(
  scrollRef: RefObject<HTMLElement | null>,
  keys: readonly (MessageId | string)[],
  follow: boolean,
  start: TimelineStart,
  keep: MessageId | null,
): Virtualizer<HTMLElement, Element> {
  const kept = keep === null ? -1 : keys.indexOf(keep);
  const virtualizer = useVirtualizer({
    count: keys.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ESTIMATED_ROW,
    getItemKey: (index) => keys[index]!,
    rangeExtractor: (range) => {
      const indexes = defaultRangeExtractor(range);
      return kept < 0 || indexes.includes(kept) ? indexes : [...indexes, kept].sort((a, b) => a - b);
    },
    overscan: 8,
    anchorTo: "end",
    followOnAppend: follow,
  });
  /** The start position while it is still being applied; `undefined` before messages arrive. */
  const target = useRef<TimelineStart | null>(undefined);
  /** Whether the reader is at the bottom. */
  const atEnd = useRef(false);

  useLayoutEffect(() => {
    if (keys.length === 0) return;
    if (target.current === undefined) target.current = start;
    const at = target.current;
    if (at === null) return;
    const index = at === "end" ? -1 : keys.indexOf("focus" in at ? at.focus : at.key);
    if (at === "end" || index < 0) {
      atEnd.current = true;
      virtualizer.scrollToIndex(keys.length - 1, { align: "end" });
    } else if ("focus" in at) virtualizer.scrollToIndex(index, { align: "center" });
    else virtualizer.scrollToOffset((virtualizer.getOffsetForIndex(index, "start")?.[0] ?? 0) + at.delta);
  }, [keys, start, virtualizer]);

  const settled = keys.length > 0;
  useEffect(() => {
    if (!settled) return;
    const timer = setTimeout(() => (target.current = null), SETTLE_MS);
    return () => clearTimeout(timer);
  }, [settled]);

  // The reader's own scrolling ends the start position at once. A scroll that arrives at the bottom
  // returns to it; one that ends elsewhere leaves it only when the reader caused it (a held pointer, or
  // input a moment before), since rows changing height also move the bottom away without anyone scrolling.
  useEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    let lastInput = -Infinity;
    let held = false;
    const onInput = (event: Event) => {
      target.current = null;
      lastInput = performance.now();
      if (event.type === "pointerdown") held = true;
    };
    const onRelease = () => (held = false);
    const onScroll = () => {
      if (element.scrollHeight - element.scrollTop - element.clientHeight <= 2) atEnd.current = true;
      else if (held || performance.now() - lastInput < READER_SCROLL_MS) atEnd.current = false;
    };
    const inputs = ["wheel", "touchmove", "keydown", "pointerdown", ARROW_SCROLL] as const;
    inputs.forEach((type) => element.addEventListener(type, onInput, { passive: true }));
    element.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("pointerup", onRelease);
    window.addEventListener("pointercancel", onRelease);
    return () => {
      inputs.forEach((type) => element.removeEventListener(type, onInput));
      element.removeEventListener("scroll", onScroll);
      window.removeEventListener("pointerup", onRelease);
      window.removeEventListener("pointercancel", onRelease);
    };
  }, [scrollRef]);

  const total = virtualizer.getTotalSize();
  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (element && follow && atEnd.current) element.scrollTop = element.scrollHeight - element.clientHeight;
  }, [scrollRef, follow, total]);
  // The timeline's own height changes too, with the window's and as the composer grows.
  useEffect(() => {
    const element = scrollRef.current;
    if (!element || !follow) return;
    const observer = new ResizeObserver(() => {
      if (atEnd.current) element.scrollTop = element.scrollHeight - element.clientHeight;
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [scrollRef, follow]);
  return virtualizer;
}

/** Where the reader is: the bottom of the latest page, or the message at the top of the viewport. */
export function scrollAnchor(virtualizer: Virtualizer<HTMLElement, Element>, follow: boolean): ScrollAnchor {
  const offset = virtualizer.scrollOffset ?? 0;
  const item = virtualizer.getVirtualItemForOffset(offset);
  return !item || (follow && virtualizer.isAtEnd()) ? "end" : { key: item.key as MessageId, delta: offset - item.start };
}

/**
 * Scrolls the selected conversation's timeline as the reader's own scroll: one arrow-key step (the
 * composer's ↓), or half its height (⌘↑ and ⌘↓). Focus on a message moves to the timeline itself, so
 * it stays in the timeline when the message's row scrolls out and the virtualizer drops it. Under an
 * open thread the conversation's own timeline is inert, so the thread's is the one scrolled.
 */
export function scrollTimeline(by: 1 | -1, half = false): void {
  const scroller = document.querySelector(':not([inert]) > [role="list"][aria-label^="Messages"]')?.parentElement;
  if (!scroller) return;
  if (scroller.contains(document.activeElement)) scroller.focus({ preventScroll: true });
  scroller.dispatchEvent(new Event(ARROW_SCROLL));
  scroller.scrollTop += by * (half ? scroller.clientHeight / 2 : ARROW_STEP);
}
