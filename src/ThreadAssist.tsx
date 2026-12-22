import { AiCancelButton } from "./AiRequestControls";
import { formatCompactDate } from "./dateFormatting";
import { HiddenSuggestionsNotice } from "./HiddenSuggestionsNotice";
import { useId, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { CalendarCheck, Check, ChevronRight, CircleAlert, CircleCheck, Copy, MapPin, RefreshCw, RotateCcw, Sparkles, Users, Video } from "lucide-react";
import type { ActionProposal, AvailabilityCandidate, AvailabilityPreferences, MeetingProposal, Message, ScheduleEvent, TaskProposal, ThreadDetail } from "./domain";
import type { CalendarAddition, ScheduleSlot } from "./MeetingScheduler";
import { FindTimesCard } from "./FindTimesCard";
import { MoreActionsMenu } from "./MoreActionsMenu";
import { lookaheadRange, meetingProposalKey, planMeeting } from "./scheduling";
import { seedFromMeeting, startSchedulingSession, threadSessionKey } from "./schedulingSession";
import { addDays, localDay, safeWebUrl } from "./calendarTime";
import { meetingBookingUrl } from "./meetingBooking";
import { EventLocation } from "./EventLocation";
import { HoverTooltip } from "./AppChrome";
import { parseAddress } from "./emailAddress";
import { isSummaryStale } from "./threadPresentation";
import { ICON_SIZE } from "./iconSizes";
import { ContextSectionHeader, useRememberedCollapse } from "./ContextSections";
import { latestInvitationMessage, withoutInvitationMeetings } from "./calendarInvitations";
import { focusAvailabilitySection } from "./RecipientSections";
import { formatDue } from "./taskViews";

export const THREAD_ASSIST_ID = "thread-assist";
/** The Suggestions section, beside the Brief; with no brief, Suggestions takes THREAD_ASSIST_ID. */
export const THREAD_SUGGESTIONS_ID = "thread-suggestions";
/** Remembers whether Suggestions is collapsed, apart from the Brief. */
const SUGGESTIONS_COLLAPSE_ID = "thread-assist-suggestions";

/** The most messages a brief sends; mirrors the native `MAX_MESSAGES`. */
export const BRIEF_MAX_MESSAGES = 15;

/** A summary line recapping the conversation before the new messages. */
const EARLIER_PREFIX = /^Earlier:\s*/i;
/** A summary line saying what would complete the conversation. */
const TO_CLOSE_PREFIX = /^To close:\s*/i;

// Suggestions keep their object identity while listed, so a card keeps its
// key — and its calendar check — when an earlier card is discarded.
const proposalKeys = new WeakMap<ActionProposal, string>();
let nextProposalKey = 0;
function proposalKey(proposal: ActionProposal): string {
  let key = proposalKeys.get(proposal);
  if (!key) {
    key = `proposal-${nextProposalKey++}`;
    proposalKeys.set(proposal, key);
  }
  return key;
}

/**
 * AI brief and suggestions for the conversation. `enabled` means a provider
 * is chosen and the feature is switched on; `available` additionally
 * requires a configured provider key.
 */
export type ThreadAssistProps = {
  detail: ThreadDetail;
  /**
   * An AI provider is chosen. Without one, this section is the app's single
   * hint that AI features exist; with one, switched-off features are hidden.
   */
  providerChosen: boolean;
  summary: { enabled: boolean; available: boolean; pending: boolean };
  suggestions: {
    enabled: boolean;
    available: boolean;
    /** Whether suggestions were fetched for this revision; chat may add some without it. */
    requested: boolean;
    proposals: ActionProposal[];
    hiddenCount: number;
    /** Valid suggestions past the per-analysis limit, which weren't shown. */
    extraCount?: number;
    onDiscard(index: number): void;
    onReview(index: number, proposal: ActionProposal, intent: "edit" | "accept"): void;
  };
  /** Calendar checks for meeting suggestions; every outcome is reviewed elsewhere. */
  scheduling: {
    calendarConnected: boolean;
    preferences: AvailabilityPreferences;
    onAddToCalendar(index: number, proposal: MeetingProposal, slot: CalendarAddition): void;
    onReplyWithTimes(slots: AvailabilityCandidate[]): void;
    onConfirmTime(slot: ScheduleSlot): void;
    onOpenCalendarSettings(): void;
    /**
     * Starts the conversation's shared scheduling session for a meeting still
     * to be arranged over a range; the Availability card shows its times.
     * The app owns the session, so this card only asks and focuses.
     */
    onFindTimes?(proposal: MeetingProposal): void;
    /** Opens the calendar event a suggestion is already on the calendar as. */
    onOpenCalendarEvent?(event: ScheduleEvent): void;
    /**
     * Availability lists times this conversation offered. A meeting still to
     * be agreed then points there, rather than offering a dateless Add to
     * Calendar or a second, different set of times.
     */
    offeredTimesShown?: boolean;
    /** The conversation, whose own offered times the card shows and can release. */
    threadId?: string;
  };
  loading: boolean;
  /**
   * A proactive brief will run once the reader has stayed long enough, so
   * what is missing shows as on its way rather than as a button to press.
   */
  upcoming?: boolean;
  /** The user's own addresses, named "you" among a meeting's people. */
  ownEmails?: string[];
  error: string | null;
  /** Runs whatever is missing, or everything when `force` is set. */
  onRun(force: boolean): void;
  onShowSource?(threadId: string, messageId: string): void;
  onOpenSettings(): void;
};

/** Explains suggestions left out because one email produced more than are shown at once. */
export function extraSuggestionsText(count: number): string {
  return count === 1
    ? "1 more suggestion wasn\u2019t shown. Ask about it by name to add it."
    : `${count} more suggestions weren\u2019t shown. Ask about one by name to add it.`;
}

export function describeAnalysisError(message: string): { summary: string; retryable: boolean } {
  if (/^(the )?ai provider returned/i.test(message) || /^the ai provider (cited|included)/i.test(message)) {
    return {
      summary: "The AI's response couldn't be read. Try again, or choose a different model in AI settings.",
      retryable: true,
    };
  }
  if (/error sending request|timed out|connection|dns/i.test(message)) {
    return { summary: "Couldn't reach the AI provider. Check your connection and try again.", retryable: true };
  }
  if (/ran out of output space|queue is busy/i.test(message)) {
    return { summary: message, retryable: true };
  }
  return { summary: message, retryable: false };
}

/**
 * What the brief covered: how many of the conversation's messages were new
 * to it, and how many were sent. `newCount` equals `coveredCount` when the
 * brief read the whole conversation.
 */
export function briefScope(detail: ThreadDetail): { newCount: number; coveredCount: number; sentCount: number } {
  const { thread } = detail;
  const revision = thread.summaryRevision ?? thread.lastMessageAt;
  const covered = detail.messages.filter((message) => message.sentAt <= revision);
  const focusFrom = thread.summaryFocusFrom;
  const newCount = focusFrom ? covered.filter((message) => message.sentAt >= focusFrom).length : covered.length;
  return { newCount, coveredCount: covered.length, sentCount: Math.min(covered.length, BRIEF_MAX_MESSAGES) };
}

export function summaryLines(summary: string): string[] {
  return summary
    .split("\n")
    .map((line) => line.replace(/^[-•]\s*/, "").trim())
    .filter(Boolean);
}

const normalizedBriefText = (text: string) => text
  .replace(TO_CLOSE_PREFIX, "").replace(EARLIER_PREFIX, "")
  .trim().replace(/\s+/g, " ").replace(/[\s.!?;:,…]+$/, "").toLowerCase();

/** True when a source's claim only restates a line of the brief. */
export function repeatsBriefLine(claim: string, lines: string[]): boolean {
  const normalized = normalizedBriefText(claim);
  return normalized !== "" && lines.some((line) => normalizedBriefText(line) === normalized);
}

export function summaryClipboardText(summary: string): string {
  const lines = summaryLines(summary);
  return lines.length === 1 ? lines[0] : lines.map((line) => `- ${line}`).join("\n");
}

// Suffixes and company forms that follow a comma without reversing a name.
const NAME_SUFFIX = /^(jr|sr|ii|iii|iv|phd|md|esq|inc|llc|ltd|co|corp)\.?$/i;

/** Turns a directory-style "Last, First" into "First Last"; anything else stays as written. */
export function participantName(name: string): string {
  const parts = name.split(",").map((part) => part.trim());
  if (parts.length !== 2) return name;
  const [last, first] = parts;
  if (!last || !first || /\s/.test(last) || NAME_SUFFIX.test(first)) return name;
  return `${first} ${last}`;
}

const LOCATION_URL = /https?:\/\/[^\s<>"]+/;

/**
 * Where a meeting happens, split into its place and a link to join it. The
 * link comes from the calendar copy when there is one, otherwise from a web
 * address written in the location; the place keeps any other words.
 */
export function meetingPlace(location: string | null, calendarConferenceUrl: string | null | undefined): { place: string; joinUrl: string | null } {
  const text = location ?? "";
  // Trailing punctuation belongs to the sentence, not the address.
  const written = text.match(LOCATION_URL)?.[0].replace(/[.,;:!?)\]]+$/, "") ?? null;
  const joinUrl = safeWebUrl(calendarConferenceUrl) ?? safeWebUrl(written);
  // Only words left around a removed address lose their joining punctuation; "Main St." keeps its period.
  const place = written && joinUrl === safeWebUrl(written)
    ? text.replace(LOCATION_URL, "").replace(/\s+/g, " ").replace(/^[\s,;:·.-]+|[\s,;:·.-]+$/g, "")
    : text.trim();
  return { place, joinUrl };
}

