import { expect, it } from "vitest";
import { mentionable, mentionsIn, mentionTyped } from "./mentions";

const person = (participant: number, name: string | null) => ({ participant, address: `+1555555010${participant}`, name });
const members = [person(1, "Alex Kim"), person(2, "Sam O'Neil"), person(3, "Alex Park"), person(4, null), person(5, "Sam O'Neil")];
const found = (text: string) => mentionsIn(text, members).map(([start, end]) => text.slice(start, end));

it("finds the @names Messages makes mentions of: a first, last, or whole name of one member, at the start of a word", () => {
  expect(found("@sam hi, (@KIM) and @Alex Park!")).toEqual(["@sam", "@KIM", "@Alex Park"]);
  // As Messages reads them: the longest name that fits, whatever follows it.
  expect(found("@Sam O'Neil's and @parker")).toEqual(["@Sam O'Neil", "@park"]);
  // Two members are Alex, so the first name alone names neither; a name inside a word, or a part of one, names no one.
  expect(found("@alex hi sam@kim.com @al @ sam @+15555550104")).toEqual([]);
  expect(mentionsIn("@sam", [])).toEqual([]);
});

it("reads the @name being typed at the caret", () => {
  expect(mentionTyped("hi @sa")).toEqual({ at: 3, name: "sa" });
  expect(mentionTyped("@")).toEqual({ at: 0, name: "" });
  for (const none of ["hi", "a@b", "@sam ", "hi @sam there"]) expect(mentionTyped(none)).toBeUndefined();
});

it("lists the members a typed name starts a word of, once each, by the @name that names them alone", () => {
  expect(mentionable("", members).map(({ mention }) => mention)).toEqual(["@Alex Kim", "@Sam", "@Alex Park"]);
  expect(mentionable("o", members).map(({ person, mention }) => [person.participant, mention])).toEqual([[2, "@Sam"]]);
  expect(mentionable("PA", members).map(({ mention }) => mention)).toEqual(["@Alex Park"]);
  expect(mentionable("x", members)).toEqual([]);
  // A member whose only name is another's last name is told apart by no name.
  expect(mentionable("", [person(1, "Kim"), person(2, "Alex Kim")]).map(({ mention }) => mention)).toEqual(["@Alex"]);
});
