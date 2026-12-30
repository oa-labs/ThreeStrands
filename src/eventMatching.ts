// Recognizes when a suggested event is already on the user's calendar. An
// event ThreeStrands added from the same email carries that email's id and is
// recognized first; otherwise the event's own title, time, people, and place
// decide. Matching is conservative: a title and time that agree are the same
// event, and so are a time and a person from the conversation on the event,
// since an invitation is often titled differently from the email about it; a
// shared place at the same time is only a possibility; anything less stays an
// ordinary conflict.

import type { CalendarEventPreview, ScheduleEvent } from "./domain";

/** Compares provider event IDs within the same account. */
export function sameAccountEvent(left: ScheduleEvent, right: ScheduleEvent): boolean {
  return left.accountId === right.accountId && left.id === right.id;
}

/** How far apart two starts can be and still be the same event, for calendars entered by hand. */
export const SAME_EVENT_START_TOLERANCE_MINUTES = 15;
/** The share of the shorter title's words the longer one must contain. */
export const TITLE_SHORTER_COVERAGE = 0.8;
/** The share of the longer title's words the shorter one must account for. */
export const TITLE_LONGER_COVERAGE = 0.5;
// A possible invitation match has exact times and location, so its title
// can have a different qualifier. Require at least two shared title words.
const INVITATION_TITLE_SHORTER_COVERAGE = 2 / 3;
const INVITATION_TITLE_MIN_SHARED_WORDS = 2;
/** Words two locations must share. */
export const LOCATION_MIN_SHARED_WORDS = 3;
/** The share of each location's words the other must contain, so a shared city and state are not enough. */
export const LOCATION_COVERAGE = 0.6;

/**
 * What a suggestion is called, where it is, the email it was read from, the
 * conversation's other people (lowercased addresses, never the user's own),
 * and their sender display names, compared with the calendar.
 */
export type EventIdentity = {
  title: string;
  location?: string | null;
  sourceMessageId?: string | null;
  people?: readonly string[];
  /** Display names of the conversation's other senders (e.g. "North Way Christian Community"). */
  senderNames?: readonly string[];
};

export type CalendarMatch = {
  /** `same` when title, people, or tagged sender/domain + title agree; `maybe` for weaker cues. */
  kind: "same" | "maybe";
  event: ScheduleEvent;
};

/**
 * Consumer webmail domains skipped for domain-level event matching so two
 * unrelated `@gmail.com` senders never match by domain.
 */
const CONSUMER_EMAIL_DOMAINS = new Set([
  "gmail.com", "googlemail.com",
  "icloud.com", "me.com", "mac.com",
  "outlook.com", "hotmail.com", "live.com", "msn.com",
  "yahoo.com", "ymail.com", "rocketmail.com",
  "aol.com",
  "proton.me", "protonmail.com", "pm.me",
  "fastmail.com", "fastmail.fm",
  "hey.com",
  "tutanota.com", "tuta.io", "tuta.com",
  "zoho.com",
  "gmx.com", "gmx.net",
  "mail.com",
  "yandex.com",
  "comcast.net", "verizon.net", "att.net", "sbcglobal.net", "cox.net", "charter.net", "bellsouth.net", "earthlink.net",
]);

const GENERIC_DOMAIN_LABELS = new Set(["mail", "email", "info", "news", "team", "events", "admin", "office", "hello", "noreply"]);

/** Returns the lowercased domain of `email` when it is not a consumer webmail domain. */
export function nonConsumerEmailDomain(email: string | null | undefined): string | null {
  if (!email) return null;
  const normalized = email.trim().toLowerCase();
  if (!normalized || /\s/.test(normalized)) return null;
  const parts = normalized.split("@");
  if (parts.length !== 2 || !parts[0]) return null;
  const domain = parts[1];
  if (!domain || !domain.includes(".") || domain.startsWith(".") || domain.endsWith(".")) return null;
  return CONSUMER_EMAIL_DOMAINS.has(domain) ? null : domain;
}