/** A suggestion's people, naming the user as "you", last; empty when the user is the only one. */
export function participantsText(participants: string[], ownEmails: string[], ownNames: string[] = []): string {
  const own = new Set(ownEmails.map((email) => email.trim().toLowerCase()));
  const names = new Set(ownNames.map((name) => name.trim().toLowerCase()).filter(Boolean));
  // The AI may name the user without an address, as their name appears in the conversation.
  const isOwn = (participant: string) => {
    const { name, email } = parseAddress(participant);
    return own.has(email.trim().toLowerCase()) || (!email.includes("@") && names.has(name.trim().toLowerCase()));
  };
  const others = [...new Set(participants.filter((participant) => !isOwn(participant)).map((participant) => participantName(parseAddress(participant).name || participant)))];
  if (others.length === 0) return "";
  return new Intl.ListFormat(undefined, { type: "conjunction" }).format(participants.some(isOwn) ? [...others, "you"] : others);
}

/** The names the user's own addresses carry in a conversation, such as "Sam Rivera". */
export function ownNamesIn(messages: readonly Pick<Message, "sender" | "recipients" | "cc">[], ownEmails: string[]): string[] {
  const own = new Set(ownEmails.map((email) => email.trim().toLowerCase()));
  const names = messages.flatMap((message) => [message.sender, ...message.recipients, ...(message.cc ?? [])])
    .map(parseAddress)
    .filter(({ name, email }) => own.has(email.trim().toLowerCase()) && name !== email)
    .map(({ name }) => name);
  return [...new Set(names)];
}

