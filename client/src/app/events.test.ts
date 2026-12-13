import type { EventCallback, UnlistenFn } from "@tauri-apps/api/event";
import { expect, it, vi } from "vitest";
import { eventsReady, onEvent } from "./events";

function mockEvent<T>(attach: () => Promise<UnlistenFn> = async () => () => {}) {
  let emit: EventCallback<T> = () => {};
  const listen = vi.fn((callback: EventCallback<T>) => {
    emit = callback;
    return attach();
  });
  return { event: { listen }, fire: (payload: T) => emit({ event: "test", id: 0, payload }) };
}

it("listens once per event and calls every handler with the payload", async () => {
  const { event, fire } = mockEvent<number>();
  const first = vi.fn();
  const second = vi.fn();
  onEvent(event, first);
  onEvent(event, second);
  await eventsReady();
  fire(7);
  expect(event.listen).toHaveBeenCalledOnce();
  expect(first).toHaveBeenCalledWith(7);
  expect(second).toHaveBeenCalledWith(7);
});

it("stops calling a handler after it unsubscribes", () => {
  const { event, fire } = mockEvent<string>();
  const kept = vi.fn();
  const removed = vi.fn();
  onEvent(event, kept);
  const unsubscribe = onEvent(event, removed);
  unsubscribe();
  fire("changed");
  expect(kept).toHaveBeenCalledWith("changed");
  expect(removed).not.toHaveBeenCalled();
  onEvent(event, removed);
  expect(event.listen).toHaveBeenCalledOnce();
});

it("keeps each event's handlers separate", () => {
  const a = mockEvent<number>();
  const b = mockEvent<number>();
  const onA = vi.fn();
  onEvent(a.event, onA);
  onEvent(b.event, vi.fn());
  b.fire(1);
  expect(onA).not.toHaveBeenCalled();
  expect(b.event.listen).toHaveBeenCalledOnce();
});

it("is ready only after every listener is attached", async () => {
  let attached!: () => void;
  const { event } = mockEvent<number>(() => new Promise((resolve) => (attached = () => resolve(() => {}))));
  onEvent(event, vi.fn());
  let ready = false;
  const barrier = eventsReady().then(() => (ready = true));
  await Promise.resolve();
  expect(ready).toBe(false);
  attached();
  await barrier;
  expect(ready).toBe(true);
});

it("surfaces a failed listener and retries it without losing handlers", async () => {
  const attach = vi
    .fn<() => Promise<UnlistenFn>>()
    .mockRejectedValueOnce(new Error("denied"))
    .mockResolvedValue(() => {});
  const { event, fire } = mockEvent<number>(attach);
  const handler = vi.fn();
  onEvent(event, handler);
  await expect(eventsReady()).rejects.toThrow("denied");
  await eventsReady();
  fire(3);
  expect(event.listen).toHaveBeenCalledTimes(2);
  expect(handler).toHaveBeenCalledWith(3);
});