function normalizeDomain(domain: string | null | undefined): string | null {
  if (!domain) return null;
  const normalized = domain.trim().toLowerCase();
  if (!normalized || /\s/.test(normalized) || normalized.includes("@")) return null;
  if (!normalized.includes(".") || normalized.startsWith(".") || normalized.endsWith(".")) return null;
  return CONSUMER_EMAIL_DOMAINS.has(normalized) ? null : normalized;
}

/**
 * An event added from the same email that also agrees with the suggestion on
 * its title or its time, so an email announcing two events never marks the
 * second added. A title match outranks a time match, then the closer start.
 */
function findTaggedMatch(
  identity: EventIdentity,
  events: readonly ScheduleEvent[],
  agreesOnTime: (event: ScheduleEvent) => boolean,
  distance: (event: ScheduleEvent) => number,
): CalendarMatch | null {
  const source = identity.sourceMessageId;
  if (!source) return null;
  const ranked = events
    .filter((event) => event.sourceMessageId === source)
    .map((event) => ({ event, titled: titlesMatch(identity.title, event.title) }))
    .filter(({ event, titled }) => titled || agreesOnTime(event))
    .sort((left, right) => Number(right.titled) - Number(left.titled) || distance(left.event) - distance(right.event));
  return ranked[0] ? { kind: "same", event: ranked[0].event } : null;
}

// Words invitations and calendars wrap around an event's name.
const TITLE_NOISE = new Set([
  "a", "an", "and", "at", "for", "in", "of", "on", "the", "to", "with",
  "you", "you're", "youre", "your", "re", "fw", "fwd", "invitation", "invited", "invite", "updated", "reminder", "rsvp", "join", "us",
]);

// Generic street, room, country, and virtual-meeting words that shouldn't link unrelated venues.
// Intentionally excludes "way" because multi-word names like "North Way" require >= 2 shared words.
const LOCATION_NOISE = new Set([
  ...TITLE_NOISE,
  "st", "street", "ave", "avenue", "rd", "road", "blvd", "boulevard", "dr", "drive",
  "ln", "lane", "ct", "court", "pl", "place", "ste", "suite", "rm", "room", "fl", "floor",
  "bldg", "building", "usa", "us", "online", "virtual", "zoom", "teams", "meet", "webex",
  "google", "microsoft", "call", "video", "meeting",
]);

