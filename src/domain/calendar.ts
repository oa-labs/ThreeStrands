export type CalendarEventPreview = {
  uid: string | null;
  title: string;
  start: string | null;
  end: string | null;
  allDay: boolean;
  /**
   * A time zone the native parser could not resolve. `start` and `end` are
   * then wall-clock times in it rather than exact moments. Null when the
   * times carry a UTC offset (or are floating or all-day).
   */
  timeZone: string | null;
  location: string | null;
  description: string | null;
  organizer: string | null;
  attendeeCount: number;
  recurring: boolean;
  status: string | null;
};

export type CalendarPreview = {
  events: CalendarEventPreview[];
  truncated: boolean;
};

/** A `.ics` file macOS opened with ThreeStrands, parsed natively. */
export type OpenedCalendarFile = {
  name: string;
  preview: CalendarPreview | null;
  /** Why the file could not be shown, when `preview` is null. */
  error: string | null;
};

export type CalendarProvider = "google" | "microsoft";

export type CalendarAccount = {
  email: string;
  connectedAt: string;
  status: "connected" | "needs_reauth";
  provider?: CalendarProvider;
  oauthClientId?: string | null;
  oauthClientName?: string | null;
  oauthClientMissing?: boolean;
};

export type CalendarOption = {
  id: string;
  accountId: string;
  name: string;
  primary: boolean;
  selected: boolean;
  /** Defaults to primary for older calendar lists. Independent of visibility. */
  availabilitySelected?: boolean;
  writable: boolean;
};

/** One calendar account whose calendars could not be listed, when the other accounts loaded fine. */
export type CalendarListFailure = {
  accountId: string;
  message: string;
  needsReconnect: boolean;
};

/** Calendars from every account that loaded, plus one failure per account that did not. */
export type CalendarOptionsListing = {
  calendars: CalendarOption[];
  failures: CalendarListFailure[];
};

/** All-day events carry `YYYY-MM-DD` dates with an exclusive end; timed events carry ISO times. */
export type CreateCalendarEventRequest = {
  accountId: string;
  calendarId: string;
  title: string;
  start: string;
  end: string;
  /** Absent for a timed event. */
  allDay?: boolean;
  location?: string;
  description: string;
  attendees: string[];
  /** The email the event is added from, kept privately on the event to recognize it later. */
  sourceMessageId?: string;
  /** The task the event books time for, kept privately on the event the same way. */
  sourceTaskId?: string;
  /** Stable plan source identity, including contacts without a task. Kept privately on the event. */
  sourcePlanKey?: string;
  /** The sender email of the message the event is added from, kept privately to match future emails from the same sender or organization. */
  sourceSender?: string;
};

/** Whether an edit applies to one occurrence or the whole series. */
export type EventChangeScope = "instance" | "series";

/** Whether a delete applies to one occurrence, this and following occurrences, or the whole series. */
export type EventDeleteScope = "instance" | "following" | "series";

/** All-day events carry `YYYY-MM-DD` dates with an exclusive end; timed events carry ISO times. */
export type UpdateCalendarEventRequest = {
  accountId: string;
  calendarId: string;
  eventId: string;
  title: string;
  start: string;
  end: string;
  allDay: boolean;
  location: string;
  description: string;
  attendees: string[];
  /** Omitted means a single occurrence, for callers that predate series edits. */
  scope?: EventChangeScope;
};

export type AttendeeResponseStatus = "accepted" | "declined" | "tentative" | "needsAction";

export type ScheduleEvent = {
  seriesId?: string | null;
  id: string;
  /** iCalendar identity shared by calendar copies and recurring instances. */
  uid?: string | null;
  accountId: string;
  calendarId?: string;
  responseStatus?: AttendeeResponseStatus | null;
  canRespond?: boolean;
  /** The user organizes this event on a calendar they can write to. */
  canEdit?: boolean;
  title: string;
  start: string;
  end: string;
  allDay: boolean;
  location?: string | null;
  description?: string | null;
  conferenceUrl?: string | null;
  /** Lowercased addresses of the other people on the event, when known. */
  attendees?: string[];
  /** Each attendee's RSVP keyed by address, when their calendar reports one. */
  attendeeResponses?: Record<string, AttendeeResponseStatus>;
  /** Display names for attendees, keyed by lowercased address, when their calendar reports them. */
  attendeeNames?: Record<string, string>;
  /** Lowercased organizer address, set even when the user organizes the event. */
  organizer?: string | null;
  /** The email ThreeStrands added this event from, when it did. */
  sourceMessageId?: string | null;
  /** The task ThreeStrands booked this event for, when it did. */
  sourceTaskId?: string | null;
  /** The planning item this block schedules, when created from Today. */
  sourcePlanKey?: string | null;
  /** Sender address of the email ThreeStrands added this event from, when known. */
  sourceSender?: string | null;
  /** Non-consumer sender domain of that email (e.g. `northway.org`), when known. */
  sourceDomain?: string | null;
  /**
   * The provider's kind of entry when it is not an ordinary event, such as
   * Google's `workingLocation`, `outOfOffice`, or `focusTime`.
   */
  eventType?: string | null;
  /** For a working location, the kind of place, when the provider says. */
  workingLocationType?: "home" | "office" | "custom" | null;
};

