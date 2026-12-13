import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Providers, queryClient } from "../../../app/providers";
import { emojiQuery } from "../emoji";
import { EmojiPicker } from "./EmojiPicker";

afterEach(() => {
  cleanup();
  queryClient.clear();
});

async function renderPicker() {
  const onChoose = vi.fn();
  const onOpenChange = vi.fn();
  const trigger = { current: document.body.appendChild(document.createElement("button")) };
  render(
    <Providers>
      <EmojiPicker triggerRef={trigger} isOpen onOpenChange={onOpenChange} onChoose={onChoose} />
    </Providers>,
  );
  const grid = await screen.findByRole("listbox", { name: "Emoji" });
  await waitFor(() => expect(within(grid).getAllByRole("option").length).toBeGreaterThan(1000));
  const shown = () => [...grid.querySelectorAll("[data-key]")].map((option) => option.textContent);
  const search = (text: string) => fireEvent.change(screen.getByRole("searchbox", { name: "Search emoji" }), { target: { value: text } });
  return { grid, shown, search, onChoose, onOpenChange };
}

it("lists the emoji Messages offers under its categories, with the search field focused", async () => {
  const { grid, shown } = await renderPicker();
  expect([...grid.querySelectorAll("header")].map((heading) => heading.textContent)).toEqual([
    "Smileys & People",
    "Animals & Nature",
    "Food & Drink",
    "Activity",
    "Travel & Places",
    "Objects",
    "Symbols",
    "Flags",
  ]);
  expect(shown()[0]).toBe("😀");
  expect(within(grid).getByRole("option", { name: "thumbs up" }).textContent).toBe("👍");
  // Neither a skin tone on its own nor an emoji Messages' picker lacks is offered.
  expect(shown()).not.toContain("🏽");
  expect(shown()).not.toContain("👪");
  expect(document.activeElement).toBe(screen.getByRole("searchbox", { name: "Search emoji" }));
});

it("finds emoji by words of their names and keywords, whatever the case or order", async () => {
  const { grid, shown, search } = await renderPicker();
  search("Thumbs up");
  expect(shown()).toEqual(["👍"]);
  // What the styles go by to fade the results in, and the categories back.
  expect(grid.hasAttribute("data-searching")).toBe(true);
  search("up thumb");
  expect(shown()).toEqual(["👍"]);
  search("happy");
  expect(shown()).toContain("😀");
  expect(shown()).not.toContain("😢");
  search("birthday");
  expect(shown()).toContain("🎂");
  // A hyphen breaks words, in a name ("smiling face with heart-eyes") as in what is typed.
  search("heart eyes");
  expect(shown()).toContain("😍");
  search("heart-eyes");
  expect(shown()).toContain("😍");
  search("no such emoji anywhere");
  expect(shown()).toEqual([]);
  expect(screen.getByText("No emoji found")).toBeTruthy();
  search("");
  expect(shown().length).toBeGreaterThan(1000);
  expect(grid.hasAttribute("data-searching")).toBe(false);
});

it("says no emoji were found only once they have loaded", async () => {
  void queryClient.prefetchQuery({ ...emojiQuery, queryFn: () => new Promise<never>(() => {}) });
  render(
    <Providers>
      <EmojiPicker triggerRef={{ current: document.body }} isOpen onChoose={() => {}} />
    </Providers>,
  );
  const field = await screen.findByRole("searchbox", { name: "Search emoji" });
  expect(screen.queryByText("No emoji found")).toBeNull();
  fireEvent.change(field, { target: { value: "happy" } });
  expect(screen.queryByText("No emoji found")).toBeNull();
});

it("chooses with the keyboard from the search field, or with a click, and closes", async () => {
  const { grid, search, onChoose, onOpenChange } = await renderPicker();
  search("party popper");
  const field = screen.getByRole("searchbox", { name: "Search emoji" });
  // React Aria acts on Enter at key up.
  fireEvent.keyDown(field, { key: "ArrowDown" });
  fireEvent.keyDown(field, { key: "Enter" });
  fireEvent.keyUp(field, { key: "Enter" });
  expect(onChoose).toHaveBeenCalledWith("🎉");
  expect(onOpenChange).toHaveBeenCalledWith(false);
  search("red heart");
  fireEvent.click(within(grid).getByRole("option", { name: "red heart" }));
  expect(onChoose).toHaveBeenLastCalledWith("❤️");
});