/**
 * What a suggestion may have wrong, named so the user knows what to check:
 * the AI's own note, otherwise what the app can tell for itself. Null when
 * nothing needs a look.
 */
export function uncertaintyNote(proposal: ActionProposal): string | null {
  // Meetings default to the user's timezone, which the scheduler labels, so
  // only a task with an unzoned time is missing something the app can't fill.
  if (proposal.type === "task" && proposal.dueKind === "datetime" && !proposal.timeZone) return "Time zone not stated";
  if (proposal.confidence >= 0.75) return null;
  if (proposal.uncertain) return proposal.uncertain;
  if (proposal.type === "meeting" && proposal.intent === "schedule" && proposal.durationMinutes == null) return "Length not stated";
  return "Some details may be wrong";
}

/**
 * Everyone else who wrote or received a message in the conversation, as
 * lowercased addresses, so a calendar event they are on at a suggestion's
 * time reads as that suggestion already added.
 */
export function conversationPeople(messages: readonly Pick<Message, "sender" | "recipients" | "cc">[], ownEmails: string[]): string[] {
  const own = new Set(ownEmails.map((email) => email.trim().toLowerCase()));
  const people = messages.flatMap((message) => [message.sender, ...message.recipients, ...(message.cc ?? [])])
    .map((address) => parseAddress(address).email.trim().toLowerCase())
    .filter((email) => email.includes("@") && !own.has(email));
  return [...new Set(people)].sort();
}

/** Display names of the conversation's other senders, for recognizing org-related calendar events. */
export function conversationSenderNames(messages: readonly Pick<Message, "sender">[], ownEmails: string[]): string[] {
  const own = new Set(ownEmails.map((email) => email.trim().toLowerCase()));
  const names = messages
    .map((message) => parseAddress(message.sender))
    .filter(({ name, email }) => {
      const normalizedEmail = email.trim().toLowerCase();
      const trimmedName = name.trim();
      return Boolean(trimmedName) && !own.has(normalizedEmail) && trimmedName.toLowerCase() !== normalizedEmail;
    })
    .map(({ name }) => name.trim());
  return [...new Set(names)].sort();
}

/** When a suggested task is due, as task lists show it, with the time when one was given: "Tomorrow, 11:00 AM". */
export function proposalDueText(proposal: Pick<TaskProposal, "dueKind" | "dueValue">): string | null {
  if (!proposal.dueValue || proposal.dueKind === "none") return null;
  const at = new Date(proposal.dueKind === "date" ? `${proposal.dueValue}T12:00:00` : proposal.dueValue);
  if (Number.isNaN(at.getTime())) return null;
  const date = formatDue({ dueKind: proposal.dueKind, dueValue: proposal.dueValue });
  if (proposal.dueKind !== "datetime") return date;
  return `${date}, ${new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" }).format(at)}`;
}

/**
 * A task to come back to a meeting still to be arranged, due tomorrow. It
 * goes through the same task review as any suggested task, citing the
 * meeting's evidence, and leaves the meeting suggestion in place.
 */
export function reminderTask(meeting: MeetingProposal, now: Date): TaskProposal {
  const words = meeting.rawTimeLanguage.trim();
  return {
    type: "task",
    kind: "action",
    title: `Reply with times: ${meeting.title}`,
    notes: /[\p{L}\p{N}]/u.test(words) ? `Asked for \u201c${words}\u201d` : null,
    dueKind: "date",
    dueValue: localDay(addDays(now, 1)),
    timeZone: null,
    repeatIntervalDays: null,
    confidence: meeting.confidence,
    evidence: meeting.evidence,
  };
}

/**
 * A follow-up task for a meeting still to be arranged over an open-ended
 * range, due tomorrow. Suggestions renders this card instead of a second
 * Find Times button, while the underlying meeting keeps its extracted range
 * available to the panel's Find Times button.
 */
