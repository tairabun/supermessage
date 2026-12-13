import type { EventCallback, UnlistenFn } from "@tauri-apps/api/event";

/** The shape of each generated `events.<name>` in `bindings.ts`; each wraps one Tauri event name. */
export type TauriEvent<T> = { listen: (callback: EventCallback<T>) => Promise<UnlistenFn> };

type Handler = (payload: unknown) => void;

const handlers = new Map<TauriEvent<unknown>, Set<Handler>>();
const listening = new Map<TauriEvent<unknown>, Promise<UnlistenFn>>();

/** Starts the event's single Tauri listener; a failed start is forgotten so the next call retries it. */
function listen(event: TauriEvent<unknown>): Promise<UnlistenFn> {
  let started = listening.get(event);
  if (!started) {
    const attempt = event.listen(({ payload }) => handlers.get(event)?.forEach((handler) => handler(payload)));
    attempt.catch(() => listening.delete(event));
    listening.set(event, (started = attempt));
  }
  return started;
}

/**
 * Registers a feature's invalidation handler. Register at module load: `eventsReady` covers every
 * registration made before it is awaited.
 */
export function onEvent<T>(event: TauriEvent<T>, handler: (payload: T) => void): () => void {
  const key = event as TauriEvent<unknown>;
  const registered = handlers.get(key) ?? new Set<Handler>();
  handlers.set(key, registered);
  registered.add(handler as Handler);
  void listen(key);
  return () => void registered.delete(handler as Handler);
}

/**
 * Resolves once every registered event has a live listener, retrying any that failed, and rejects
 * if one still fails. The app renders only after it, so no query fetches before its invalidation is wired.
 */
export async function eventsReady(): Promise<void> {
  await Promise.all([...handlers.keys()].map(listen));
}
