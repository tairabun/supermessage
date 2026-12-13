import { expect, it } from "vitest";
import { formatAddresses, formatDivider, formatListTime, formatTime, initials } from "./format";

const at = (day: number, hour = 12, minute = 0) => new Date(2026, 10, day, hour, minute).getTime();
const now = at(19, 9);

it("shows a sidebar time as the time today, Yesterday, the weekday this week, then the date", () => {
  expect(formatListTime(at(19, 8, 36), now)).toBe(formatTime(at(19, 8, 36)));
  expect(formatListTime(at(18, 23, 59), now)).toBe("Yesterday");
  expect(formatListTime(at(14), now)).toBe(new Intl.DateTimeFormat(undefined, { weekday: "long" }).format(at(14)));
  expect(formatListTime(at(12), now)).toBe(new Intl.DateTimeFormat(undefined, { year: "2-digit", month: "numeric", day: "numeric" }).format(at(12)));
});

it("names a divider's day Today or Yesterday, then by weekday, then by date", () => {
  expect(formatDivider(at(19, 8, 8), now)).toEqual(["Today", formatTime(at(19, 8, 8))]);
  expect(formatDivider(at(18, 16, 56), now)[0]).toBe("Yesterday");
  expect(formatDivider(at(15), now)[0]).toBe(new Intl.DateTimeFormat(undefined, { weekday: "long" }).format(at(15)));
  expect(formatDivider(at(2), now)[0]).toBe(new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric" }).format(at(2)));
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
