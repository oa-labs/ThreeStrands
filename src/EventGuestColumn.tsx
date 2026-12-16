import { useId, useState } from "react";
import { X } from "lucide-react";
import { EmailBadgeField } from "./ContactAddressField";
import { isEmailAddress } from "./emailAddress";
import { attendeeResponseLabel, responseSummaryFor } from "./calendarResponse";
import type { AttendeeResponseStatus } from "./domain";
import { ICON_SIZE } from "./iconSizes";

type GuestRow = {
  key: string;
  kind: "owner" | "organizer" | "guest";
  /** The person's address as entered or reported; the owner row uses the normalized owner address. */
  address: string;
  /** What the row shows first: a display name, the address, or "You" for the owner. */
  name: string;
  isOrganizer: boolean;
  status: AttendeeResponseStatus | undefined;
  /** The invitee-list entry Remove deletes, or null when the row cannot be removed. */
  removable: string | null;
};

/**
 * The guest column of the event editor: who is on the event, whether each
 * person has answered, and the field for inviting more people. The owner
 * always comes first and cannot be removed, and neither can the organizer.
 * People invited during this edit have no answer yet, so their rows show
 * no RSVP badge until the event is saved.
 */
export function EventGuestColumn({ invitees, attendeeNames, attendeeResponses, organizer, ownerAddress, ownerResponseStatus, calendarAccount, disabled, onChange, onPendingChange }: {
  /** The editable invitee addresses, as entered. */
  invitees: string[];
  /** Display names by lowercased address, when the event reports them. */
  attendeeNames?: Record<string, string>;
  /** Each person's RSVP by lowercased address, when the event reports them. */
  attendeeResponses?: Record<string, AttendeeResponseStatus>;
  /** The organizer's lowercased address, when the event reports one. */
  organizer?: string | null;
  /** The calendar owner's address; the owner row stands for this person. */
  ownerAddress: string;
  /** The owner's own RSVP, when the event reports one. */
  ownerResponseStatus?: AttendeeResponseStatus | null;
  /** The account whose calendar holds the event; its mail history ranks suggestions. */
  calendarAccount?: string | null;
  disabled?: boolean;
  onChange(invitees: string[]): void;
  /** The text typed but not yet a badge, so the form can refuse to submit with it. */
  onPendingChange?(text: string): void;
}) {
  const headingId = useId();
  // Names chosen from the field's suggestions during this edit, by lowercased
  // address. The event's own names come first; a chosen name wins over both.
  const [chosenNames, setChosenNames] = useState<ReadonlyMap<string, string>>(new Map());

  const owner = ownerAddress.trim().toLocaleLowerCase();
  const organizerAddress = organizer?.trim().toLocaleLowerCase() || null;

  const namesByAddress = new Map<string, string>();
  for (const [address, name] of Object.entries(attendeeNames ?? {})) {
    const displayName = name.trim();
    if (displayName) namesByAddress.set(address.trim().toLocaleLowerCase(), displayName);
  }
  for (const [address, name] of chosenNames) {
    const displayName = name.trim();
    if (displayName) namesByAddress.set(address.trim().toLocaleLowerCase(), displayName);
  }

  const responsesByAddress = new Map<string, AttendeeResponseStatus>();
  for (const [address, status] of Object.entries(attendeeResponses ?? {})) {
    if (attendeeResponseLabel(status)) responsesByAddress.set(address.trim().toLocaleLowerCase(), status);
  }

  const nameFor = (address: string, fallback: string) => namesByAddress.get(address.toLocaleLowerCase()) ?? fallback;

  const rows: GuestRow[] = [{
    key: "owner",
    kind: "owner",
    address: owner,
    name: "You",
    isOrganizer: organizerAddress !== null && organizerAddress === owner,
    status: ownerResponseStatus ?? undefined,
    removable: null,
  }];
  const seen = new Set(owner ? [owner] : []);

  // The organizer stands with the owner at the top, ahead of the other
  // guests in their existing order, even when the invitee list omits them.
  if (organizerAddress && organizerAddress !== owner) {
    const listed = invitees.find((invitee) => invitee.toLocaleLowerCase() === organizerAddress);
    rows.push({
      key: `organizer:${organizerAddress}`,
      kind: "organizer",
      address: listed ?? organizerAddress,
      name: nameFor(organizerAddress, listed ?? organizerAddress),
      isOrganizer: true,
      status: responsesByAddress.get(organizerAddress),
      removable: null,
    });
    seen.add(organizerAddress);
  }

  for (const invitee of invitees) {
    const address = invitee.toLocaleLowerCase();
    if (seen.has(address)) continue;
    seen.add(address);
    rows.push({
      key: `guest:${address}`,
      kind: "guest",
      address: invitee,
      name: nameFor(invitee, invitee),
      isOrganizer: false,
      status: responsesByAddress.get(address),
      removable: invitee,
    });
  }

  // An address under a name only helps when the name is shared: two people
  // called Sam Smith each show their address, a lone name stands alone.
  const nameCounts = new Map<string, number>();
  for (const row of rows) nameCounts.set(row.name, (nameCounts.get(row.name) ?? 0) + 1);

  // Rows without a remove button keep its space, so every response lines up.
  const anyRemovable = rows.some((row) => row.removable !== null);

  const summary = responseSummaryFor(rows.map((row) => row.status));

  const remove = (row: GuestRow) => {
    if (row.removable === null) return;
    const target = row.removable.toLocaleLowerCase();
    onChange(invitees.filter((invitee) => invitee.toLocaleLowerCase() !== target));
  };

  return (
    <section className="event-guest-column" aria-labelledby={headingId}>
      <h3 id={headingId} className="event-guest-heading">{rows.length} {rows.length === 1 ? "guest" : "guests"}</h3>
      {summary ? <p className="event-guest-summary">{summary}</p> : null}
      <EmailBadgeField label="Invite People" values={invitees} calendarAccount={calendarAccount ?? null} disabled={disabled} onChange={onChange} onPendingChange={onPendingChange} knownNames={namesByAddress} onNamesChange={setChosenNames} showBadges={false} />
      <ul className="event-guest-list">
        {rows.map((row) => {
          const badge = attendeeResponseLabel(row.status);
          const showAddress = (nameCounts.get(row.name) ?? 0) > 1 && row.name !== row.address;
          return (
            // Without badges, the row is where a value that isn't an address shows as invalid.
            <li key={row.key} className={`event-guest-row${row.kind === "guest" && !isEmailAddress(row.address) ? " invalid" : ""}`} data-guest-kind={row.kind}>
              <span className="event-guest-row-text">
                <span className="event-guest-name-line">
                  <span className="event-guest-name" title={row.kind !== "owner" && row.name !== row.address ? row.address : undefined}>{row.name}</span>
                  {row.isOrganizer ? <span className="event-guest-organizer-tag">Organizer</span> : null}
                </span>
                {showAddress ? <span className="event-guest-address">{row.address}</span> : null}
              </span>
              {badge ? <span className="event-guest-response" data-response-status={row.status} aria-label={badge}>{badge}</span> : null}
              {row.removable !== null ? (
                <button type="button" className="btn-icon btn-icon-sm event-guest-remove" aria-label={`Remove ${row.name}`} disabled={disabled} onClick={() => remove(row)}>
                  <X size={ICON_SIZE.sm} aria-hidden="true" />
                </button>
              ) : anyRemovable ? <span className="event-guest-remove-slot" aria-hidden="true" /> : null}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
