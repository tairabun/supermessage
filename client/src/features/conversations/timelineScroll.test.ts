import { act, renderHook } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { scrollAnchor, useTimelineScroll, type TimelineStart } from "./timelineScroll";

const ROW = 56;
const VIEWPORT = 560;
const range = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, index) => from + index);

/** A scroll container with a 560 px viewport, until `resize`, whose content is the virtualizer's total size (rows are not measured). */
function setup(keys: number[], follow: boolean, start: TimelineStart = "end") {
  const element = document.createElement("div");
  let top = 0;
  let height = VIEWPORT;
  const observers: (() => void)[] = [];
  vi.stubGlobal("ResizeObserver", class {
    constructor(callback: () => void) {
      observers.push(callback);
    }
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  let virtualizer: ReturnType<typeof useTimelineScroll> | undefined;
  Object.defineProperties(element, {
    clientHeight: { get: () => height },
    clientWidth: { value: 320 },
    scrollHeight: { get: () => virtualizer?.getTotalSize() ?? 0 },
    scrollTop: { get: () => top, set: (value: number) => (top = value) },
  });
  element.scrollTo = ((options: ScrollToOptions) => {
    top = options.top ?? top;
    element.dispatchEvent(new Event("scroll"));
  }) as typeof element.scrollTo;
  const ref = { current: element };
  const rendered = renderHook(
    (props: { keys: number[]; follow: boolean }) => (virtualizer = useTimelineScroll(ref, props.keys, props.follow, start, null)),
    { initialProps: { keys, follow } },
  );
  return {
    ...rendered,
    top: () => top,
    /** The timeline's height changes, as with the window's or the composer's. */
    resize: (to: number) =>
      act(() => {
        height = to;
        observers.forEach((report) => report());
      }),
    /** The reader scrolls: a wheel turn, then the scroll it causes. */
    scroll: (to: number) =>
      act(() => {
        element.dispatchEvent(new WheelEvent("wheel", { deltaY: to - top }));
        top = to;
        element.dispatchEvent(new Event("scroll"));
      }),
  };
}

it("opens at the newest message", () => {
  const { top } = setup(range(1, 50), true);
  expect(top()).toBe(50 * ROW - VIEWPORT);
});

it("keeps the message under the reader's eye when an older page loads above it", () => {
  const timeline = setup(range(51, 100), false);
  timeline.scroll(3 * ROW + 10);
  expect(scrollAnchor(timeline.result.current, false)).toEqual({ key: 54, delta: 10 });
  act(() => timeline.rerender({ keys: range(1, 100), follow: false }));
  expect(timeline.top()).toBe(53 * ROW + 10);
  expect(scrollAnchor(timeline.result.current, false)).toEqual({ key: 54, delta: 10 });
});

it("keeps its place when a newer page loads below after a jump", () => {
  const timeline = setup(range(1, 20), false, { focus: 10 });
  const before = timeline.top();
  timeline.scroll(timeline.result.current.getTotalSize() - VIEWPORT);
  const atBottom = timeline.top();
  act(() => timeline.rerender({ keys: range(1, 70), follow: false }));
  expect(timeline.top()).toBe(atBottom);
  expect(before).toBe(9 * ROW + ROW / 2 - VIEWPORT / 2);
});

it("follows a new message only when the reader is at the bottom of the latest page", () => {
  const timeline = setup(range(1, 50), true);
  act(() => timeline.rerender({ keys: range(1, 51), follow: true }));
  expect(timeline.top()).toBe(51 * ROW - VIEWPORT);
  expect(scrollAnchor(timeline.result.current, true)).toBe("end");

  timeline.scroll(10 * ROW);
  act(() => timeline.rerender({ keys: range(1, 52), follow: true }));
  expect(timeline.top()).toBe(10 * ROW);
});

it("stays at the newest message as the timeline's own height changes, unless the reader has left it", () => {
  const timeline = setup(range(1, 50), true);
  timeline.resize(400);
  expect(timeline.top()).toBe(50 * ROW - 400);
  timeline.resize(VIEWPORT);
  expect(timeline.top()).toBe(50 * ROW - VIEWPORT);

  timeline.scroll(10 * ROW);
  timeline.resize(400);
  expect(timeline.top()).toBe(10 * ROW);
});

it("stays at the bottom of the latest page when several rows turn out taller than estimated", () => {
  const timeline = setup(range(1, 50), true);
  act(() => range(40, 49).forEach((index) => timeline.result.current.resizeItem(index, ROW + 20)));
  expect(timeline.top()).toBe(50 * ROW + 10 * 20 - VIEWPORT);

  timeline.scroll(10 * ROW);
  act(() => timeline.result.current.resizeItem(39, ROW + 20));
  expect(timeline.top()).toBe(10 * ROW);
});

it("stays at the newest message when an older page loads while it is still opening", () => {
  const timeline = setup(range(51, 100), true);
  act(() => timeline.rerender({ keys: range(1, 100), follow: true }));
  expect(timeline.top()).toBe(100 * ROW - VIEWPORT);
});

it("stays on the message it opened at when an older page loads while it is still opening", () => {
  const timeline = setup(range(51, 70), false, { focus: 60 });
  act(() => timeline.rerender({ keys: range(1, 70), follow: false }));
  expect(timeline.top()).toBe(59 * ROW + ROW / 2 - VIEWPORT / 2);
});

it("lets go of the bottom when a scrollbar drag passes through it and moves on", () => {
  const timeline = setup(range(1, 50), true);
  const element = timeline.result.current.scrollElement!;
  const drag = (to: number) =>
    act(() => {
      element.scrollTop = to;
      element.dispatchEvent(new Event("scroll"));
    });
  act(() => void element.dispatchEvent(new Event("pointerdown")));
  drag(20 * ROW);
  drag(50 * ROW - VIEWPORT);
  drag(10 * ROW);
  act(() => timeline.result.current.resizeItem(39, ROW + 20));
  expect(timeline.top()).toBe(10 * ROW);
});

it("returns to where the reader left it", () => {
  const { top } = setup(range(1, 50), false, { key: 20, delta: 7 });
  expect(top()).toBe(19 * ROW + 7);
});
