import type { Person_Serialize as Person } from "../../bindings";

const DAY = 86_400_000;
const time = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
const weekday = new Intl.DateTimeFormat(undefined, { weekday: "long" });
const shortDate = new Intl.DateTimeFormat(undefined, { year: "2-digit", month: "numeric", day: "numeric" });
const longDate = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric" });

const startOfDay = (at: number): number => new Date(at).setHours(0, 0, 0, 0);

/** Whole days from `at`'s day to `now`'s day. */
const daysAgo = (at: number, now: number): number => Math.round((startOfDay(now) - startOfDay(at)) / DAY);

export const formatTime = (at: number): string => time.format(at);

/** A sidebar row's time, as Messages shows it: the time today, "Yesterday", the weekday this week, else the date. */
export function formatListTime(at: number, now = Date.now()): string {
  const days = daysAgo(at, now);
  return days <= 0 ? formatTime(at) : days === 1 ? "Yesterday" : days < 7 ? weekday.format(at) : shortDate.format(at);
}

/** A timeline divider's day and time, e.g. ["Yesterday", "4:56 PM"]; Messages shows the day in bold. */
export function formatDivider(at: number, now = Date.now()): [day: string, time: string] {
  const days = daysAgo(at, now);
  const day = days <= 0 ? "Today" : days === 1 ? "Yesterday" : days < 7 ? weekday.format(at) : longDate.format(at);
  return [day, formatTime(at)];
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
