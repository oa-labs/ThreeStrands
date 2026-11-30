import type { ContactProfile } from "../domain";

/**
 * A saved contact with every optional field empty. A test passes the fields it
 * cares about (at least `id`, `displayName` and `addresses`), so what the
 * assertions depend on stays visible at the call site.
 */
export function contactProfile(overrides: Partial<ContactProfile> = {}): ContactProfile {
  return {
    id: "contact:1", displayName: null, role: null, company: null, location: null, bio: null, notes: null,
    links: [], photoData: null, favorite: false, addresses: [], sentCount: 0, receivedCount: 0,
    lastInteractedAt: null, birthday: null,
    keepInTouch: { intervalDays: null, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null },
    keepInTouchDueAt: null,
    ...overrides,
  };
}
