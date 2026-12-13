import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ContactDetails_Serialize as Details } from "../../../bindings";
import { Providers, queryClient } from "../../../app/providers";
import { alex } from "../testing";
import { contactDetailsQuery } from "../queries";
import { Avatar } from "./Avatar";
import { ContactDetails } from "./ContactDetails";

const { commands } = vi.hoisted(() => ({ commands: {
  getContactDetails: vi.fn<() => Promise<Details | null>>(),
  getContactsAccess: vi.fn(),
} }));
vi.mock("../../../bindings", () => ({ commands, events: new Proxy({}, { get: () => ({ listen: async () => () => {} }) }) }));

const photo = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a2ioAAAAASUVORK5CYII=";
const details: Details = { photo, fields: [
  { kind: "phone", label: "mobile", value: "+1 (555) 555-0101" },
  { kind: "email", label: "work", value: "alex@example.com" },
  { kind: "postal_address", label: "home", value: "1 Example Street\nSan Francisco, CA" },
  { kind: "url", label: "website", value: "https://example.com" },
  { kind: "organization", label: "Company", value: "Example Company" },
] };

beforeEach(() => {
  commands.getContactsAccess.mockResolvedValue("Authorized");
  commands.getContactDetails.mockResolvedValue(details);
});
afterEach(() => { cleanup(); queryClient.clear(); vi.resetAllMocks(); });

it("shows the synced photo and labeled contact fields, with URLs as selectable text", async () => {
  const close = vi.fn();
  render(<Providers><ContactDetails members={[alex]} isOpen onOpenChange={close} /></Providers>);
  expect(await screen.findByText("alex@example.com")).toBeTruthy();
  expect(screen.getByText("Example Company")).toBeTruthy();
  expect(screen.getByText("1 Example Street San Francisco, CA")).toBeTruthy();
  expect(screen.getByText("https://example.com").tagName).toBe("DD");
  const image = document.querySelector("img")!;
  expect(image.getAttribute("src")).toBe(photo);
  fireEvent.error(image);
  expect(document.querySelector("img")).toBeNull();
  expect(screen.getByText("AK")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Done" }));
  expect(close).toHaveBeenCalledWith(false);
});

it("replaces a mounted photo after a profile edit and clears it on revocation", async () => {
  render(<Providers><Avatar members={[alex]} /></Providers>);
  await waitFor(() => expect(document.querySelector("img")?.getAttribute("src")).toBe(photo));
  const replacement = "data:image/gif;base64,R0lGODlhAQABAIAAAP///wAAACH5BAEAAAAALAAAAAABAAEAAAICRAEAOw==";
  commands.getContactDetails.mockResolvedValue({ ...details, photo: replacement });
  await act(() => queryClient.invalidateQueries({ queryKey: contactDetailsQuery(alex.participant).queryKey }));
  await waitFor(() => expect(document.querySelector("img")?.getAttribute("src")).toBe(replacement));
  commands.getContactDetails.mockResolvedValue(null);
  await act(() => queryClient.invalidateQueries({ queryKey: contactDetailsQuery(alex.participant).queryKey }));
  await waitFor(() => expect(document.querySelector("img")).toBeNull());
});

it("explains denied access, falls back for unmatched contacts, and retries read failures", async () => {
  commands.getContactsAccess.mockResolvedValue("Denied");
  commands.getContactDetails.mockRejectedValueOnce({ code: "message_store.db" });
  render(<Providers><ContactDetails members={[alex]} isOpen onOpenChange={() => {}} /></Providers>);
  expect(await screen.findByText(/Allow Supermessage to access Contacts/)).toBeTruthy();
  expect(await screen.findByRole("alert")).toBeTruthy();
  commands.getContactDetails.mockResolvedValue(null);
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(await screen.findByText("No matching contact is available in Contacts.")).toBeTruthy();
});

it("never shows a cached photo once the participant has no contact name", async () => {
  queryClient.setQueryData(contactDetailsQuery(alex.participant).queryKey, details);
  render(<Providers><Avatar members={[{ ...alex, name: null }]} /></Providers>);
  expect(document.querySelector("img")).toBeNull();
});
