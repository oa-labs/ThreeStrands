import { useEffect, useState } from "react";
import { mailClient } from "./data/client";
import { logBackgroundFailure } from "./errors";

/** Shorter text matches too much of a calendar to be worth a search; the native search agrees. */
export const MIN_LOCATION_QUERY_CHARS = 3;
/** Wait for a pause in typing so each keystroke does not search every calendar. */
export const LOCATION_SEARCH_DELAY_MS = 250;

/** Letters and digits only, lowercased: how the native search decides that a place contains the text. */
export function placeKey(text: string): string {
  return text.toLocaleLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
}

/**
 * Places from the user's calendars that contain `text`, searched after a pause
 * in typing. Until the search for new text answers, the earlier places that
 * still contain it stay, so typing narrows the list instead of emptying it.
 * Only the latest text's answer is kept, so a slow search for an earlier
 * prefix never replaces newer suggestions. Disabled or short text clears them.
 */
export function useLocationSuggestions(text: string, enabled: boolean): string[] {
  const [answer, setAnswer] = useState<{ query: string; places: string[] }>({ query: "", places: [] });
  const query = text.trim();
  const searchable = enabled && [...query].length >= MIN_LOCATION_QUERY_CHARS;
  useEffect(() => {
    if (!searchable) {
      setAnswer({ query: "", places: [] });
      return;
    }
    let current = true;
    const timer = setTimeout(() => {
      void mailClient.searchEventLocations(query).then((found) => {
        if (current) setAnswer({ query, places: found });
      }).catch(logBackgroundFailure("Event location lookup"));
    }, LOCATION_SEARCH_DELAY_MS);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [query, searchable]);
  if (!searchable) return [];
  if (answer.query === query) return answer.places;
  const needle = placeKey(query);
  return answer.places.filter((place) => placeKey(place).includes(needle));
}