function orderedWords(text: string, noise: ReadonlySet<string> = new Set()): string[] {
  return text.normalize("NFKD").replace(/[̀-ͯ]/g, "").toLowerCase()
    .replace(/['’]/g, "")
    .split(/[^\p{L}\p{N}]+/u)
    .filter((word) => word && !noise.has(word));
}

function words(text: string, noise: ReadonlySet<string> = new Set()): Set<string> {
  return new Set(orderedWords(text, noise));
}

function shared(left: ReadonlySet<string>, right: ReadonlySet<string>): number {
  let count = 0;
  for (const word of left) if (right.has(word)) count += 1;
  return count;
}

/** Whether two titles name the same event, allowing wrapper words and an added year or qualifier. */
export function titlesMatch(left: string, right: string): boolean {
  return hasTitleOverlap(left, right, TITLE_SHORTER_COVERAGE, 1);
}

function hasTitleOverlap(left: string, right: string, shorterCoverage: number, minShared: number): boolean {
  const a = words(left, TITLE_NOISE);
  const b = words(right, TITLE_NOISE);
  const [shorter, longer] = a.size <= b.size ? [a, b] : [b, a];
  if (shorter.size === 0) return false;
  const overlap = shared(shorter, longer);
  if (overlap < minShared) return false;
  // One word ("Meeting", "Lunch") is too generic to match on anything less than the whole title.
  if (shorter.size === 1) return longer.size === 1 && overlap === 1;
  return overlap / shorter.size >= shorterCoverage && overlap / longer.size >= TITLE_LONGER_COVERAGE;
}

/** A possible match for a timed invitation with explicit bounds. */
export function matchesInvitationDetails(invitation: CalendarEventPreview, event: ScheduleEvent): boolean {
  if (invitation.allDay || event.allDay || invitation.timeZone || !invitation.start || !invitation.end) return false;
  const start = Date.parse(invitation.start);
  const end = Date.parse(invitation.end);
  const location = invitation.location?.trim();
  return end > start && Date.parse(event.start) === start && Date.parse(event.end) === end
    && Boolean(location) && location === event.location?.trim()
    && hasTitleOverlap(invitation.title, event.title, INVITATION_TITLE_SHORTER_COVERAGE, INVITATION_TITLE_MIN_SHARED_WORDS);
}

/**
 * Whether two locations name the same place: mostly the same words, including
 * a street or room number, so neighbors on one street or in one city differ.
 */
export function locationsMatch(left: string | null | undefined, right: string | null | undefined): boolean {
  if (!left?.trim() || !right?.trim()) return false;
  const a = words(left);
  const b = words(right);
  const overlap = shared(a, b);
  const sharesNumber = [...a].some((word) => /\d/.test(word) && b.has(word));
  return sharesNumber && overlap >= LOCATION_MIN_SHARED_WORDS
    && overlap / a.size >= LOCATION_COVERAGE && overlap / b.size >= LOCATION_COVERAGE;
}

/** Whether someone on a calendar event is one of the conversation's people. */
function sharesPerson(identity: EventIdentity, event: ScheduleEvent): boolean {
  if (!identity.people?.length || !event.attendees?.length) return false;
  const people = new Set(identity.people.map((address) => address.trim().toLowerCase()));
  return event.attendees.some((address) => people.has(address.trim().toLowerCase()));
}

/** Whether an event tagged by ThreeStrands came from one of the conversation's people. */
function sharesSourceSender(identity: EventIdentity, event: ScheduleEvent): boolean {
  const sender = event.sourceSender?.trim().toLowerCase();
  if (!sender || !identity.people?.length) return false;
  return identity.people.some((address) => address.trim().toLowerCase() === sender);
}

/** Whether an event tagged by ThreeStrands shares a non-consumer sender domain with the conversation. */
function sharesSourceDomain(identity: EventIdentity, event: ScheduleEvent): boolean {
  if (!identity.people?.length) return false;
  const eventDomain = normalizeDomain(event.sourceDomain) ?? nonConsumerEmailDomain(event.sourceSender);
  if (!eventDomain) return false;
  return identity.people.some((address) => nonConsumerEmailDomain(address) === eventDomain);
}

/**
 * Weaker title similarity paired with sender/domain tags or venue/org cues:
 * e.g. "All Elders and Wives Gathering" vs "All Elders and Wives Breakfast & Prayer".
 */
function hasPartialTitleOverlap(left: string, right: string): boolean {
  const a = words(left, TITLE_NOISE);
  const b = words(right, TITLE_NOISE);
  const [shorter, longer] = a.size <= b.size ? [a, b] : [b, a];
  if (shorter.size === 0) return false;
  const overlap = shared(shorter, longer);
  return overlap >= 2 && overlap / shorter.size >= 0.5 && overlap / longer.size >= 0.35;
}

/** Whether two venue descriptions share at least two meaningful non-generic words. */
function hasLocationWordOverlap(left: string | null | undefined, right: string | null | undefined): boolean {
  if (!left?.trim() || !right?.trim()) return false;
  return shared(words(left, LOCATION_NOISE), words(right, LOCATION_NOISE)) >= 2;
}

function primaryDomainLabel(domain: string): string | null {
  const label = domain.split(".")[0];
  if (!label || label.length < 4 || GENERIC_DOMAIN_LABELS.has(label)) return null;
  return label;
}

function textMatchesDomainLabel(text: string | null | undefined, label: string): boolean {
  if (!text?.trim()) return false;
  const tokens = orderedWords(text);
  for (let i = 0; i < tokens.length; i += 1) {
    if (tokens[i] === label) return true;
    if (i + 1 < tokens.length && `${tokens[i]}${tokens[i + 1]}` === label) return true;
  }
  return false;
}

/** Whether the event's location or title reflects the sender's display name or org domain. */
function matchesSenderOrgInEvent(identity: EventIdentity, event: ScheduleEvent): boolean {
  const eventTexts = [event.location, event.title].filter((value): value is string => Boolean(value?.trim()));
  if (eventTexts.length === 0) return false;

  if (identity.senderNames?.length) {
    const eventWordSets = eventTexts.map((text) => words(text, LOCATION_NOISE));
    for (const name of identity.senderNames) {
      const nameWords = words(name, LOCATION_NOISE);
      if (nameWords.size === 0) continue;
      if (nameWords.size === 1) {
        const [only] = nameWords;
        if (only !== undefined && only.length >= 5 && eventWordSets.some((set) => set.has(only))) return true;
      } else if (eventWordSets.some((set) => shared(nameWords, set) >= 2)) {
        return true;
      }
    }
  }

  if (identity.people?.length) {
    for (const address of identity.people) {
      const domain = nonConsumerEmailDomain(address);
      const label = domain ? primaryDomainLabel(domain) : null;
      if (label && eventTexts.some((text) => textMatchesDomainLabel(text, label))) return true;
    }
  }

  return false;
}

function hasWeakContextOverlap(identity: EventIdentity, event: ScheduleEvent): boolean {
  return hasLocationWordOverlap(identity.location, event.location) || matchesSenderOrgInEvent(identity, event);
}

/**
 * The calendar event a timed suggestion already appears as, if any. An event
 * added from the same email counts at any time the events include; otherwise
 * only timed events starting within the tolerance are considered.
 *
 * Ranks (3–5 are `same`, 1–2 are `maybe`):
 * 5: title match
 * 4: attendee from the conversation
 * 3: tagged sourceSender/sourceDomain + partial title overlap
 * 2: tagged sourceSender, or tagged sourceDomain + venue/org overlap
 * 1: full location match, or partial title overlap + venue/org overlap
 */
export function findCalendarMatch(
  identity: EventIdentity,
  slot: { start: string; end: string },
  events: readonly ScheduleEvent[],
): CalendarMatch | null {
  const start = Date.parse(slot.start);
  const tolerance = SAME_EVENT_START_TOLERANCE_MINUTES * 60_000;
  const distance = (event: ScheduleEvent) => event.allDay ? Infinity : Math.abs(Date.parse(event.start) - start);
  const tagged = findTaggedMatch(identity, events, (event) => distance(event) <= tolerance, distance);
  if (tagged) return tagged;
  let best: (CalendarMatch & { rank: number; distance: number }) | null = null;
  for (const event of events) {
    const gap = distance(event);
    if (!(gap <= tolerance)) continue;
    const partialTitle = hasPartialTitleOverlap(identity.title, event.title);
    const sameSender = sharesSourceSender(identity, event);
    const sameDomain = sharesSourceDomain(identity, event);
    const weakContext = hasWeakContextOverlap(identity, event);
    const rank = titlesMatch(identity.title, event.title) ? 5
      : sharesPerson(identity, event) ? 4
        : (sameSender || sameDomain) && partialTitle ? 3
          : sameSender || (sameDomain && weakContext) ? 2
            : locationsMatch(identity.location, event.location) || (partialTitle && weakContext) ? 1 : 0;
    if (!rank) continue;
    const better = !best || rank > best.rank || (rank === best.rank && gap < best.distance);
    if (better) best = { kind: rank >= 3 ? "same" : "maybe", event, rank, distance: gap };
  }
  return best ? { kind: best.kind, event: best.event } : null;
}

/** An event on a `YYYY-MM-DD` day with the suggestion's title, all-day or timed. */
export function findDayMatch(identity: EventIdentity, day: string, events: readonly ScheduleEvent[]): CalendarMatch | null {
  const [year = 0, month = 1, date = 1] = day.split("-").map(Number);
  const dayStart = new Date(year, month - 1, date).getTime();
  const dayEnd = new Date(year, month - 1, date + 1).getTime();
  const onDay = (event: ScheduleEvent) => event.allDay
    // All-day events carry inclusive-start, exclusive-end `YYYY-MM-DD` days.
    ? event.start.slice(0, 10) <= day && day < event.end.slice(0, 10)
    : Date.parse(event.start) < dayEnd && Date.parse(event.end) > dayStart;
  const tagged = findTaggedMatch(identity, events.filter(onDay), () => true, () => 0);
  if (tagged) return tagged;
  const event = events.find((candidate) => onDay(candidate) && titlesMatch(identity.title, candidate.title));
  return event ? { kind: "same", event } : null;
}
