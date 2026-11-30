import { UPCOMING_MEETING_DAYS } from "../ContactMeetings";

/**
 * Schedule requests for a single day, excluding the context panel's
 * upcoming-meetings range, which also loads once a calendar is connected.
 */
export function dayRequests(listEvents: { mock: { calls: [string, string, string][] } }) {
  // Count whole calendar days, so a window crossing a clock change (23 or 25 hours long) still counts as its full days.
  return listEvents.mock.calls.filter(([timeMin, timeMax]) => Math.round((Date.parse(timeMax) - Date.parse(timeMin)) / 86_400_000) < UPCOMING_MEETING_DAYS);
}
