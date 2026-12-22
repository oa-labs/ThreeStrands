import { AiCancelButton } from "./AiRequestControls";
// The one card for offering open times: compose's Find Times, meeting
// suggestions, and Thread Chat's availability answers all show it.

import { ProposedTimesCard } from "./ProposedTimesCard";
import { type ReactNode, useRef, useState } from "react";
import { Sparkles } from "lucide-react";
import type { AvailabilityCandidate, AvailabilityPreferences, CoworkerCalendars, ScheduleEvent, TimeSearch } from "./domain";
import type { EventIdentity } from "./eventMatching";
import { readAiRequestConfig } from "./aiSettings";
import { mailClient } from "./data/client";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import type { MoreAction } from "./MoreActionsMenu";
import { MeetingScheduler, type CalendarAddition, type EffectiveSearch, type ScheduleSlot } from "./MeetingScheduler";
import { FIND_TIMES_INSTRUCTION_MAX_CHARS, lookaheadRange, planTimeSearch, type SchedulePlan } from "./scheduling";
import { replaceSchedulingSearch, useOfferFormat, useSchedulingSession, type SchedulingSessionKey, type SchedulingSource } from "./schedulingSession";

/** What Find Times shares with the AI provider: a conversation, a draft, or both. Never the calendar. */
export type FindTimesContext = {
  /** A message in the conversation to read, or null for a new message. */
  sourceMessageId: string | null;
  requestOwner?: string;
  draftSubject: string;
  draftText: string;
};

/** Asks the provider which days and hours to search, optionally adjusting the search on screen. */
export function askFindTimes(
  context: FindTimesContext,
  userTimeZone: string,
  adjustment: { instruction: string; current: TimeSearch } | null,
): Promise<TimeSearch> {
  const { provider, model, endpoint } = readAiRequestConfig("finding times", "findTimes");
  const { requestOwner, ...payload } = context;
  return mailClient.findTimes({
    ...payload,
    instruction: adjustment?.instruction ?? null,
    current: adjustment?.current ?? null,
    userTimeZone,
  }, provider, model, endpoint, requestOwner);
}

/**
 * Open times for a plan, with the chips to adjust them and, when Find Times
 * AI is on, a field to adjust them in words. An adjustment replaces the plan
 * and its reason; the card's caller keeps its own plan unchanged. Given a
 * scheduling session, the card shows the session's search instead, and an
 * adjustment replaces the session's search so every place showing it follows.
 */