/** A meeting the user set up, with when they created it (ISO). */
export type CreatedScheduleEvent = ScheduleEvent & {
  created: string;
  /** Names for guests, by lowercased address; only guests with a known name appear. */
  attendeeNames?: Record<string, string>;
};

export type CreatedEventsResult = {
  events: CreatedScheduleEvent[];
  errors: string[];
};

export type ScheduleResult = {
  events: ScheduleEvent[];
  errors: string[];
};

export type AvailabilityWindow = {
  weekday: number;
  start: string;
  end: string;
};

export type AvailabilityPreferences = {
  timeZone: string;
  workingWindows: AvailabilityWindow[];
  defaultDurationMinutes: number;
  slotIncrementMinutes: number;
  driveTimeBufferMinutes: number;
  minimumNoticeMinutes: number;
  meetingBreakMinutes: number;
  maxMeetingsPerDay: number;
};

/** Meeting purposes that can select explicitly configured hours. */
export const MEETING_TYPES = ["breakfast", "lunch", "dinner", "coffee"] as const;

export type MeetingType = typeof MEETING_TYPES[number];

/**
 * Whether each meeting type means meeting somewhere in person, so a time for it
 * keeps the shared drive time buffer free on both sides. Every type states it,
 * so a new, possibly virtual type is never padded for travel by default.
 */
export const IN_PERSON_MEETING_TYPES: Readonly<Record<MeetingType, boolean>> = { breakfast: true, lunch: true, dinner: true, coffee: true };

/** A named set of hours, such as Work or Church, that shares the timezone and slot increment. */
export type AvailabilityProfile = {
  id: string;
  name: string;
  workingWindows: AvailabilityWindow[];
  defaultDurationMinutes: number;
};

/**
 * Profiles beyond the default one. The default profile's hours, length, and
 * buffer are `AvailabilityPreferences` itself, so devices and exports that
 * predate profiles keep reading and writing the user's default hours.
 */
export type AvailabilityProfiles = {
  defaultProfile: { id: string; name: string };
  otherProfiles: AvailabilityProfile[];
  /** Profile id by lowercased mail account email; absent means the default profile. */
  accountDefaults: Record<string, string>;
  /** Profile used for each recognized meeting type; omitted by older exports. */
  meetingTypeProfiles?: Partial<Record<MeetingType, string>>;
};

export type MeetingAvailabilityRequest = {
  eventId: string;
  accountId: string;
  calendarId: string;
  attendees: string[];
  rangeStart: string;
  rangeEnd: string;
  preferences: AvailabilityPreferences;
};

export type BusyInterval = { start: string; end: string };

export type AttendeeAvailability = {
  email: string;
  busy: BusyInterval[];
  checked: boolean;
};

export type MeetingAvailabilityResult = {
  own: AttendeeAvailability;
  guests: AttendeeAvailability[];
  candidates: AvailabilityCandidate[];
};

export type AvailabilityCandidate = {
  start: string;
  end: string;
  status: "verified" | "partiallyChecked" | "unverified";
  /** Flexible offer wording, assigned when the user selects windows to share. */
  window?: "local" | "zoned";
  /** The meeting's length, so a window no longer than it reads as a plain time range. */
  meetingMinutes?: number;
  /** Other conversations this time was already offered in, while the offer is held. */
  heldBy?: HeldBy[];
  /**
   * Display metadata for one opening of a sender-offered day: wording only,
   * never sent to the backend or held. `whole` when the day's openings cover
   * all of its hours, so the reply can name the date alone.
   */
  day?: { date: string; whole: boolean; meetingType: MeetingType | null };
};

/** A time a draft offers; held once the message is sent. */
export type OfferedSlot = { start: string; end: string };

/** Someone a held time went to. */
export type HoldRecipient = { email: string; name?: string | null };

/** The conversation a held time was offered in, and to whom. */
export type HeldBy = {
  /** The local conversation, when it is known on this device. */
  threadId?: string | null;
  recipients: HoldRecipient[];
};

/**
 * A time a sent reply offered, held in ThreeStrands only (never on a
 * calendar) until it is booked, released, or lapses after seven days.
 */
