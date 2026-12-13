import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Providers, queryClient } from "../../../app/providers";
import type { RecipientSuggestion_Serialize as Recipient } from "../../../bindings";
import { conversationQuery } from "../../conversations/queries";
import { addPeople, getSelection, selectConversation } from "../../conversations/selection";
import { alex, summary } from "../../conversations/testing";
import { AddPeople } from "./AddPeople";

const { commands } = vi.hoisted(() => ({
  commands: {
    suggestRecipients: vi.fn<(query: string, limit: number) => Promise<Recipient[]>>(),
    addMember: vi.fn(),
    requestAccessibility: vi.fn(async () => false),
  },
}));
vi.mock("../../../bindings", () => ({
  commands,
  events: Object.fromEntries(
    ["assistantChanged", "assistantDelta", "assistantModelChanged", "menuCommandSelected", "messageStoreChanged", "messageStoreCoverageChanged", "messageStoreReset", "sendingOperationChanged", "settingsChanged", "sourceStatusChanged", "thumbnailReady", "updateAvailable"].map((name) => [name, { listen: async () => () => {} }]),
  ),
}));

const sam: Recipient = { address: "sam@example.com", name: "Sam Lee" };
const jo: Recipient = { address: "+15555550103", name: "Jo Park" };

beforeEach(() => {
  commands.suggestRecipients.mockResolvedValue([alex, sam, jo]);
  commands.addMember.mockResolvedValue(null);
  queryClient.setQueryData(conversationQuery(3).queryKey, summary(3, { is_group: true, members: [alex, { participant: 2, address: "+15555550102", name: null }] }));
  act(() => selectConversation(3));
  act(() => addPeople());
  render(
    <Providers>
      <AddPeople />
    </Providers>,
  );
});

afterEach(() => {
  cleanup();
  queryClient.clear();
  vi.clearAllMocks();
});

const to = () => screen.getByRole("textbox", { name: "To" }) as HTMLInputElement;
const chosen = () => within(screen.getByRole("list", { name: "Recipients" })).queryAllByRole("button").map((b) => b.textContent);

async function choose(name: string): Promise<void> {
  fireEvent.change(to(), { target: { value: name.slice(0, 2) } });
  fireEvent.click(await screen.findByRole("option", { name: new RegExp(name) }));
}

it("opens over a group with the keyboard in its To: field, and never suggests someone already in the group", async () => {
  expect(screen.getByRole("dialog", { name: "Add People" })).toBeTruthy();
  expect(document.activeElement).toBe(to());
  fireEvent.change(to(), { target: { value: "a" } });
  await screen.findByRole("option", { name: /Sam Lee/ });
  expect(screen.queryByRole("option", { name: /Alex Kim/ })).toBeNull();
  expect((screen.getByRole("button", { name: "Add" }) as HTMLButtonElement).disabled).toBe(true);
});

it("adds each person chosen to the group through Messages, one after another, on Return", async () => {
  await choose("Sam Lee");
  await choose("Jo Park");
  fireEvent.keyDown(to(), { key: "Enter" });
  await waitFor(() => expect(getSelection().adding).toBe(false));
  expect(commands.addMember.mock.calls).toEqual([
    ["dm:3", "sam@example.com"],
    ["dm:3", "+15555550103"],
  ]);
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("keeps whoever was not added on its line, and says when Messages may have added them", async () => {
  await choose("Sam Lee");
  await choose("Jo Park");
  commands.addMember.mockResolvedValueOnce(null).mockRejectedValueOnce({ code: "sending.reply_unconfirmed" });
  fireEvent.click(screen.getByRole("button", { name: "Add" }));
  expect((await screen.findByRole("alert")).textContent).toBe("Jo Park may have been added. Check Messages before adding them again.");
  expect(chosen()).toEqual(["Jo Park"]);
  expect(getSelection().adding).toBe(true);
  commands.addMember.mockRejectedValueOnce({ code: "sending.action_unavailable" });
  fireEvent.click(screen.getByRole("button", { name: "Add" }));
  await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Messages couldn't add Jo Park. Only people on iMessage can be added, to an iMessage group."));
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(getSelection().adding).toBe(false);
});

it("starts a New Message to the person of a conversation of two instead, since Messages adds no one to it", () => {
  act(() => selectConversation(4));
  queryClient.setQueryData(conversationQuery(4).queryKey, summary(4));
  act(() => addPeople());
  expect(getSelection()).toMatchObject({ conversation: null, newMessage: true, adding: false, to: [{ address: alex.address, name: alex.name }] });
});
