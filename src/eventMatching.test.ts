import { describe, expect, it } from "vitest";
import type { CalendarEventPreview, ScheduleEvent } from "./domain";
import { findCalendarMatch, findDayMatch, locationsMatch, matchesInvitationDetails, nonConsumerEmailDomain, SAME_EVENT_START_TOLERANCE_MINUTES, titlesMatch } from "./eventMatching";

const START = "2026-11-17T21:00:00.000Z";
const minutes = (iso: string, count: number) => new Date(Date.parse(iso) + count * 60_000).toISOString();
const slot = { start: START, end: minutes(START, 120) };
const event = (overrides: Partial<ScheduleEvent>): ScheduleEvent => ({
  id: "event", accountId: "you@example.com", title: "Untitled", start: START, end: minutes(START, 120), allDay: false, ...overrides,
});

describe("titlesMatch", () => {
  it.each([
    ["Entrepreneur Day 2026", "Entrepreneur Day 2026"],
    ["You're invited to Entrepreneur Day 2026", "Entrepreneur Day 2026"],
    ["Entrepreneur Day", "Entrepreneur Day 2026"],
    ["Invitation: Quarterly Board Review", "quarterly board review"],
    ["Café Night — Fall Edition", "Cafe Night: Fall Edition"],
  ])("treats %j and %j as the same event", (left, right) => {
    expect(titlesMatch(left, right)).toBe(true);
    expect(titlesMatch(right, left)).toBe(true);
  });

  it.each([
    ["Meeting", "Team Meeting"],
    ["Lunch", "Lunch with Sam"],
    ["Entrepreneur Day 2026", "Premier Labs Bi-Weekly Member Meeting"],
    ["Design Review", "Design Systems Office Hours Review Session"],
    ["You're invited", "Invitation"],
  ])("keeps %j and %j apart", (left, right) => {
    expect(titlesMatch(left, right)).toBe(false);
  });
});

describe("locationsMatch", () => {
  it("matches the same address written differently", () => {
    expect(locationsMatch("Energy Innovation Center - 1435 Bedford Ave, Pittsburgh, PA 15219, USA", "1435 Bedford Ave, Pittsburgh, PA 15219")).toBe(true);
    expect(locationsMatch("Room 4B, 200 Main Street", "200 Main Street, Room 4B")).toBe(true);
  });

  it("never matches on a city, street, or postal code alone, or on a missing place", () => {
    expect(locationsMatch("Pittsburgh, PA, USA", "Carnegie Library, Pittsburgh, PA, USA 15213 Forbes")).toBe(false);
    expect(locationsMatch("100 Liberty Ave, Pittsburgh, PA", "1435 Liberty Ave, Pittsburgh, PA")).toBe(false);
    expect(locationsMatch("100 Liberty Ave, Pittsburgh, PA 15222", "200 Smithfield St, Pittsburgh, PA 15222")).toBe(false);
    // Without a number to agree on, a venue name alone stays uncertain.
    expect(locationsMatch("Carnegie Music Hall", "Carnegie Music Hall Oakland")).toBe(false);
    expect(locationsMatch(null, "1435 Bedford Ave")).toBe(false);
    expect(locationsMatch("  ", "1435 Bedford Ave")).toBe(false);
  });
});

describe("matchesInvitationDetails", () => {
  const location = "https://meet.example.com/rooms/quartz";
  const invitation: CalendarEventPreview = {
    ...slot, uid: "training@example.com", title: "Coastal Mapping with Avery Kim", allDay: false,
    timeZone: null, location, description: null, organizer: null, attendeeCount: 0, recurring: false, status: null,
  };
  const candidate = event({
    title: "Coastal Mapping Workshop", location: ` ${location} `,
    start: "2026-11-17T16:00:00-05:00", end: "2026-11-17T18:00:00-05:00",
  });

  it("matches title variants with the same full location and exact instants", () => {
    expect(matchesInvitationDetails(invitation, candidate)).toBe(true);
  });

  it.each([
    { title: "Coastal Cleanup Orientation" },
    { start: minutes(START, 1) },
    { end: minutes(slot.end, 1) },
    { allDay: true },
    { location: null },
    { location: "https://meet.example.com/rooms/Quartz" },
  ])("keeps a candidate with %j separate", (overrides) => {
    expect(matchesInvitationDetails(invitation, { ...candidate, ...overrides })).toBe(false);
  });

  it("requires an explicit end and a resolved time zone", () => {
    expect(matchesInvitationDetails({ ...invitation, end: null }, candidate)).toBe(false);
    expect(matchesInvitationDetails({ ...invitation, timeZone: "Unknown Time" }, candidate)).toBe(false);
  });
});