export function FindTimesCard({
  requestOwner, plan, reason = null, reasonAction = null, preferences, calendarConnected, ai, intoDraft, flexibleOffers,
  onAddToCalendar, onReplyWithTimes, onAcceptTime, onConfirmTime, onOpenCalendarSettings, identity, onOpenCalendarEvent,
  onMatchChange, matchedActions, moreActions, extraActions, coworkers, sender, threadId, sessionKey, onFindOtherTimes,
}: {
  requestOwner?: string | null;
  /** The search to show; a session's own search takes its place. */
  plan?: SchedulePlan;
  /** Why these days were chosen, shown above the times. */
  reason?: string | null;
  /** Shown at the end of the reason, such as a way to read the conversation again. */
  reasonAction?: ReactNode;
  preferences: AvailabilityPreferences;
  calendarConnected: boolean;
  coworkers?: CoworkerCalendars;
  /** Who sent the times an email proposed; see ProposedTimesCard. */
  sender?: { email: string; name: string | null } | null;
  /** Reads what to share when the user adjusts in words; null when Find Times AI is off. */
  ai: (() => FindTimesContext) | null;
  intoDraft?: boolean;
  flexibleOffers?: boolean;
  onAddToCalendar(slot: CalendarAddition): void;
  onReplyWithTimes(slots: AvailabilityCandidate[]): void;
  /** Takes one of the times an email offered; see ProposedTimesCard. */
  onAcceptTime?(slot: ScheduleSlot): void;
  onConfirmTime(slot: ScheduleSlot): void;
  onOpenCalendarSettings(): void;
  /** What the event is called and where, to recognize it already on the calendar. */
  identity?: EventIdentity;
  onOpenCalendarEvent?(event: ScheduleEvent): void;
  onMatchChange?(event: ScheduleEvent | null): void;
  /** Shown with Open in Calendar once the event is on the calendar. */
  matchedActions?: ReactNode;
  moreActions?: MoreAction[];
  /** The caller's own actions, beside the scheduler's while the event is not on the calendar. */
  extraActions?: ReactNode;
  /** The conversation the times are for; see MeetingScheduler. */
  threadId?: string;
  /** The scheduling session whose search the card shows and adjusts. */
  sessionKey?: SchedulingSessionKey;
  /**
   * Sends "Find Other Times" and "Find New Times" to the shared scheduling
   * session, instead of replacing the times here; see MeetingScheduler.
   */
  onFindOtherTimes?(fromDay: string): void;
}) {
  const session = useSchedulingSession(sessionKey ?? null);
  const [adjusted, setAdjusted] = useState<{ key: number; plan: SchedulePlan; reason: string } | null>(null);
  // The user's last choice of format, in every card.
  const [offerFormat, setOfferFormat] = useOfferFormat();
  const flexibleWindows = offerFormat === "windows";
  const [instruction, setInstruction] = useState("");
  const [reading, setReading] = useState(false);
  const [error, setError] = useState("");
  // The search on screen, including chip adjustments, sent back with the user's words.
  const shown = useRef<EffectiveSearch | null>(null);
  const shownReason = session ? session.reason : adjusted?.reason ?? reason;
  const basePlan = session ? session.plan : adjusted?.plan ?? plan;
  // A new search replaces the session's when there is one, so every card showing it follows.
  const replaceSearch = (next: SchedulePlan, nextReason: string, source: SchedulingSource) => {
    if (session && sessionKey) replaceSchedulingSearch(sessionKey, { plan: next, reason: nextReason, source });
    else setAdjusted((previous) => ({ key: (previous?.key ?? 0) + 1, plan: next, reason: nextReason }));
  };

  const adjust = async () => {
    const text = instruction.trim();
    const current = shown.current;
    if (!ai || !text || !current || reading) return;
    setError("");
    setReading(true);
    try {
      const result = await askFindTimes(ai(), preferences.timeZone, {
        instruction: text,
        current: {
          rangeStart: current.query.start,
          rangeEnd: current.query.end,
          durationMinutes: current.durationMinutes,
          meetingType: basePlan?.meetingType ?? null,
          ...current.bounds,
          ...(current.dates?.length ? { dates: current.dates } : {}),
          ...(current.excludedTimes?.length ? { excludedTimes: current.excludedTimes } : {}),
          reason: shownReason ?? "The days shown.",
        },
      });
      replaceSearch(planTimeSearch(result, new Date(), preferences.defaultDurationMinutes), result.reason, { kind: "findTimes" });
      setInstruction("");
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setReading(false);
    }
  };

  const adjustInput = ai ? <>
    <form className="find-times-adjust" onSubmit={(event) => { event.preventDefault(); void adjust(); }}>
      <input
        aria-label="Adjust times"
        value={instruction}
        maxLength={FIND_TIMES_INSTRUCTION_MAX_CHARS}
        placeholder="e.g. Thursday or Friday afternoon"
        disabled={reading}
        onChange={(event) => setInstruction(event.target.value)}
      />
      <button type="submit" className="btn btn-sm" disabled={reading || !instruction.trim()}><Sparkles size={ICON_SIZE.sm} />Adjust</button>
    </form>
    {reading ? <p className="context-status" role="status">Reading the conversation…</p> : null}
    <AiCancelButton owner={requestOwner} command="ai_find_times" />
    {error ? <p className="context-status" role="alert">{error}</p> : null}
  </> : null;

  const effectivePlan = basePlan;
  if (!effectivePlan) return null;
  if (effectivePlan.proposedTimes?.length) return <>
    {shownReason || reasonAction ? <p className="find-times-reason">{shownReason}{shownReason && reasonAction ? " " : null}{reasonAction}</p> : null}
    <ProposedTimesCard times={effectivePlan.proposedTimes} preferences={preferences} meetingType={effectivePlan.meetingType ?? null} sender={sender} calendarConnected={calendarConnected}
      intoDraft={intoDraft} onReplyWithTimes={onReplyWithTimes} onAcceptTime={onAcceptTime} onOpenCalendarSettings={onOpenCalendarSettings}
      onFindOtherTimes={() => replaceSearch(
        { query: lookaheadRange(new Date()), meetingType: effectivePlan.meetingType, durationMinutes: effectivePlan.durationMinutes, durationIsDefault: effectivePlan.durationIsDefault, timeZoneAssumed: false },
        "Finding other times in your usual hours.", { kind: "comingWeek" })} />
  </>;

  return <>
    {shownReason || reasonAction ? <p className="find-times-reason">{shownReason}{shownReason && reasonAction ? " " : null}{reasonAction}</p> : null}
    <MeetingScheduler
      key={session ? `session-${session.revision}` : adjusted?.key ?? 0}
      plan={effectivePlan}
      preferences={preferences}
      calendarConnected={calendarConnected}
      intoDraft={intoDraft}
      offerFormat={flexibleOffers ? { flexibleWindows, onChange: (windows) => setOfferFormat(windows ? "windows" : "times") } : undefined}
      coworkers={coworkers}
      onAddToCalendar={onAddToCalendar}
      onReplyWithTimes={onReplyWithTimes}
      onConfirmTime={onConfirmTime}
      onOpenCalendarSettings={onOpenCalendarSettings}
      identity={identity ?? session?.meeting?.identity}
      onOpenCalendarEvent={onOpenCalendarEvent}
      onMatchChange={onMatchChange}
      matchedActions={matchedActions}
      moreActions={moreActions}
      extraActions={extraActions}
      threadId={threadId}
      sessionKey={session ? sessionKey : undefined}
      onFindOtherTimes={onFindOtherTimes}
      onSearchChange={(effective) => { shown.current = effective; }}
      adjustInput={adjustInput}
    />
  </>;
}
