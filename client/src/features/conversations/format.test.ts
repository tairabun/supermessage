import { expect, it } from "vitest";
import { formatAddresses, formatDivider, formatListTime, formatTime, initials } from "./format";

const UTC = "UTC";
const at = (day: number, hour = 12, minute = 0) => Date.UTC(2026, 10, day, hour, minute);
const now = at(19, 9);
const inUtc = (options: Intl.DateTimeFormatOptions) => new Intl.DateTimeFormat(undefined, { ...options, timeZone: UTC });

it("shows a sidebar time as the time today, Yesterday, the weekday this week, then the date", () => {
  expect(formatListTime(at(19, 8, 36), UTC, now)).toBe(formatTime(at(19, 8, 36), UTC));
  expect(formatListTime(at(18, 23, 59), UTC, now)).toBe("Yesterday");
  expect(formatListTime(at(14), UTC, now)).toBe(inUtc({ weekday: "long" }).format(at(14)));
  expect(formatListTime(at(12), UTC, now)).toBe(inUtc({ year: "2-digit", month: "numeric", day: "numeric" }).format(at(12)));
});

it("names a divider's day Today or Yesterday, then by weekday, then by date", () => {
  expect(formatDivider(at(19, 8, 8), UTC, now)).toEqual(["Today", formatTime(at(19, 8, 8), UTC)]);
  expect(formatDivider(at(18, 16, 56), UTC, now)[0]).toBe("Yesterday");
  expect(formatDivider(at(15), UTC, now)[0]).toBe(inUtc({ weekday: "long" }).format(at(15)));
  expect(formatDivider(at(2), UTC, now)[0]).toBe(inUtc({ weekday: "short", month: "short", day: "numeric" }).format(at(2)));
});

it("shows every time and day in the zone it is given, not the one the webview started in", () => {
  // 2:30 AM on Nov 19 in New York is still 11:30 PM on Nov 18 in San Francisco.
  const late = Date.UTC(2026, 10, 19, 7, 30);
  const morning = Date.UTC(2026, 10, 19, 14);
  const time = (zone: string) => new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone: zone }).format(late);
  expect(formatTime(late, "America/New_York")).toBe(time("America/New_York"));
  expect(formatTime(late, "America/New_York")).not.toBe(formatTime(late, "America/Los_Angeles"));
  expect(formatDivider(late, "America/New_York", morning)).toEqual(["Today", time("America/New_York")]);
  expect(formatDivider(late, "America/Los_Angeles", morning)).toEqual(["Yesterday", time("America/Los_Angeles")]);
  expect(formatListTime(late, "America/New_York", morning)).toBe(time("America/New_York"));
  expect(formatListTime(late, "America/Los_Angeles", morning)).toBe("Yesterday");
});

it("writes North American numbers as Messages does and leaves everything else alone", () => {

  expect(formatAddresses("+18585046588")).toBe("+1 (858) 504-6588");
  expect(formatAddresses("+18057056416, +14155357414")).toBe("+1 (805) 705-6416, +1 (415) 535-7414");
  for (const other of ["36726", "+442071838750", "+185850465880", "sam@example.com", "Alex Kim"]) expect(formatAddresses(other)).toBe(other);
});

it("takes initials from a contact's name only", () => {
  expect(initials("Alex Kim")).toBe("AK");
  expect(initials("Mary Jane van Dyke")).toBe("MD");
  expect(initials("max")).toBe("M");
  for (const none of [null, "", "36726", "+1 (858) 504-6588", "sam@example.com"]) expect(initials(none)).toBeUndefined();
});