describe("findCalendarMatch", () => {
  const identity = { title: "Entrepreneur Day 2026", location: "Energy Innovation Center - 1435 Bedford Ave, Pittsburgh, PA 15219, USA" };

  it("finds the same event among other overlapping ones", () => {
    const standing = event({ id: "standing", title: "Premier Labs Bi-Weekly Member Meeting", start: minutes(START, -30), end: minutes(START, 30) });
    const same = event({ id: "same", title: "Entrepreneur Day 2026", end: minutes(START, 90) });
    expect(findCalendarMatch(identity, slot, [standing, same])).toEqual({ kind: "same", event: same });
  });

  it("allows a start entered a little differently, up to the tolerance", () => {
    const at = (offset: number) => event({ start: minutes(START, offset), title: "Entrepreneur Day" });
    expect(findCalendarMatch(identity, slot, [at(SAME_EVENT_START_TOLERANCE_MINUTES - 1)])?.kind).toBe("same");
    expect(findCalendarMatch(identity, slot, [at(SAME_EVENT_START_TOLERANCE_MINUTES)])?.kind).toBe("same");
    expect(findCalendarMatch(identity, slot, [at(-SAME_EVENT_START_TOLERANCE_MINUTES)])?.kind).toBe("same");
    expect(findCalendarMatch(identity, slot, [at(SAME_EVENT_START_TOLERANCE_MINUTES + 1)])).toBeNull();
  });

  it("calls a shared place at the same time a possibility, not the same event", () => {
    const venue = event({ title: "Pitch Practice", location: "1435 Bedford Ave, Pittsburgh, PA 15219" });
    expect(findCalendarMatch(identity, slot, [venue])).toEqual({ kind: "maybe", event: venue });
    expect(findCalendarMatch({ title: identity.title }, slot, [venue])).toBeNull();
  });

  it("prefers a title match over a place match, then the closer start", () => {
    const venue = event({ id: "venue", title: "Pitch Practice", location: identity.location });
    const later = event({ id: "later", title: "Entrepreneur Day", start: minutes(START, 10) });
    const exact = event({ id: "exact", title: "Entrepreneur Day 2026" });
    expect(findCalendarMatch(identity, slot, [venue, later, exact])?.event.id).toBe("exact");
    expect(findCalendarMatch(identity, slot, [venue, later])?.event.id).toBe("later");
  });

  it("ignores all-day events and unrelated meetings at the same time", () => {
    const allDay = event({ title: "Entrepreneur Day 2026", allDay: true, start: "2026-11-17", end: "2026-11-18" });
    const other = event({ title: "Weekly sync", location: "Zoom" });
    expect(findCalendarMatch(identity, slot, [allDay, other])).toBeNull();
  });
});

