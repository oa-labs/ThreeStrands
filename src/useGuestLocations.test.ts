import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { ContactProfile } from "./domain";
import { contactProfile } from "./test/contactProfile";
import { guestPlaces, MAX_GUEST_LOCATION_LOOKUPS, useGuestLocations, type GuestLocation } from "./useGuestLocations";

const contacts: ContactProfile[] = [
  contactProfile({ id: "marcus", displayName: "Marcus Webb", addresses: ["marcus@brightwater.example"], location: "12 Main St, Portland, OR" }),
  contactProfile({ id: "priya", displayName: "Priya Natarajan", addresses: ["Priya@Harborlight.example"], location: "  140 Kriess Rd, Butler, PA  " }),
  contactProfile({ id: "theo", displayName: null, addresses: ["theo@harborlight.example"], location: "140 Kriess Rd Butler PA" }),
  contactProfile({ id: "noloc", displayName: "No Location", addresses: ["noloc@example.com"], location: "  " }),
  contactProfile({ id: "me", displayName: "Joel Example", addresses: ["you@example.com"], location: "6480 Steubenville Pike, Pittsburgh, PA" }),
];

/** The contact search matches any field, so a guest's address can find someone else too. */
function mockContacts() {
  return vi.spyOn(mailClient, "listContactProfiles").mockImplementation(async (query = "") =>
    contacts.filter((contact) => JSON.stringify(contact).toLowerCase().includes(query.toLowerCase())));
}

describe("useGuestLocations", () => {
  afterEach(() => { vi.restoreAllMocks(); });

  it("finds the Locations on the contacts of the guests and the owner, the owner as You", async () => {
    const lookup = mockContacts();
    const { result } = renderHook(() => useGuestLocations(["Marcus@Brightwater.example", "priya@harborlight.example", "noloc@example.com", "stranger@example.com"], "You@Example.com", true));
    await waitFor(() => expect(result.current).toHaveLength(3));
    expect(result.current).toEqual([
      { address: "you@example.com", name: "Joel Example", label: "You", location: "6480 Steubenville Pike, Pittsburgh, PA" },
      { address: "marcus@brightwater.example", name: "Marcus Webb", label: "Marcus Webb", location: "12 Main St, Portland, OR" },
      { address: "priya@harborlight.example", name: "Priya Natarajan", label: "Priya Natarajan", location: "140 Kriess Rd, Butler, PA" },
    ]);
    expect(lookup).toHaveBeenCalledTimes(5);
  });

  it("names a contact without a name by its address, and ignores contacts that only mention the address", async () => {
    const theo = contacts[2];
    if (!theo) throw new Error("expected contact");
    vi.spyOn(mailClient, "listContactProfiles").mockResolvedValue([
      contactProfile({ id: "mentions", displayName: "Assistant", addresses: ["assistant@example.com"], notes: "books for theo@harborlight.example", location: "Elsewhere" }),
      theo,
    ]);
    const { result } = renderHook(() => useGuestLocations(["theo@harborlight.example"], undefined, true));
    await waitFor(() => expect(result.current).toHaveLength(1));
    expect(result.current[0]).toMatchObject({ name: "theo@harborlight.example", label: "theo@harborlight.example", location: "140 Kriess Rd Butler PA" });
  });

  it("looks nothing up until enabled, and offers nothing once disabled", async () => {
    const lookup = mockContacts();
    const { result, rerender } = renderHook(({ enabled }) => useGuestLocations(["marcus@brightwater.example"], undefined, enabled), { initialProps: { enabled: false } });
    await act(async () => {});
    expect(lookup).not.toHaveBeenCalled();
    rerender({ enabled: true });
    await waitFor(() => expect(result.current).toHaveLength(1));
    rerender({ enabled: false });
    expect(result.current).toEqual([]);
  });

  it("drops a removed guest at once and does not look up the same people again", async () => {
    const lookup = mockContacts();
    const { result, rerender } = renderHook(({ guests }) => useGuestLocations(guests, undefined, true), { initialProps: { guests: ["marcus@brightwater.example", "priya@harborlight.example"] } });
    await waitFor(() => expect(result.current).toHaveLength(2));
    rerender({ guests: ["marcus@brightwater.example", "priya@harborlight.example"] });
    expect(lookup).toHaveBeenCalledTimes(2);
    lookup.mockImplementation(() => new Promise(() => {}));
    rerender({ guests: ["priya@harborlight.example"] });
    expect(result.current.map((person) => person.name)).toEqual(["Priya Natarajan"]);
  });

  it(`looks up at most ${MAX_GUEST_LOCATION_LOOKUPS} people`, async () => {
    const lookup = vi.spyOn(mailClient, "listContactProfiles").mockResolvedValue([]);
    const guests = Array.from({ length: MAX_GUEST_LOCATION_LOOKUPS + 5 }, (_, index) => `guest${index}@example.com`);
    renderHook(() => useGuestLocations(guests, undefined, true));
    await waitFor(() => expect(lookup).toHaveBeenCalledTimes(MAX_GUEST_LOCATION_LOOKUPS));
  });

  it("offers nothing when the lookup fails", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const lookup = vi.spyOn(mailClient, "listContactProfiles").mockRejectedValue(new Error("Locked"));
    const { result } = renderHook(() => useGuestLocations(["marcus@brightwater.example"], undefined, true));
    await waitFor(() => expect(lookup).toHaveBeenCalled());
    await act(async () => {});
    expect(result.current).toEqual([]);
  });
});

