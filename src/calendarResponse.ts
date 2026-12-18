import type { AttendeeResponseStatus, ScheduleEvent } from "./domain";

export function responseLabel(event: ScheduleEvent): string | null {
  switch (event.responseStatus) {
    case "accepted": return "Going";
    case "declined": return "Not going";
    case "tentative": return "Maybe";
    case "needsAction": return "Awaiting response";
    default: return event.canRespond ? "Awaiting response" : null;
  }
}

const ATTENDEE_RESPONSES: [AttendeeResponseStatus, string][] = [
  ["accepted", "Going"], ["declined", "Not going"], ["tentative", "Maybe"], ["needsAction", "Awaiting"],
];

export function attendeeResponseLabel(status: AttendeeResponseStatus | undefined): string | null {
  return ATTENDEE_RESPONSES.find(([candidate]) => candidate === status)?.[1] ?? null;
}

/**
 * Counts a list of RSVPs, for example "2 going, 1 not going", or "All going"
 * when two or more people all accepted. People who have not answered
 * (undefined or null) are not counted.
 */
export function responseSummaryFor(statuses: readonly (AttendeeResponseStatus | undefined | null)[]): string | null {
  // A count that only repeats the number of people says less than "All going".
  if (statuses.length > 1 && statuses.every((status) => status === "accepted")) return "All going";
  const counts = ATTENDEE_RESPONSES.flatMap(([status, label]) => {
    const count = statuses.filter((candidate) => candidate === status).length;
    return count ? [`${count} ${label.toLocaleLowerCase()}`] : [];
  });
  return counts.length ? counts.join(", ") : null;
}

/** The event viewer includes the organizer and the connected account when it took part. */
export function eventAttendeeRows(event: ScheduleEvent) {
  const account = event.accountId.trim().toLowerCase();
  const organizer = event.organizer?.trim().toLowerCase();
  const self = event.canRespond || event.responseStatus ? account : undefined;
  // Schedule attendees normally exclude the calendar's owner. Keep the
  // organizer first and deduplicate addresses when the provider lists both.
  const addresses = new Set([organizer, self, ...(event.attendees ?? []).map((email) => email.trim().toLowerCase())]);
  return [...addresses].filter((email): email is string => Boolean(email)).map((email) => ({
    email,
    isOrganizer: email === organizer,
    isSelf: email === account,
    name: event.attendeeNames?.[email]?.trim() || email,
    status: (email === account ? event.responseStatus : undefined) ?? event.attendeeResponses?.[email],
  }));
}
