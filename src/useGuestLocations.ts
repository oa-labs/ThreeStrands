import { useEffect, useState } from "react";
import { mailClient } from "./data/client";
import { logBackgroundFailure } from "./errors";
import { normalizeContactAddress } from "./noteEntities";
import { placeKey } from "./useLocationSuggestions";

/** Enough for a large meeting; past this the list of places would be too long to scan. */
export const MAX_GUEST_LOCATION_LOOKUPS = 25;

/** A person on the event whose contact has a Location. */
export interface GuestLocation {
  /** Lowercased email address. */
  address: string;
  /** The contact's name, or the address when it has none. */
  name: string;
  /** "You" for the calendar's owner, otherwise the name. */
  label: string;
  location: string;
}

/** A place written on the contacts of one or more people on the event. */
export interface GuestPlace {
  location: string;
  /** Who it belongs to, in the event's order. */
  labels: string[];
}

/**
 * The Locations on the contacts of the event's guests and its owner, looked up
 * only while `enabled`. A guest removed from the event drops out at once,
 * without waiting for the lookup of the new list.
 */
export function useGuestLocations(guests: readonly string[], ownAddress: string | undefined, enabled: boolean): GuestLocation[] {
  const own = ownAddress ? normalizeContactAddress(ownAddress) : "";
  const addresses = [...new Set([own, ...guests.map(normalizeContactAddress)].filter(Boolean))].slice(0, MAX_GUEST_LOCATION_LOOKUPS);
  const key = addresses.join("\n");
  const [found, setFound] = useState<GuestLocation[]>([]);

  useEffect(() => {
    if (!enabled || !key) return;
    let current = true;
    void Promise.all(key.split("\n").map((address) => mailClient.listContactProfiles(address, 5).then((profiles): GuestLocation | null => {
      const person = profiles.find((profile) => profile.addresses.some((other) => normalizeContactAddress(other) === address));
      const location = person?.location?.trim();
      if (!person || !location) return null;
      const name = person.displayName?.trim() || address;
      return { address, name, label: address === own ? "You" : name, location };
    }))).then((people) => {
      if (current) setFound(people.filter((person): person is GuestLocation => person !== null));
    }, logBackgroundFailure("Guest location lookup"));
    return () => { current = false; };
  }, [key, own, enabled]);

  if (!enabled) return [];
  const listed = new Set(addresses);
  return found.filter((person) => listed.has(person.address));
}

/** Lowercased, with each run of spaces as one, so typed text and a name compare word by word. */
const words = (text: string) => text.trim().toLocaleLowerCase().split(/\s+/u).join(" ");

/**
 * The people's places that match what the user typed: a place containing the
 * text, or belonging to someone whose name has a word starting with it, so
 * "mar" offers Marcus's office. Empty text offers every person's place.
 * People sharing a place are listed together.
 */
export function guestPlaces(people: readonly GuestLocation[], text: string): GuestPlace[] {
  const all = !text.trim();
  const needle = placeKey(text);
  if (!all && !needle) return [];
  const typed = words(text);
  const places = new Map<string, GuestPlace>();
  for (const person of people) {
    const matches = all || placeKey(person.location).includes(needle) || ` ${words(person.name)}`.includes(` ${typed}`);
    if (!matches) continue;
    const key = placeKey(person.location);
    const place = places.get(key);
    if (place) place.labels.push(person.label);
    else places.set(key, { location: person.location, labels: [person.label] });
  }
  return [...places.values()];
}