describe("events with people from the conversation", () => {
  it("recognizes an invitation titled differently from the email when someone on it wrote or received the email", () => {
    // A reminder email names the call one way; the organizer's invitation names it another.
    const reminder = { title: "Central Region Chairs call", people: ["chair@example.org", "robert@example.org"] };
    const invitation = event({ id: "invite", title: "FY2026/2027 US Central Accelerator Call", attendees: ["robert@example.org", "organizer@example.org"] });
    expect(findCalendarMatch(reminder, slot, [invitation])).toEqual({ kind: "same", event: invitation });

    // A one-to-one lunch arranged by reply, with an address cased differently on the calendar.
    const lunch = { title: "Lunch to talk about the grant", location: "Café Luna", people: ["dana@example.com"] };
    const booked = event({ id: "booked", title: "Dana / Jody", location: "Downtown", attendees: ["Dana@Example.com"], start: minutes(START, 10), end: minutes(START, 70) });
    expect(findCalendarMatch(lunch, slot, [booked])).toEqual({ kind: "same", event: booked });
  });

  it("needs the time to agree, and never matches an all-day event or one without the conversation's people", () => {
    const identity = { title: "Chairs call", people: ["robert@example.org"] };
    const at = (offset: number) => event({ title: "Accelerator Call", attendees: ["robert@example.org"], start: minutes(START, offset), end: minutes(START, offset + 60) });
    expect(findCalendarMatch(identity, slot, [at(SAME_EVENT_START_TOLERANCE_MINUTES)])?.kind).toBe("same");
    expect(findCalendarMatch(identity, slot, [at(SAME_EVENT_START_TOLERANCE_MINUTES + 1)])).toBeNull();
    const allDay = event({ title: "Offsite", allDay: true, start: "2026-11-17", end: "2026-11-18", attendees: ["robert@example.org"] });
    const strangers = event({ title: "Budget review", attendees: ["someone@example.net"] });
    const unknown = event({ title: "Budget review" });
    expect(findCalendarMatch(identity, slot, [allDay, strangers, unknown])).toBeNull();
    expect(findCalendarMatch({ title: identity.title }, slot, [at(0)])).toBeNull();
  });

  it("prefers a title match over a shared person, and a shared person over a shared place", () => {
    const identity = { title: "Entrepreneur Day 2026", location: "1435 Bedford Ave, Pittsburgh, PA 15219", people: ["host@example.org"] };
    const titled = event({ id: "titled", title: "Entrepreneur Day 2026", start: minutes(START, 10) });
    const withHost = event({ id: "with-host", title: "Prep call", attendees: ["host@example.org"] });
    const venue = event({ id: "venue", title: "Open house", location: "1435 Bedford Ave, Pittsburgh, PA 15219" });
    expect(findCalendarMatch(identity, slot, [venue, withHost, titled])?.event.id).toBe("titled");
    expect(findCalendarMatch(identity, slot, [venue, withHost])).toEqual({ kind: "same", event: withHost });
  });

  it("does not use people to match a bare day", () => {
    const allDay = event({ title: "Offsite", allDay: true, start: "2026-11-17", end: "2026-11-18", attendees: ["robert@example.org"] });
    expect(findDayMatch({ title: "Chairs call", people: ["robert@example.org"] }, "2026-11-17", [allDay])).toBeNull();
  });
});

describe("events added from the same email", () => {
  const identity = { title: "Entrepreneur Day 2026", sourceMessageId: "message-1" };
  const tagged = (overrides: Partial<ScheduleEvent>) => event({ sourceMessageId: "message-1", ...overrides });

  it("recognizes the event after its time or its title was changed when adding it", () => {
    const moved = tagged({ id: "moved", title: "Entrepreneur Day", start: minutes(START, 60), end: minutes(START, 180) });
    expect(findCalendarMatch(identity, slot, [moved])).toEqual({ kind: "same", event: moved });
    const renamed = tagged({ id: "renamed", title: "EIC open house" });
    expect(findCalendarMatch(identity, slot, [renamed])).toEqual({ kind: "same", event: renamed });
  });

  it("does not mark a second event from the same email added when only the first was", () => {
    const workshop = tagged({ title: "Founder workshop", start: minutes(START, -240), end: minutes(START, -120) });
    expect(findCalendarMatch(identity, slot, [workshop])).toBeNull();
  });

  it("prefers the tagged event over a look-alike, and ignores events added from other emails", () => {
    const lookAlike = event({ id: "look-alike", title: "Entrepreneur Day 2026" });
    const renamed = tagged({ id: "renamed", title: "EIC open house" });
    expect(findCalendarMatch(identity, slot, [lookAlike, renamed])?.event.id).toBe("renamed");
    const otherEmail = event({ id: "other", title: "EIC open house", sourceMessageId: "message-2" });
    expect(findCalendarMatch(identity, slot, [otherEmail])).toBeNull();
    expect(findCalendarMatch({ title: identity.title }, slot, [renamed])).toBeNull();
  });

  it("finds a tagged event on a date-only suggestion's day under any title", () => {
    const allDay = tagged({ title: "EIC", allDay: true, start: "2026-11-17", end: "2026-11-18" });
    expect(findDayMatch(identity, "2026-11-17", [allDay])).toEqual({ kind: "same", event: allDay });
    expect(findDayMatch(identity, "2026-11-18", [allDay])).toBeNull();
  });
});

