import { useRef, useState } from "react";

/**
 * One user action that calls a command: each run gets one fresh `crypto.randomUUID()` (the
 * idempotency key) and is refused until the previous run's command returns. The ref refuses a
 * second run in the same tick, before `pending` re-renders the control disabled.
 */
export function useAction(command: (id: string) => Promise<unknown>) {
  const running = useRef(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string>();
  async function run(): Promise<void> {
    if (running.current) return;
    running.current = true;
    setPending(true);
    setError(undefined);
    try {
      await command(crypto.randomUUID());
    } catch (failure) {
      setError((failure as { code?: string }).code ?? "unknown");
    } finally {
      running.current = false;
      setPending(false);
    }
  }
  return { run, pending, error, isRunning: () => running.current };
}
