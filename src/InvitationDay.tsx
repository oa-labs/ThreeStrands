import { CalendarSearch } from "lucide-react";
import { useId, useMemo, useState } from "react";
import { isDeclined, mergeCalendarCopies } from "./agendaEvents";
import { HoverTooltip } from "./AppChrome";
import { calendarEventRange } from "./calendarInvitations";
import { addDays, eventDate, occursOnDay } from "./calendarTime";
import { ContextSection } from "./ContextSections";
import { DayAgendaEvent, formatAgendaSpan } from "./DayAgendaEvent";
import type { CalendarEventPreview, ScheduleEvent } from "./domain";
import { matchesInvitationDetails } from "./eventMatching";
import { ICON_SIZE } from "./iconSizes";
import { useCalendarSchedule } from "./useCalendarSchedule";
import { isWorkingLocation } from "./WorkingLocation";
import { SlotDayPreview, type InvitationMatchDecision } from "./SlotDayPreview";

const sameUid = (left: string | null | undefined, right: string | null | undefined) =>
  Boolean(left?.trim()) && left?.trim().toLocaleLowerCase() === right?.trim().toLocaleLowerCase();

const overlaps = (event: ScheduleEvent, range: { start: Date; end: Date }) =>
  !event.allDay && new Date(event.start) < range.end && new Date(event.end) > range.start;

/**
 * What else is on the user's calendar the day an invitation is for, so they
 * can answer it without paging the calendar to that date. A timed invitation
 * sits among nearby event cards, says whether its time is free, and marks
 * the events it overlaps. The rest of the day is one expansion away.
 *
 * The invitation's own event is left out, since calendars often add it as
 * tentative before the user answers, and so are events the user declined.
 * Working locations, such as Office or Home, are named on the date line.
 * Renders nothing until the day's schedule loads, or if it cannot load, as
 * the rest of the panel's calendar context does; when only some calendars
 * load, it lists what did without calling the time free.
 */
export function InvitationDay({ invitation, day, timeZone, onShowDay, onOpenEvent }: {
  invitation: CalendarEventPreview;
  /** The local day the invitation starts on. */
  day: Date;
  timeZone: string;
  /** Shows the whole day in the schedule. */
  onShowDay(day: Date): void;
  onOpenEvent(event: ScheduleEvent): void;
}) {
  const previewId = useId();
  const [matchDecision, setMatchDecision] = useState<{ key: string; decision: InvitationMatchDecision } | null>(null);
  const range = useMemo(() => ({ timeMin: day.toISOString(), timeMax: addDays(day, 1).toISOString() }), [day]);
  const { events, loading, error } = useCalendarSchedule({ ...range, timeZone });
  const invited = invitation.allDay ? null : calendarEventRange(invitation);
  const slot = invited ? { start: invited.start.toISOString(), end: invited.end.toISOString() } : null;
  const onDay = events.filter((event) => occursOnDay(event, day));
  // A working location says where the user is, not something they are doing,
  // so it joins the date line, once per place, rather than listing as an event.
  const places = onDay.filter(isWorkingLocation).map((event) => event.title.trim())
    .filter((place, index, all) => all.findIndex((other) => other.toLocaleLowerCase() === place.toLocaleLowerCase()) === index);
  const hasOwnEvent = onDay.some((event) => sameUid(event.uid, invitation.uid));
  const others = onDay
    .filter((event) => !isWorkingLocation(event) && !isDeclined(event) && !sameUid(event.uid, invitation.uid))
    .sort((left, right) => Number(right.allDay) - Number(left.allDay) || eventDate(left).getTime() - eventDate(right).getTime());
  if (others.length === 0 && (loading || error)) return null;

  const previewEvents = slot ? mergeCalendarCopies(others) : others;
  const candidates = slot && !hasOwnEvent ? others.filter((event) => matchesInvitationDetails(invitation, event)) : [];
  const candidate = candidates.length === 1 && previewEvents.includes(candidates[0]) ? candidates[0] : null;
  const matchKey = candidate ? JSON.stringify([
    invitation.uid, invitation.title, invitation.start, invitation.end, invitation.location,
    candidate.accountId, candidate.calendarId, candidate.id, candidate.title,
  ]) : null;
  const decision = matchDecision?.key === matchKey ? matchDecision.decision : null;
  const conflicts = invited ? previewEvents.filter((event) =>
    (event !== candidate || decision === "different") && overlaps(event, invited)).length : 0;
  // With a calendar missing, the day may hold more than it shows, so it is never called free.
  const summary = conflicts > 0 ? `Overlaps ${conflicts === 1 ? "1 event" : `${conflicts} events`}`
    : candidate && decision !== "different" ? (decision === "same" ? "Already on your calendar" : "Possible match")
    : error ? null
    : slot ? `Free ${formatAgendaSpan(slot.start, slot.end, timeZone)}`
    : others.length === 0 ? "Nothing else on your calendar" : null;
  const date = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric" }).format(day);

  return <ContextSection
    id="invitation-day"
    className="context-meetings context-invitation-day"
    title="That day"
    label="Your calendar that day"
    count={others.length}
    note={<span>{date}{places.length > 0 ? <> · <span className="context-invitation-day-place">{places.join(", ")}</span></> : null}{summary ? <> · <span className={conflicts > 0 ? "context-invitation-day-conflict" : undefined}>{summary}</span></> : null}</span>}
    actions={<HoverTooltip title="Show day in schedule" shortcut="t" placement="bottom">
      <button type="button" className="btn-icon btn-icon-sm" aria-label="Show Day in Schedule" onClick={() => onShowDay(day)}><CalendarSearch size={ICON_SIZE.sm} /></button>
    </HoverTooltip>}
    rows={[]}
    closing={slot ? <SlotDayPreview key={`${invitation.uid}:${slot.start}:${slot.end}`}
      id={previewId} slot={slot} timeZone={timeZone}
      events={previewEvents}
      context={{ conflicts: [slot], matched: candidate ? { kind: "invitation", event: candidate, decision } : null }}
      onInvitationMatchDecision={matchKey ? (value) => setMatchDecision({ key: matchKey, decision: value }) : undefined}
      onOpenEvent={onOpenEvent} showResponses />
      : <ol className="slot-day-rows">{others.map((event) => <DayAgendaEvent
        key={`${event.accountId}:${event.calendarId ?? ""}:${event.id}`} event={event} timeZone={timeZone} showResponse onOpenEvent={onOpenEvent} />)}</ol>}
  />;
}
