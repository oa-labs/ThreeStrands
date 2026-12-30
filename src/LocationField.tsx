import { useId, useState, type KeyboardEvent } from "react";
import { MapPin, UserRound } from "lucide-react";
import { ICON_SIZE } from "./iconSizes";
import { SEARCH_INPUT_ATTRIBUTES } from "./searchInputAttributes";
import { guestPlaces, useGuestLocations } from "./useGuestLocations";
import { placeKey, useLocationSuggestions } from "./useLocationSuggestions";

const NO_GUESTS: readonly string[] = [];

/** A place to offer, with whose contacts it is on when it comes from people. */
interface Option { text: string; labels: string[] }

/**
 * A Location field, in the event dialogs and the contact editor. As the user
 * types, it offers places written on their calendar events, and in the event
 * dialogs the Locations on the contacts of the event's people first, each
 * named for whose it is; whatever they type is still saved as-is.
 * Suggestions appear only after the user edits the field, never for the
 * location it opened with. An empty field lists every person's place when
 * clicked, on Down Arrow, or once a space is typed; nothing is highlighted
 * then, so Return still saves.
 */
export function LocationField({ value, disabled, onChange, visibleLabel = false, placeholder = "Add location", guests = NO_GUESTS, ownAddress }: {
  value: string;
  disabled?: boolean;
  onChange(value: string): void;
  /** Show "Location" above the field, as the contact editor's fields do, instead of only naming it for assistive tech. */
  visibleLabel?: boolean;
  placeholder?: string;
  /** The event's guests, whose contacts' Locations are offered first. */
  guests?: readonly string[];
  /** The calendar owner's address, whose contact's Location is offered as "You". */
  ownAddress?: string;
}) {
  const listId = useId();
  const [edited, setEdited] = useState(false);
  const [dismissed, setDismissed] = useState(true);
  /** -1 while nothing is highlighted. */
  const [activeIndex, setActiveIndex] = useState(0);
  /** Set once the user asks for the people's places in an empty field. */
  const [wantsPeople, setWantsPeople] = useState(false);
  const empty = !value.trim();
  const suggestions = useLocationSuggestions(value, edited && !disabled);
  const people = useGuestLocations(guests, ownAddress, (edited || wantsPeople) && !disabled);
  const fromPeople = guestPlaces(people, value);
  const peoplePlaces = new Set(fromPeople.map((place) => placeKey(place.location)));
  // People's places first; a calendar place written the same way is not listed
  // again, and a suggestion identical to the text adds nothing.
  const options: Option[] = [
    ...fromPeople.map((place) => ({ text: place.location, labels: place.labels })),
    ...suggestions.filter((suggestion) => !peoplePlaces.has(placeKey(suggestion))).map((text) => ({ text, labels: [] })),
  ].filter((option) => option.text.toLocaleLowerCase() !== value.trim().toLocaleLowerCase());
  const open = !dismissed && options.length > 0;
  const active = activeIndex < 0 ? -1 : Math.min(activeIndex, options.length - 1);

  const change = (text: string) => {
    setEdited(true);
    setDismissed(false);
    setActiveIndex(text.trim() ? 0 : -1);
    onChange(text);
  };
  const showPeople = (highlight: number) => {
    setWantsPeople(true);
    setDismissed(false);
    setActiveIndex(highlight);
  };
  const choose = (suggestion: string) => {
    onChange(suggestion);
    setDismissed(true);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (!open) {
      if (event.key === "ArrowDown" && empty && !disabled) {
        event.preventDefault();
        showPeople(0);
      }
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const down = event.key === "ArrowDown";
      setActiveIndex(active < 0 ? (down ? 0 : options.length - 1) : (active + (down ? 1 : -1) + options.length) % options.length);
    } else if (event.key === "Enter" && !event.metaKey && !event.ctrlKey && active >= 0) {
      // Choose rather than submit the form; Command-Return still saves.
      event.preventDefault();
      const option = options[active];
      if (option) choose(option.text);
    } else if (event.key === "Escape") {
      // Close the suggestions, not the dialog.
      event.preventDefault();
      event.stopPropagation();
      setDismissed(true);
    }
  };

  return (
    <div className="event-location-field">
      <label>{visibleLabel ? "Location" : <span className="sr-only">Location</span>}<input
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={open}
        aria-controls={listId}
        aria-activedescendant={open && active >= 0 ? `${listId}-${active}` : undefined}
        {...SEARCH_INPUT_ATTRIBUTES}
        value={value}
        disabled={disabled}
        maxLength={4096}
        placeholder={placeholder || undefined}
        onChange={(event) => change(event.target.value)}
        onKeyDown={onKeyDown}
        onClick={() => { if (empty && !disabled) showPeople(-1); }}
        onBlur={() => setDismissed(true)}
      /></label>
      {open ? (
        <ul className="recipient-suggestions" role="listbox" id={listId} aria-label="Suggested places">
          {options.map((option, index) => (
            <li
              key={option.text}
              id={`${listId}-${index}`}
              role="option"
              aria-selected={index === active}
              aria-label={option.labels.length ? option.text : undefined}
              aria-describedby={option.labels.length ? `${listId}-${index}-people` : undefined}
              className={`event-location-suggestion${index === active ? " active" : ""}`}
              onMouseEnter={() => setActiveIndex(index)}
              onMouseDown={(event) => { event.preventDefault(); choose(option.text); }}
            >
              {option.labels.length ? <UserRound size={ICON_SIZE.xs} aria-hidden="true" /> : <MapPin size={ICON_SIZE.xs} aria-hidden="true" />}
              {/* Whose place it is leads, since people pick by person; the
               * address follows in full to check before choosing. */}
              {option.labels.length ? <span className="event-location-suggestion-people" id={`${listId}-${index}-people`}>{option.labels.join(", ")}</span> : null}
              <span className="event-location-suggestion-place">{option.text}</span>
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