describe("findDayMatch", () => {
  const identity = { title: "Pittsburgh Marathon" };

  it("finds an all-day or timed event with the title on that day", () => {
    const allDay = event({ title: "Pittsburgh Marathon 2026", allDay: true, start: "2026-11-07", end: "2026-11-08" });
    expect(findDayMatch(identity, "2026-11-07", [allDay])).toEqual({ kind: "same", event: allDay });
    // Tests run in America/New_York; 11:00Z is the morning of Nov 7 there.
    const timed = event({ title: "Pittsburgh Marathon", start: "2026-11-07T11:00:00.000Z", end: "2026-11-07T17:00:00.000Z" });
    expect(findDayMatch(identity, "2026-11-07", [timed])).toEqual({ kind: "same", event: timed });
  });

  it("does not match a different day or a different title", () => {
    const nextDay = event({ title: "Pittsburgh Marathon", allDay: true, start: "2026-11-08", end: "2026-11-09" });
    const other = event({ title: "Long run", allDay: true, start: "2026-11-07", end: "2026-11-08" });
    expect(findDayMatch(identity, "2026-11-07", [nextDay, other])).toBeNull();
  });
});

describe("nonConsumerEmailDomain", () => {
  it("returns organizational domains and skips consumer webmail providers", () => {
    expect(nonConsumerEmailDomain("Info@NorthWay.org")).toBe("northway.org");
    expect(nonConsumerEmailDomain("alex@gmail.com")).toBeNull();
    expect(nonConsumerEmailDomain("alex@icloud.com")).toBeNull();
    expect(nonConsumerEmailDomain("alex@outlook.com")).toBeNull();
    expect(nonConsumerEmailDomain("alex@yahoo.com")).toBeNull();
    expect(nonConsumerEmailDomain("alex@proton.me")).toBeNull();
    expect(nonConsumerEmailDomain("not-an-email")).toBeNull();
  });
});