describe("guestPlaces", () => {
  const people: GuestLocation[] = [
    { address: "you@example.com", name: "Joel Example", label: "You", location: "6480 Steubenville Pike, Pittsburgh, PA" },
    { address: "marcus@brightwater.example", name: "Marcus Webb", label: "Marcus Webb", location: "12 Main St, Portland, OR" },
    { address: "priya@harborlight.example", name: "Priya Natarajan", label: "Priya Natarajan", location: "140 Kriess Rd, Butler, PA" },
    { address: "theo@harborlight.example", name: "Theo Park", label: "Theo Park", location: "140 Kriess Rd Butler PA" },
  ];

  it.each([
    ["the start of a first name", "mar", ["12 Main St, Portland, OR"]],
    ["the start of a last name", "WEBB", ["12 Main St, Portland, OR"]],
    ["a whole name with extra spaces", "  marcus   webb ", ["12 Main St, Portland, OR"]],
    ["part of a place, ignoring punctuation", "pittsburgh pa", ["6480 Steubenville Pike, Pittsburgh, PA"]],
    ["the owner's own name", "joel", ["6480 Steubenville Pike, Pittsburgh, PA"]],
  ])("offers places for %s", (_name, text, expected) => {
    expect(guestPlaces(people, text).map((place) => place.location)).toEqual(expected);
  });

  it.each([
    ["the middle of a name", "arcus"],
    ["text in nobody's name or place", "zebra"],
    ["punctuation only", " , "],
  ])("offers nothing for %s", (_name, text) => {
    expect(guestPlaces(people, text)).toEqual([]);
  });

  it.each([["nothing", ""], ["spaces", "  "]])("offers every person's place for %s", (_name, text) => {
    expect(guestPlaces(people, text).map((place) => place.labels)).toEqual([["You"], ["Marcus Webb"], ["Priya Natarajan", "Theo Park"]]);
  });

  it("lists people who share a place together, written as the first of them wrote it", () => {
    expect(guestPlaces(people, "kriess")).toEqual([{ location: "140 Kriess Rd, Butler, PA", labels: ["Priya Natarajan", "Theo Park"] }]);
  });

  it("matches from the first character, since the list holds only the event's people", () => {
    expect(guestPlaces(people, "p").map((place) => place.labels)).toEqual([["You"], ["Marcus Webb"], ["Priya Natarajan", "Theo Park"]]);
  });
});