export function scheduleFollowUpTask(meeting: MeetingProposal, now: Date): TaskProposal {
  const title = meeting.title.trim();
  const words = meeting.rawTimeLanguage.trim();
  const hasWords = /[\p{L}\p{N}]/u.test(words);
  return {
    type: "task",
    kind: "action",
    title: /^schedule\b/i.test(title) ? title : `Schedule: ${title}`,
    notes: hasWords ? `Asked for \u201c${words}\u201d` : null,
    dueKind: "date",
    dueValue: localDay(addDays(now, 1)),
    timeZone: null,
    repeatIntervalDays: null,
    confidence: meeting.confidence,
    uncertain: meeting.uncertain ?? null,
    evidence: meeting.evidence,
  };
}

/**
 * One suggestion. Edit and Dismiss sit in the header's ⋯ on every card, so
 * the only row of buttons is the card's main actions. Open-ended range
 * meetings without a booking link render as follow-up Task cards while
 * keeping their extracted range in the underlying proposal for the panel's
 * Find Times button. A meeting's quote of the email's time words opens the
 * evidence it came from; once the meeting is on the calendar the scheduler
 * shows when it is, so the card drops the quote and moves its own actions
 * into the scheduler's row: Dismiss beside Open in Calendar, Edit in ⋯. A
 * meeting found on the calendar needs nothing more from the user, so the
 * card folds to one line that opens it there; the hidden card keeps
 * checking, so the suggestion returns if the event goes.
 */
