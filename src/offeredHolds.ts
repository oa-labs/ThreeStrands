// Offered-time holds: the times a sent reply offered, kept in ThreeStrands
// only (never written to a calendar) so the meeting card can mark them in
// other conversations. Native code creates them when the message leaves.

import type { HeldBy, HoldRecipient, OfferedSlot } from "./domain";

/** Most times one draft offers; matches `MAX_OFFERED_TIMES_PER_DRAFT` natively. */
export const MAX_OFFERED_TIMES_PER_DRAFT = 20;

/** Dispatched on `window` when holds may have changed: a send left, a booking, or a release. */
export const OFFERED_HOLDS_CHANGED = "threestrands:offered-holds-changed";

export function announceOfferedHoldsChanged() {
  if (typeof window !== "undefined") window.dispatchEvent(new Event(OFFERED_HOLDS_CHANGED));
}

const slotIdentity = (slot: OfferedSlot) => `${Date.parse(slot.start)}|${Date.parse(slot.end)}`;

/**
 * A draft's offered times with `added` appended, without duplicates (the same
 * instants in any offset count once) and keeping at most
 * `MAX_OFFERED_TIMES_PER_DRAFT`, the earliest-added first.
 */
export function mergeOfferedTimes(current: readonly OfferedSlot[] | undefined, added: readonly OfferedSlot[]): OfferedSlot[] {
  const seen = new Set<string>();
  const merged: OfferedSlot[] = [];
  for (const slot of [...(current ?? []), ...added]) {
    const identity = slotIdentity(slot);
    if (seen.has(identity) || merged.length >= MAX_OFFERED_TIMES_PER_DRAFT) continue;
    seen.add(identity);
    merged.push({ start: slot.start, end: slot.end });
  }
  return merged;
}

/** Each person once, by address, in the order first named. */
export function holdPeople(groups: readonly { recipients: readonly HoldRecipient[] }[]): HoldRecipient[] {
  const seen = new Set<string>();
  const people: HoldRecipient[] = [];
  for (const group of groups) {
    for (const person of group.recipients) {
      const key = person.email.toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);
      people.push(person);
    }
  }
  return people;
}

const personName = (person: HoldRecipient) => person.name?.trim() || person.email;

/** "Stan", "Stan and Ana", or "3 people". */
export function peopleShort(people: readonly HoldRecipient[]): string {
  if (people.length > 2) return `${people.length} people`;
  return new Intl.ListFormat(undefined, { type: "conjunction" }).format(people.map(personName));
}

/** Everyone, each with their address, such as "Stan (stan@example.com) and Ana (ana@example.com)". */
export function peopleFull(people: readonly HoldRecipient[]): string {
  return new Intl.ListFormat(undefined, { type: "conjunction" }).format(people.map((person) =>
    person.name?.trim() && person.name.trim() !== person.email ? `${person.name.trim()} (${person.email})` : person.email));
}

/** The chip on a held time, such as "Offered to Stan", with everyone in its description. */
export function heldChip(heldBy: readonly HeldBy[] | undefined): { label: string; description: string } | null {
  const people = holdPeople(heldBy ?? []);
  if (people.length === 0) return null;
  return {
    label: `Offered to ${peopleShort(people)}`,
    description: `Already offered in another conversation to ${peopleFull(people)}.`,
  };
}
