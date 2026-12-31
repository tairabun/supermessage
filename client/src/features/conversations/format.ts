import type { Person_Serialize as Person } from "../../bindings";

const DAY = 86_400_000;
const TIME: Intl.DateTimeFormatOptions = { hour: "numeric", minute: "2-digit" };
const WEEKDAY: Intl.DateTimeFormatOptions = { weekday: "long" };
const SHORT_DATE: Intl.DateTimeFormatOptions = { year: "2-digit", month: "numeric", day: "numeric" };
const LONG_DATE: Intl.DateTimeFormatOptions = { weekday: "short", month: "short", day: "numeric" };
/** Numeric Gregorian date parts, whatever the reader's locale writes. */
const CALENDAR_DAY: Intl.DateTimeFormatOptions = { year: "numeric", month: "numeric", day: "numeric", calendar: "gregory", numberingSystem: "latn" };

const formats = new Map<string, Intl.DateTimeFormat>();

/** A formatter for `options` in `zone`, made once per zone. */
function formatter(zone: string, options: Intl.DateTimeFormatOptions, locale?: string): Intl.DateTimeFormat {
  const key = `${zone}\n${locale ?? ""}\n${JSON.stringify(options)}`;
  let format = formats.get(key);
  if (!format) formats.set(key, (format = new Intl.DateTimeFormat(locale, { ...options, timeZone: zone })));
  return format;
}

/** The day `at` falls on in `zone`, counted from 1970-01-01. */
function dayNumber(at: number, zone: string): number {
  const parts = formatter(zone, CALENDAR_DAY, "en-US").formatToParts(at);
  const part = (type: Intl.DateTimeFormatPartTypes) => Number(parts.find((p) => p.type === type)!.value);
  return Date.UTC(part("year"), part("month") - 1, part("day")) / DAY;
}

/** Whole days from `at`'s day to `now`'s day, in `zone`. */
const daysAgo = (at: number, now: number, zone: string): number => dayNumber(now, zone) - dayNumber(at, zone);

/** Every time is shown in `zone`, the Mac's time zone as it is now (app-shell's `useTimeZone`). */
export const formatTime = (at: number, zone: string): string => formatter(zone, TIME).format(at);

/** A sidebar row's time, as Messages shows it: the time today, "Yesterday", the weekday this week, else the date. */
export function formatListTime(at: number, zone: string, now = Date.now()): string {
  const days = daysAgo(at, now, zone);
  return days <= 0 ? formatTime(at, zone) : days === 1 ? "Yesterday" : days < 7 ? formatter(zone, WEEKDAY).format(at) : formatter(zone, SHORT_DATE).format(at);
}

/** A timeline divider's day and time, e.g. ["Yesterday", "4:56 PM"]; Messages shows the day in bold. */
export function formatDivider(at: number, zone: string, now = Date.now()): [day: string, time: string] {
  const days = daysAgo(at, now, zone);
  const day = days <= 0 ? "Today" : days === 1 ? "Yesterday" : days < 7 ? formatter(zone, WEEKDAY).format(at) : formatter(zone, LONG_DATE).format(at);
  return [day, formatTime(at, zone)];
}

/** US and Canadian numbers as Messages writes them, "+1 (858) 504-6588"; anything else unchanged. */
export const formatAddresses = (text: string): string => text.replace(/\+1(\d{3})(\d{3})(\d{4})(?!\d)/g, "+1 ($1) $2-$3");

export const personName = (person: Person): string => person.name ?? formatAddresses(person.address);

/** Up to two initials of a contact's name; none for a phone number, an email address, or a short code. */
export function initials(name: string | null): string | undefined {
  const words = name?.includes("@") ? [] : (name?.split(/\s+/).filter((word) => /^\p{L}/u.test(word)) ?? []);
  if (words.length === 0) return undefined;
  const letters = words.length === 1 ? [words[0]!] : [words[0]!, words.at(-1)!];
  return letters.map((word) => word[0]!.toUpperCase()).join("");
}