export type OfferedTimeHold = {
  id: string;
  accountId: string;
  threadId?: string | null;
  sentMessageId?: string | null;
  recipients: HoldRecipient[];
  start: string;
  end: string;
  offeredAt: string;
  expiresAt: string;
  releasedAt?: string | null;
  releaseReason?: "booked" | "manual" | null;
  /** An event booked in another conversation over this time. */
  conflict?: { title: string; start: string; end: string } | null;
};

export type ReleaseOfferedHoldsRequest = {
  /** The local conversation whose holds to release. */
  threadId: string;
  /** Only these; all of the conversation's when absent. */
  holdIds?: string[] | null;
  reason: "booked" | "manual";
  /** For a booking, the event now on the calendar. */
  event?: { title: string; start: string; end: string } | null;
};

/** Explicitly selected recipients, checked using the sending account's calendar connection. */
export type CoworkerCalendars = { accountId: string; emails: string[] };

export type FindAvailabilityRequest = {
  rangeStart: string;
  rangeEnd: string;
  preferences: AvailabilityPreferences;
  maxPerDay?: number;
  flexibleWindows?: boolean;
  /** The end of the range shown, when `rangeEnd` runs past it for Show More: the result cap keeps times before it first. */
  shownRangeEnd?: string;
  coworkers?: CoworkerCalendars;
  /** An in-person meeting, whose time needs the drive time buffer free beside every other event. */
  inPerson?: boolean;
  /** The conversation the search is for; its own held times are not marked. */
  threadId?: string;
  /** Local `YYYY-MM-DD` days to search; absent allows every day. */
  dates?: string[];
  /** Times that do not work, avoided without padding. */
  excludedTimes?: BusyInterval[];
};

export type AvailabilityResult = {
  candidates: AvailabilityCandidate[];
  checkedCalendarCount: number;
  totalCalendarCount: number;
  /** Names of the selected calendars, or whole accounts, that could not be checked. */
  uncheckedCalendars: string[];
  errors: string[];
};

export type ProposedTimeCheck = {
  status: "free" | "conflicting" | "partiallyChecked" | "unverified";
  conflicts: { start: string; end: string }[];
  checkedCalendarCount: number;
  totalCalendarCount: number;
  /** Names of the selected calendars, or whole accounts, that could not be checked. */
  uncheckedCalendars: string[];
  errors: string[];
};

/**
 * The days and hours Find Times searches, read from a conversation by AI.
 * The times themselves always come from the user's calendar.
 */
export type ProposedTime = {
  sourceText: string;
  /** Local wall clock; null when the email needs clarification. */
  localStart: string | null;
  /** Local `YYYY-MM-DD` day when the email offers a date with no time. */
  localDate?: string | null;
  /** Why neither could be read: the day itself, or only part of the day. */
  unclear?: "date" | "time" | null;
  durationMinutes: number | null;
  /** Explicit sender timezone; null means use the visibly assumed timezone. */
  timeZone: string | null;
};

export type OfferedTimes = {
  sourceMessageId: string;
  /** The meal or coffee the offered times are for, when the email states it as the purpose. */
  meetingType?: MeetingType | null;
  times: ProposedTime[];
};

export type CheckProposedTimesRequest = {
  times: ProposedTime[];
  assumedTimeZone: string;
  preferences: AvailabilityPreferences;
  /** Keeps the drive time buffer free beside busy time in a day's openings. */
  inPerson?: boolean;
};

/** One offered day checked against the profile's hours in its own zone. */
export type ProposedDay = {
  date: string;
  hoursStart: string;
  hoursEnd: string;
  openings: { start: string; end: string }[];
};

export type CheckedProposedTime = {
  start: string | null;
  end: string | null;
  issue: string | null;
  outsideWorkingHours: boolean;
  check: ProposedTimeCheck | null;
  /** Set instead of start/end for a date offered with no time. */
  day?: ProposedDay | null;
};

export type TimeSearch = {
  meetingType?: MeetingType | null;
  proposedTimes?: ProposedTime[];
  rangeStart: string;
  rangeEnd: string;
  durationMinutes: number | null;
  /** Allowed weekdays, 0 for Sunday; empty allows every day. */
  weekdays: number[];
  /** Earliest local start, `HH:MM`. */
  dayStart: string | null;
  /** Latest local end, `HH:MM`. */
  dayEnd: string | null;
  /** One line telling the user what the search is based on. */
  reason: string;
  /** Local `YYYY-MM-DD` days to search; absent allows every day. */
  dates?: string[];
  /** Times a participant said do not work. */
  excludedTimes?: BusyInterval[];
};

export type FindTimesRequest = {
  /** The message the draft replies to or forwards, whose conversation is read. */
  sourceMessageId: string | null;
  draftSubject: string;
  draftText: string;
  /** The user's change to `current`; both are set or neither. */
  instruction: string | null;
  current: TimeSearch | null;
  userTimeZone: string;
};
