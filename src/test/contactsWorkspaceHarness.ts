import { fireEvent, screen } from "@testing-library/react";
import { vi } from "vitest";
import { mailClient } from "../data/client";
import type { ContactProfile } from "../domain";
import { contactProfile } from "./contactProfile";

export const jane: ContactProfile = contactProfile({
  id: "contact:jane@example.com",
  displayName: "Jane Doe",
  role: "Founder",
  addresses: ["jane@example.com"],
  sentCount: 3,
  receivedCount: 2,
  lastInteractedAt: "2026-09-20T00:00:00Z",
});

export const favoriteContact: ContactProfile = {
  ...jane,
  id: "contact:favorite@example.com",
  displayName: "Favorite Person",
  favorite: true,
  addresses: ["favorite@example.com"],
  lastInteractedAt: "2026-09-10T00:00:00Z",
};

export const newerContact: ContactProfile = {
  ...jane,
  id: "contact:newer@example.com",
  displayName: "Newer Person",
  addresses: ["newer@example.com"],
  lastInteractedAt: "2026-09-24T00:00:00Z",
};

// Empty optional fields start collapsed behind an "Add" button.
export const field = (label: string) => {
  const add = screen.queryByRole("button", { name: `Add ${label.toLowerCase()}` });
  if (add) {
    fireEvent.click(add);
    return screen.getByLabelText(label);
  }
  if (!screen.queryByLabelText(label)) {
    fireEvent.click(screen.getByRole("button", { name: "Edit Contact" }));
  }
  return screen.getByLabelText(label);
};

export function createContactsMailClientMock() {
  return {
    rankContactGroupCandidates: vi.fn().mockResolvedValue([]),
    searchEventLocations: vi.fn().mockResolvedValue([]),
    listContactProfiles: vi.fn(),
    getContactProfile: vi.fn(),
    saveContactProfile: vi.fn(),
    deleteContactProfile: vi.fn(),
    contactTimeline: vi.fn(),
    contactGroupTimeline: vi.fn(),
    enrichContact: vi.fn(),
    listKeepInTouch: vi.fn(),
    setKeepInTouch: vi.fn(),
    snoozeKeepInTouch: vi.fn(),
    markContacted: vi.fn(),
    contactFiles: vi.fn(),
    fileStars: vi.fn().mockResolvedValue([]),
    setFileStar: vi.fn().mockResolvedValue(undefined),
    openAttachment: vi.fn(),
    resolveContactIds: vi.fn(),
    listContactGroups: vi.fn(),
    createContactGroup: vi.fn(),
    updateContactGroup: vi.fn(),
    addContactGroupMembers: vi.fn(),
    removeContactGroupMembers: vi.fn(),
    deleteContactGroup: vi.fn(),
    mergeContacts: vi.fn(),
    noteBacklinks: vi.fn(),
  };
}

export function resetContactsMailClientMocks() {
  vi.mocked(mailClient.rankContactGroupCandidates).mockResolvedValue([]);
  vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane]);
  vi.mocked(mailClient.getContactProfile).mockResolvedValue(jane);
  vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
  vi.mocked(mailClient.contactGroupTimeline).mockResolvedValue([]);
  vi.mocked(mailClient.saveContactProfile).mockImplementation(async (request) => ({
    ...jane,
    ...request,
    id: request.id ?? jane.id,
    sentCount: 3,
    receivedCount: 2,
    lastInteractedAt: jane.lastInteractedAt,
  }));
  vi.mocked(mailClient.deleteContactProfile).mockResolvedValue(undefined);
  vi.mocked(mailClient.enrichContact).mockResolvedValue({ suggestions: [], messagesReviewed: 0, hasMore: false });
  vi.mocked(mailClient.listKeepInTouch).mockResolvedValue([]);
  vi.mocked(mailClient.contactFiles).mockResolvedValue({ files: [], total: 0 });
  vi.mocked(mailClient.listContactGroups).mockResolvedValue([]);
}