function ProposalCard({ proposal, index, source, suggestions, scheduling, ownEmails, ownNames, people: conversation, senderNames, bookingUrl }: {
  proposal: ActionProposal;
  index: number;
  source: string | null;
  suggestions: Pick<ThreadAssistProps["suggestions"], "onDiscard" | "onReview">;
  scheduling: ThreadAssistProps["scheduling"];
  ownEmails: string[];
  ownNames: string[];
  /** The conversation's other people, to recognize an event already on the calendar. */
  people: string[];
  /** Display names of the conversation's other senders, for org/venue cues. */
  senderNames: string[];
  bookingUrl: string | null;
}) {
  const [offerOwnTimes, setOfferOwnTimes] = useState(false);
  const schedulerId = useId();
  const [matchedEvent, setMatchedEvent] = useState<ScheduleEvent | null>(null);
  const matched = matchedEvent !== null;
  const now = new Date();
  const meeting = proposal.type === "meeting" ? proposal : null;
  const meetingIdentity = meeting ? { title: meeting.title, location: meeting.location, sourceMessageId: meeting.evidence.sourceMessageId, people: conversation, senderNames } : undefined;
  const suggestionPlan = meeting ? planMeeting(meeting, now, scheduling.preferences.defaultDurationMinutes) : null;
  // A meeting still to be arranged over a range searches in Availability,
  // not here; checked times (exact, announced, dated, undated) stay.
  const isRangeMeeting = Boolean(meeting && meeting.intent === "schedule" && suggestionPlan?.query?.kind === "range" && !scheduling.offeredTimesShown);
  const rangeTask = isRangeMeeting && !bookingUrl && meeting ? scheduleFollowUpTask(meeting, now) : null;
  const displayProposal: ActionProposal = rangeTask ?? proposal;
  const note = uncertaintyNote(displayProposal);
  const kind = displayProposal.type === "task" ? "Task" : displayProposal.intent === "attend" ? "Event" : "Meeting";
  const edit = () => suggestions.onReview(index, displayProposal, "edit");
  const dismiss = <button type="button" className="btn btn-sm" onClick={() => suggestions.onDiscard(index)}>Dismiss</button>;
  const where = displayProposal.type === "meeting" ? meetingPlace(displayProposal.location, matchedEvent?.conferenceUrl) : null;
  const people = displayProposal.type === "meeting" ? participantsText(displayProposal.participants, ownEmails, ownNames) : "";
  // The email's own words, quoted so they read as what was asked rather than as a description.
  // Punctuation-only AI placeholders carry no timing; keep the evidence under its generic label.
  const quote = displayProposal.type === "meeting" && !matched && /[\p{L}\p{N}]/u.test(displayProposal.rawTimeLanguage) ? displayProposal.rawTimeLanguage : null;
  const hasResolvedTime = Boolean(
    suggestionPlan?.query?.kind === "specific"
    || suggestionPlan?.day
    || (meeting?.normalizedStart && Number.isFinite(Date.parse(meeting.normalizedStart)))
    || (meeting?.eventDate && /^\d{4}-\d{2}-\d{2}$/.test(meeting.eventDate)),
  );
  const evidence = <details className="proposal-evidence">
    <summary aria-label={quote ? `From the email: ${quote}` : undefined}>
      <ChevronRight className="proposal-evidence-chevron" size={ICON_SIZE.xs} aria-hidden="true" />
      {quote ? <span className="proposal-time-language">{quote}</span> : "From the email"}
    </summary>
    <blockquote>{proposal.evidence.excerpt}</blockquote>{source ? <small>{source}</small> : null}
  </details>;
  // Brings the shared times into view and puts focus on the first one that can be chosen.
  const showOfferedTimes = focusAvailabilitySection;
  // The app starts this meeting's session in Availability (unless it is
  // already showing); this card brings that card into view.
  const findTimes = () => {
    if (meeting) scheduling.onFindTimes?.(meeting);
    showOfferedTimes();
  };
  // Other times for a checked meeting search from that day forward in the
  // shared session, keeping the meeting's length, instead of in place.
  const threadId = scheduling.threadId;
  const onFindOtherTimes = meeting && meetingIdentity && threadId ? (fromDay: string) => {
    const seed = seedFromMeeting(meeting, meetingProposalKey(meeting), meetingIdentity, new Date(), scheduling.preferences.defaultDurationMinutes);
    const day = new Date(fromDay);
    day.setHours(0, 0, 0, 0);
    startSchedulingSession(threadSessionKey(threadId), {
      ...seed,
      plan: { ...seed.plan, query: lookaheadRange(new Date(Math.max(day.getTime(), Date.now()))) },
      reason: "Other times for this meeting in your usual hours.",
    });
    showOfferedTimes();
  } : undefined;
  // Not an AI request: the reminder is reviewed like any other suggested task.
  // A less common choice than offering times, so it waits in the ⋯ menu with Edit and Dismiss.
  const remind = displayProposal.type === "meeting" && displayProposal.intent === "schedule"
    ? [{ label: "Remind Me", onSelect: () => suggestions.onReview(-1, reminderTask(displayProposal, new Date()), "accept") }]
    : [];
  const due = displayProposal.type === "task" ? proposalDueText(displayProposal) : null;
  const onCalendar = matchedEvent ? <p className="proposal-on-calendar">
    <CircleCheck size={ICON_SIZE.xs} aria-hidden="true" />
    <span><strong>{displayProposal.title}</strong> is already on your calendar{titlesDiffer(displayProposal.title, matchedEvent.title) ? <> as {matchedEvent.title}</> : null}.</span>
    {where?.joinUrl || scheduling.onOpenCalendarEvent ? <span className="proposal-on-calendar-actions">
    {where?.joinUrl ? <a className="proposal-on-calendar-join" href={where.joinUrl} title={where.joinUrl} onClick={(event) => { event.preventDefault(); void openUrl(where.joinUrl!); }}><Video size={ICON_SIZE.sm} aria-hidden="true" />Join</a> : null}
    {scheduling.onOpenCalendarEvent ? <button type="button" className="btn-link" onClick={() => scheduling.onOpenCalendarEvent!(matchedEvent)}><CalendarCheck size={ICON_SIZE.sm} aria-hidden="true" />Open in Calendar</button> : null}
    </span> : null}
  </p> : null;
  return <>{onCalendar}<article className="action-proposal-card" hidden={matched}>
    <div className="action-proposal-card-top">
      <div className="action-proposal-card-header">
        <span className="proposal-kind">{kind}</span>
      </div>
      {matched ? null : <MoreActionsMenu label="More actions" actions={[{ label: "Edit", onSelect: edit }, ...remind, { label: "Dismiss", onSelect: () => suggestions.onDiscard(index) }]} />}
    </div>
    <strong>{displayProposal.title}</strong>
    {note ? <p className="proposal-uncertain">
      <CircleAlert size={ICON_SIZE.xs} aria-hidden="true" /><span>{note}</span>
    </p> : null}
    {displayProposal.type === "meeting" ? <>
      {quote ? evidence : matched || hasResolvedTime ? null : <p>Time not specified</p>}
      {where?.joinUrl ? <p className="proposal-detail"><Video size={ICON_SIZE.sm} aria-hidden="true" /><span>
        {where.place ? <>{where.place} · </> : null}
        {/* The address shows on hover, since it came from the email or the calendar rather than from ThreeStrands. */}
        <a href={where.joinUrl} title={where.joinUrl} onClick={(event) => { event.preventDefault(); void openUrl(where.joinUrl!); }}>{where.place ? "Join" : "Join video meeting"}</a>
      </span></p> : where?.place ? <p className="proposal-detail"><MapPin size={ICON_SIZE.sm} aria-hidden="true" /><span><EventLocation location={where.place} /></span></p> : null}
      {people ? <p className="proposal-detail"><Users size={ICON_SIZE.sm} aria-hidden="true" /><span>{people}</span></p> : null}
    </> : displayProposal.notes || due ? <p>{[displayProposal.notes, due ? `Due ${due}` : null].filter(Boolean).join(" · ")}</p> : null}
    {bookingUrl ? <div className="proposal-actions">
      <a className="btn btn-sm btn-primary" href={bookingUrl} title={bookingUrl} onClick={(event) => { event.preventDefault(); void openUrl(bookingUrl); }}>Open booking page</a>
      <button type="button" className="btn btn-sm" aria-expanded={offerOwnTimes} aria-controls={schedulerId} onClick={() => setOfferOwnTimes((shown) => !shown)}>Offer my own times</button>
    </div> : null}
    {displayProposal.type === "meeting" ? <div id={schedulerId} hidden={Boolean(bookingUrl) && !offerOwnTimes}>
    {isRangeMeeting ? <div className="meeting-scheduler" role="group" aria-label="Schedule">
      <div className="meeting-scheduler-actions">
        <button type="button" className="btn btn-sm btn-primary" onClick={findTimes}>Find Times</button>
      </div>
    </div> : displayProposal.intent === "schedule" && scheduling.offeredTimesShown ? <div className="meeting-scheduler" role="group" aria-label="Schedule">
      <p className="context-status">The email offers times for this meeting.</p>
      <div className="meeting-scheduler-actions">
        <button type="button" className="btn btn-sm btn-primary" onClick={showOfferedTimes}>Choose a Time in Availability</button>
      </div>
    </div> : <FindTimesCard
      key={[displayProposal.intent, displayProposal.normalizedStart, displayProposal.normalizedEnd, displayProposal.eventDate, displayProposal.searchRangeStart, displayProposal.searchRangeEnd, displayProposal.weekdays?.join(","), displayProposal.durationMinutes, displayProposal.timeZone].join("|")}
      plan={planMeeting(displayProposal, new Date(), scheduling.preferences.defaultDurationMinutes)}
      preferences={scheduling.preferences}
      calendarConnected={scheduling.calendarConnected}
      // The AI section stays read-only; Thread Chat is where to ask for other days in words.
      ai={null}
      onAddToCalendar={(slot) => scheduling.onAddToCalendar(index, displayProposal, slot)}
      onReplyWithTimes={scheduling.onReplyWithTimes}
      onConfirmTime={scheduling.onConfirmTime}
      onOpenCalendarSettings={scheduling.onOpenCalendarSettings}
      identity={meetingIdentity}
      onOpenCalendarEvent={scheduling.onOpenCalendarEvent}
      onMatchChange={setMatchedEvent}
      threadId={scheduling.threadId}
      onFindOtherTimes={onFindOtherTimes}
      matchedActions={dismiss}
      moreActions={[{ label: "Edit", onSelect: edit }]}
    />}
    </div> : null}
    {displayProposal.type === "task" ? <div className="proposal-actions">
      <button type="button" className="btn btn-sm btn-primary" onClick={() => suggestions.onReview(index, displayProposal, "accept")}>Add Task…</button>
    </div> : null}
    {quote ? null : evidence}
  </article></>;
}