describe("sourceSender, sourceDomain, and multi-signal matches", () => {
  const email = {
    title: "All Elders and Wives Gathering",
    location: "North Way Wexford",
    people: ["info@northway.org"],
    senderNames: ["North Way Christian Community"],
  };

  it("matches as same when tagged sourceSender and partial title agree at the same time", () => {
    const existing = event({
      id: "breakfast",
      title: "All Elders and Wives Breakfast & Prayer",
      location: "North Way Christian Community",
      sourceSender: "info@northway.org",
      sourceDomain: "northway.org",
    });
    expect(findCalendarMatch(email, slot, [existing])).toEqual({ kind: "same", event: existing });
  });

  it("matches as same when tagged sourceDomain from another org address and partial title agree", () => {
    const existing = event({
      id: "breakfast",
      title: "All Elders and Wives Breakfast & Prayer",
      sourceSender: "events@northway.org",
      sourceDomain: "northway.org",
    });
    expect(findCalendarMatch(email, slot, [existing])).toEqual({ kind: "same", event: existing });
  });

  it("surfaces tagged sourceSender with an unrelated title as maybe", () => {
    const existing = event({
      id: "other-title",
      title: "Annual Breakfast",
      sourceSender: "info@northway.org",
    });
    expect(findCalendarMatch(email, slot, [existing])).toEqual({ kind: "maybe", event: existing });
  });

  it("surfaces tagged sourceDomain with venue/org overlap as maybe, and ignores it with no other cues", () => {
    const withOrg = event({
      id: "org-venue",
      title: "Morning Fellowship",
      location: "North Way Wexford",
      sourceSender: "events@northway.org",
      sourceDomain: "northway.org",
    });
    expect(findCalendarMatch(email, slot, [withOrg])).toEqual({ kind: "maybe", event: withOrg });

    const unrelated = event({
      id: "unrelated",
      title: "Youth Rehearsal",
      location: "Downtown Sanctuary",
      sourceSender: "events@northway.org",
      sourceDomain: "northway.org",
    });
    expect(findCalendarMatch(email, slot, [unrelated])).toBeNull();
  });

  it("never matches unrelated consumer-domain senders by domain, while keeping exact sender matches", () => {
    const gmailIdentity = { title: "All Elders and Wives Gathering", people: ["sam@gmail.com"] };
    const otherSender = event({
      id: "other-gmail",
      title: "All Elders and Wives Breakfast & Prayer",
      sourceSender: "pat@gmail.com",
      sourceDomain: "gmail.com",
    });
    expect(findCalendarMatch(gmailIdentity, slot, [otherSender])).toBeNull();

    const sameSender = event({
      id: "same-gmail",
      title: "All Elders and Wives Breakfast & Prayer",
      sourceSender: "sam@gmail.com",
    });
    expect(findCalendarMatch(gmailIdentity, slot, [sameSender])).toEqual({ kind: "same", event: sameSender });
  });

  it("respects the start-time tolerance and ignores all-day events for sender/domain tags", () => {
    const late = event({
      title: "All Elders and Wives Breakfast & Prayer",
      sourceSender: "info@northway.org",
      start: minutes(START, SAME_EVENT_START_TOLERANCE_MINUTES + 1),
      end: minutes(START, SAME_EVENT_START_TOLERANCE_MINUTES + 91),
    });
    const allDay = event({
      title: "All Elders and Wives Breakfast & Prayer",
      allDay: true,
      start: "2026-11-17",
      end: "2026-11-18",
      sourceSender: "info@northway.org",
    });
    expect(findCalendarMatch(email, slot, [late, allDay])).toBeNull();
  });

  it("surfaces untagged events with partial title overlap and venue or sender org cues as maybe", () => {
    const existing = event({
      id: "untagged",
      title: "All Elders and Wives Breakfast & Prayer",
      location: "North Way Christian Community",
    });
    expect(findCalendarMatch(email, slot, [existing])).toEqual({ kind: "maybe", event: existing });

    // Even without senderNames or location on the suggestion, the domain label "northway" matches "North Way".
    const domainOnly = { title: "All Elders and Wives Gathering", people: ["info@northway.org"] };
    expect(findCalendarMatch(domainOnly, slot, [existing])).toEqual({ kind: "maybe", event: existing });
  });

  it("keeps partial title overlap without venue/org overlap or tags as no match", () => {
    const designIdentity = { title: "Design Review", location: "Studio A", people: ["alex@acme.org"], senderNames: ["Alex"] };
    const other = event({
      title: "Design Systems Office Hours Review Session",
      location: "Conference Room 4",
    });
    expect(findCalendarMatch(designIdentity, slot, [other])).toBeNull();
  });

  it("keeps unrelated titles with only generic location words apart", () => {
    const generic = { title: "Morning Meeting", location: "Zoom Meeting 100 Main Street USA", people: ["info@other.org"] };
    const other = event({
      title: "Afternoon Sync",
      location: "Zoom Video Call 200 Oak Street USA",
    });
    expect(findCalendarMatch(generic, slot, [other])).toBeNull();
  });

  it("ranks title > attendee > tagged sender+title > tagged sender > full location / multi-signal", () => {
    const multiIdentity = {
      title: "All Elders and Wives Gathering",
      location: "1435 Bedford Ave, Pittsburgh, PA 15219",
      people: ["info@northway.org"],
      senderNames: ["North Way Christian Community"],
    };
    const multi = event({ id: "multi", title: "All Elders and Wives Breakfast & Prayer", location: "North Way Christian Community" });
    const senderOnly = event({ id: "sender", title: "Morning Gathering", sourceSender: "info@northway.org" });
    const senderTitle = event({ id: "sender-title", title: "All Elders and Wives Breakfast & Prayer", sourceSender: "info@northway.org" });
    const attendee = event({ id: "attendee", title: "Different Title", attendees: ["info@northway.org"] });
    const titled = event({ id: "titled", title: "All Elders and Wives Gathering" });

    expect(findCalendarMatch(multiIdentity, slot, [multi, senderOnly, senderTitle, attendee, titled])?.event.id).toBe("titled");
    expect(findCalendarMatch(multiIdentity, slot, [multi, senderOnly, senderTitle, attendee])?.event.id).toBe("attendee");
    expect(findCalendarMatch(multiIdentity, slot, [multi, senderOnly, senderTitle])?.event.id).toBe("sender-title");
    expect(findCalendarMatch(multiIdentity, slot, [multi, senderOnly])?.event.id).toBe("sender");
    expect(findCalendarMatch(multiIdentity, slot, [multi])?.event.id).toBe("multi");
  });
});
