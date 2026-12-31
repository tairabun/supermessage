import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Providers, queryClient } from "../../app/providers";

const { commands } = vi.hoisted(() => ({ commands: { getTimeZone: vi.fn() } }));
vi.mock("../../bindings", () => ({ commands, events: new Proxy({}, { get: () => ({ listen: async () => () => {} }) }) }));

const { timeZoneQuery, useTimeZone } = await import("./queries");

afterEach(() => {
  cleanup();
  queryClient.clear();
});

const webview = Intl.DateTimeFormat().resolvedOptions().timeZone;
const elsewhere = webview === "Asia/Tokyo" ? "Europe/Paris" : "Asia/Tokyo";

it("shows times in the Mac's time zone as it is now, not the one the webview started in", async () => {
  commands.getTimeZone.mockResolvedValue(elsewhere);
  const { result } = renderHook(useTimeZone, { wrapper: Providers });
  await waitFor(() => expect(result.current).toBe(elsewhere));
  commands.getTimeZone.mockResolvedValue("America/New_York");
  await queryClient.refetchQueries({ queryKey: timeZoneQuery.queryKey });
  await waitFor(() => expect(result.current).toBe("America/New_York"));
});

it("reads the zone again every minute and whenever the window becomes active", () => {
  expect(timeZoneQuery.refetchInterval).toBe(60_000);
  expect(timeZoneQuery.refetchOnWindowFocus).toBe("always");
});

it("keeps the webview's own zone while none is read, or one Intl does not know", async () => {
  commands.getTimeZone.mockResolvedValue(null);
  const { result } = renderHook(useTimeZone, { wrapper: Providers });
  expect(result.current).toBe(webview);
  await waitFor(() => expect(queryClient.getQueryState(timeZoneQuery.queryKey)?.status).toBe("success"));
  expect(result.current).toBe(webview);
  commands.getTimeZone.mockResolvedValue("Not/A_Zone");
  await queryClient.refetchQueries({ queryKey: timeZoneQuery.queryKey });
  expect(result.current).toBe(webview);
});