/** Whether the calendar names an event differently enough to say what it is called there. */
function titlesDiffer(suggested: string, calendar: string): boolean {
  return suggested.trim().toLocaleLowerCase() !== calendar.trim().toLocaleLowerCase();
}

export function ThreadAssist({ detail, providerChosen, summary, suggestions, scheduling, loading, upcoming = false, ownEmails = [], error, onRun, onShowSource, onOpenSettings }: ThreadAssistProps) {
  const { thread } = detail;
  const ownNames = ownNamesIn(detail.messages ?? [], ownEmails);
  const people = conversationPeople(detail.messages ?? [], ownEmails);
  const senderNames = conversationSenderNames(detail.messages ?? [], ownEmails);
  const [copiedSummary, setCopiedSummary] = useState<string | null>(null);
  const [copyFailed, setCopyFailed] = useState(false);
  const [collapsed, toggleCollapsed] = useRememberedCollapse(THREAD_ASSIST_ID);
  const [suggestionsCollapsed, toggleSuggestionsCollapsed] = useRememberedCollapse(SUGGESTIONS_COLLAPSE_ID);
  const bodyId = useId();
  const suggestionsId = useId();
  const suggestionsHeadingId = useId();
  if (!providerChosen) {
    return <section id={THREAD_ASSIST_ID} className="context-section thread-assist" aria-label="Brief">
      <p className="context-status">Set up AI to get a brief of each conversation, suggested next steps, and answers to your questions about it.</p>
      <button type="button" className="btn-link context-link-button" onClick={onOpenSettings}>Set Up AI</button>
    </section>;
  }
  // Switched off on purpose: nothing to show, and no reminder.
  if (!summary.enabled && !suggestions.enabled) return null;
  if (!summary.available && !suggestions.available) {
    return <section id={THREAD_ASSIST_ID} className="context-section thread-assist" aria-label="Brief">
      <p className="context-status">Set up an AI provider and API key in AI settings to get a brief of this conversation.</p>
      <button type="button" className="btn-link context-link-button" onClick={onOpenSettings}>AI Settings</button>
    </section>;
  }

  const title = summary.available ? "Brief" : "Suggestions";
  const summaryText = summary.available ? thread.summary : null;
  const copied = Boolean(summaryText) && copiedSummary === summaryText;
  const stale = Boolean(summaryText) && isSummaryStale(thread);
  const missingSummary = summary.available && !summaryText;
  const missingSuggestions = suggestions.available && !suggestions.requested;
  const waiting = upcoming && (missingSummary || missingSuggestions || stale);
  const busy = loading || summary.pending || waiting;
  // A queued refresh also keeps the old brief visible, with its updating
  // state here rather than implying that only suggestions are coming.
  const readingBrief = summary.available && (summary.pending || (busy && !summaryText) || (waiting && stale));
  const lookingForSuggestions = suggestions.available && !readingBrief && (loading || (waiting && missingSuggestions));
  const generated = Boolean(summaryText) || suggestions.requested;
  const visibleProposals = withoutInvitationMeetings(suggestions.proposals, detail);
  const noSuggestions = suggestions.requested && suggestions.proposals.length === 0 && suggestions.hiddenCount === 0 && !suggestions.extraCount;
  const failure = error ? describeAnalysisError(error) : null;
  // Asking for suggestions belongs where they will appear, not in the Brief's header.
  const offerSuggestions = !failure && !busy && missingSuggestions && !missingSummary;
  // With nothing suggested, a brief already says whether anything is needed,
  // so an empty Suggested section would only repeat it.
  const showSuggestions = lookingForSuggestions || offerSuggestions || (suggestions.available && (suggestions.requested || visibleProposals.length > 0)
    && (visibleProposals.length > 0 || !latestInvitationMessage(detail) || suggestions.hiddenCount > 0 || Boolean(suggestions.extraCount))
    && !(noSuggestions && !lookingForSuggestions && summaryText));
  const messageSource = (messageId: string) => {
    const message = detail.messages.find((candidate) => candidate.id === messageId);
    if (!message) return null;
    const sender = parseAddress(message.sender);
    return `${sender.name || sender.email} · ${formatCompactDate(new Date(message.sentAt))}`;
  };
  const copyBrief = async () => {
    if (!summaryText) return;
    setCopyFailed(false);
    try {
      await navigator.clipboard.writeText(summaryClipboardText(summaryText));
      setCopiedSummary(summaryText);
    } catch {
      setCopyFailed(true);
    }
  };

  const briefButton = (
    <HoverTooltip title="Get Brief" shortcut="i" placement="bottom">
      <button type="button" className="btn btn-sm thread-assist-run" aria-keyshortcuts="i" onClick={() => onRun(false)}>
        <Sparkles size={ICON_SIZE.sm} />Get Brief
      </button>
    </HoverTooltip>
  );
  const suggestionsButton = <button type="button" className="btn btn-sm thread-assist-run" onClick={() => onRun(false)}><Sparkles size={ICON_SIZE.sm} />Get Suggestions</button>;
  // Before anything has run, only the button shows, beside the panel's other
  // AI actions; the section opens to full width once there is something to read.
  if (!failure && (missingSummary || missingSuggestions) && !busy && !generated && visibleProposals.length === 0) {
    return <section id={THREAD_ASSIST_ID} className="context-ai-launcher thread-assist" aria-label={title}>{missingSummary ? briefButton : suggestionsButton}</section>;
  }

  const scope = briefScope(detail);
  const lines = summaryText ? summaryLines(summaryText) : [];
  const scopeNote = summaryText && !stale && !readingBrief && scope.newCount < scope.coveredCount
    ? (scope.newCount === 1 ? "Focused on the newest message, with earlier ones as background." : `Focused on the ${scope.newCount} newest messages, with earlier ones as background.`)
    : null;
  const currentLines = lines.filter((line) => !EARLIER_PREFIX.test(line));
  const earlierLines = lines.filter((line) => EARLIER_PREFIX.test(line));
  const cancelRequest = <AiCancelButton owner={thread.id} command={["ai_brief_thread", "ai_analyze_thread", "ai_summarize_thread"]} label="Cancel" className="btn-link thread-assist-cancel" />;
  const headerActions = readingBrief ? <div className="thread-assist-progress">
    <span className="context-status" role="status">{summaryText ? "Updating brief…" : "Reading the conversation…"}</span>
    {cancelRequest}
  </div> : (
    <>
      {!failure && missingSummary && !busy ? briefButton : null}
      {/* Copy is revealed on hover or focus, so Refresh is the action that reads first. */}
      {summaryText ? (
        <HoverTooltip title={copied ? "Copied brief" : "Copy brief"} placement="bottom">
          <button type="button" className="btn-icon btn-icon-sm thread-assist-copy" aria-label={copied ? "Copied brief" : "Copy brief"} onClick={() => void copyBrief()}>{copied ? <Check size={ICON_SIZE.sm} /> : <Copy size={ICON_SIZE.sm} />}</button>
        </HoverTooltip>
      ) : null}
      {generated && !busy ? (
        <HoverTooltip title={`Refresh ${title.toLowerCase()}`} placement="bottom">
          <button type="button" className="btn-icon btn-icon-sm" aria-label={`Refresh ${title.toLowerCase()}`} onClick={() => onRun(true)}><RefreshCw size={ICON_SIZE.sm} /></button>
        </HoverTooltip>
      ) : null}
    </>
  );

  const retryForce = !missingSummary && !missingSuggestions && !stale;
  const failureNotice = failure ? <div className="action-analysis-error" role="alert">
    <p>{failure.summary}</p>
    {failure.retryable ? <div className="action-analysis-error-actions">
      <button type="button" className="btn btn-sm" onClick={() => onRun(retryForce)}><RotateCcw size={ICON_SIZE.sm} /> Try Again</button>
      {error && error !== failure.summary ? <details className="action-analysis-error-details"><summary>Technical details</summary><p>{error}</p></details> : null}
    </div> : null}
  </div> : null;

  const briefSection = summary.available ? <section id={THREAD_ASSIST_ID} className="context-section context-collapsible thread-assist" aria-labelledby="thread-assist-heading">
    <ContextSectionHeader title="Brief" titleId="thread-assist-heading" actions={headerActions} toggle={{ collapsed, controls: bodyId, onToggle: toggleCollapsed }} />
    <div id={bodyId} hidden={collapsed}>
      {copyFailed ? <p className="context-status" role="status">Could not copy brief</p> : null}
      {currentLines.length === 1 ? <p className="thread-assist-summary thread-assist-summary-paragraph thread-assist-summary-lead">{currentLines[0]}</p> : currentLines.length > 0 ? <ul className="thread-assist-summary" role="list">
        {currentLines.map((line, index) => {
          const toClose = TO_CLOSE_PREFIX.test(line);
          return <li key={index} className={toClose ? "thread-assist-summary-close" : index === 0 ? "thread-assist-summary-lead" : undefined}>
            <span className="context-row-glyph thread-assist-summary-marker" aria-hidden="true"><svg width={ICON_SIZE.xs} height={ICON_SIZE.xs} viewBox="0 0 12 12"><circle cx="6" cy="6" r="2" fill="currentColor" /></svg></span>
            {toClose ? <span><strong className="thread-assist-summary-label">To close:</strong> {line.replace(TO_CLOSE_PREFIX, "")}</span> : <span>{line}</span>}
          </li>;
        })}
      </ul> : null}
      {summaryText && thread.summaryEvidence?.length ? <details className="thread-assist-earlier">
        <summary>Brief sources</summary>
        {thread.summaryEvidence.map(({ claim, source }, index) => <div key={`${source.sourceMessageId}:${index}`} className="thread-assist-source">
          {repeatsBriefLine(claim, lines) ? null : <p>{claim}</p>}
          <blockquote>{source.excerpt}</blockquote>
          {onShowSource && messageSource(source.sourceMessageId) ? <button type="button" className="btn-link" onClick={() => onShowSource(thread.id, source.sourceMessageId)}>
            Show message from {messageSource(source.sourceMessageId)}
          </button> : null}
        </div>)}
      </details> : null}
      {earlierLines.length > 0 ? <details key={thread.id} className="thread-assist-earlier">
        <summary>Earlier context</summary>
        {earlierLines.map((line, index) => <p key={index}>{line.replace(EARLIER_PREFIX, "")}</p>)}
      </details> : null}
      {summaryText ? <footer className="thread-assist-meta">
        {stale && !readingBrief ? <p className="thread-assist-shared">New messages since this brief.</p> : null}
        {scopeNote ? <p className="thread-assist-shared">{scopeNote}</p> : null}
      </footer> : null}
      {failureNotice}
    </div>
  </section> : null;

  // Suggestions are their own section beside the Brief, folded on their own.
  // Asking for them sits on their heading, so nothing shows under a folded
  // Brief. Without a brief, this section is the whole assist and carries the
  // run's status, refresh, and failure.
  const suggestionsSection = summary.available && !showSuggestions ? null : <section id={summary.available ? THREAD_SUGGESTIONS_ID : THREAD_ASSIST_ID} className="context-section context-collapsible thread-assist thread-suggestions" aria-labelledby={suggestionsHeadingId}>
    <ContextSectionHeader
      title="Suggestions"
      titleId={suggestionsHeadingId}
      count={visibleProposals.length}
      actions={<>{summary.available ? null : headerActions}{lookingForSuggestions ? <div className="thread-assist-progress"><span className="context-status" role="status">Looking for suggestions…</span>{cancelRequest}</div> : null}{offerSuggestions ? suggestionsButton : null}</>}
      toggle={{ collapsed: suggestionsCollapsed, controls: suggestionsId, onToggle: toggleSuggestionsCollapsed }}
    />
    <div id={suggestionsId} className="thread-assist-suggestions-body" hidden={suggestionsCollapsed}>
      {summary.available ? null : failureNotice}
      {!busy && suggestions.requested && suggestions.proposals.length === 0 && suggestions.hiddenCount === 0 ? <p className="context-status">Nothing to schedule or follow up on.</p> : null}
      {!busy && suggestions.hiddenCount > 0 ? <HiddenSuggestionsNotice count={suggestions.hiddenCount} /> : null}
      {!busy && suggestions.extraCount ? <p className="context-status">{extraSuggestionsText(suggestions.extraCount)}</p> : null}
      {visibleProposals.length > 0 ? <div className="action-proposals">
        {visibleProposals.map((proposal) => <ProposalCard
          key={proposalKey(proposal)}
          proposal={proposal}
          index={suggestions.proposals.indexOf(proposal)}
          source={messageSource(proposal.evidence.sourceMessageId)}
          suggestions={suggestions}
          scheduling={scheduling}
          ownEmails={ownEmails}
          ownNames={ownNames}
          people={people}
          senderNames={senderNames}
          bookingUrl={proposal.type === "meeting" ? meetingBookingUrl(proposal, detail.messages.find((message) => message.id === proposal.evidence.sourceMessageId)) : null}
        />)}
      </div> : null}
    </div>
  </section>;

  return <>{briefSection}{suggestionsSection}</>;
}

