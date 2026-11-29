import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { clearScheduleCache } from "./calendarScheduleCache";
import { clearInvitationEventCache } from "./useInvitationEvent";
import { clearAiApiKey, DEFAULT_AI_FEATURES, saveAiFeatures, saveAiProvider, setAiApiKey, type AiFeatureFlags } from "./aiSettings";
import { proactiveDwellMs } from "./proactiveBrief";
import { searchedRange, SLOTS_PER_DAY } from "./scheduling";
import { App, formatMailTimestamp, messagesWithQueuedReplies } from "./App";
import { mailClient } from "./data/client";
import { DEMO_ACCOUNT_ID } from "./data/demoDataset";
import { readAvailabilityPreferences, saveAvailabilityPreferences, saveAvailabilityProfiles } from "./settings";
import type { OutboxItem } from "./correspondence";
import type { ContactProfile, ContactTimelineItem, MeetingProposal } from "./domain";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("keeps one read-only context panel beside the conversation, with a single Set Up AI hint until AI is chosen, and workspace shortcuts still switch views", async () => {
  render(<App />);

  await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
  const panel = screen.getByRole("complementary", { name: "Conversation context" });
  expect(screen.queryByRole("button", { name: "Close contact pane" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Actions (Shift+A)" })).not.toBeInTheDocument();

  fireEvent.keyDown(window, { key: "A", shiftKey: true });
  expect(screen.getByRole("complementary", { name: "Conversation context" })).toBe(panel);
  expect(screen.queryByRole("complementary", { name: "Actions" })).not.toBeInTheDocument();
  // Without a provider, the brief section is the one place AI is mentioned; Ask isn't offered at all.
  const brief = within(panel).getByRole("region", { name: "Brief" });
  expect(brief).toHaveTextContent("Set up AI to get a brief of each conversation, suggested next steps, and answers to your questions about it.");
  expect(within(brief).getByRole("button", { name: "Set Up AI" })).toBeInTheDocument();
  expect(within(panel).queryByRole("region", { name: "Ask about this conversation" })).not.toBeInTheDocument();
  expect(within(panel).queryByText(/AI settings/i)).not.toBeInTheDocument();
  expect(within(panel).queryByRole("textbox")).not.toBeInTheDocument();
  expect(within(panel).queryByRole("combobox")).not.toBeInTheDocument();

  fireEvent.keyDown(window, { key: "3" });
  expect(screen.getByRole("region", { name: "Tasks" })).toBeInTheDocument();
  expect(screen.queryByRole("region", { name: "Inbox" })).not.toBeInTheDocument();
  expect(screen.queryByRole("region", { name: "Conversation" })).not.toBeInTheDocument();
  expect(screen.queryByRole("complementary", { name: "Conversation context" })).not.toBeInTheDocument();
});

it("follows a new message's recipients in the context panel instead of the conversation behind it", async () => {
  render(<App />);
  await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
  expect(screen.getByRole("complementary", { name: "Conversation context" })).toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "New Message (c)" }));
  const composer = await screen.findByRole("dialog", { name: "New Message" });
  const panel = await screen.findByRole("complementary", { name: "Compose context" });
  expect(screen.queryByRole("complementary", { name: "Conversation context" })).not.toBeInTheDocument();
  expect(panel).toHaveTextContent("Add a recipient to see your history with them.");

  const to = within(composer).getByRole("textbox", { name: "To" });
  fireEvent.change(to, { target: { value: "hello@threestrands.local," } });
  await waitFor(() => expect(panel).not.toHaveTextContent("Add a recipient to see your history with them."));
  // The panel names the recipient, even with nothing saved about them.
  expect(within(panel).getAllByRole("region", { name: /^About / }).map((region) => region.getAttribute("aria-label"))).toEqual(["About hello@threestrands.local"]);

  fireEvent.click(within(composer).getByRole("button", { name: "Save and Close Draft" }));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "New Message" })).not.toBeInTheDocument());
  expect(screen.getByRole("complementary", { name: "Conversation context" })).toBeInTheDocument();
  expect(screen.queryByRole("complementary", { name: "Compose context" })).not.toBeInTheDocument();
});

it("follows a reply's recipients in the conversation panel", async () => {
  localStorage.removeItem("threestrands.demoCorrespondence");
  try {
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    const panel = screen.getByRole("complementary", { name: "Conversation context" });
    expect(within(panel).getAllByRole("region", { name: /^About / })).toHaveLength(1);

    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    const composer = await screen.findByRole("dialog", { name: "Reply Message" });
    // A reply keeps the conversation panel, so its brief and chat stay at hand.
    expect(screen.getByRole("complementary", { name: "Conversation context" })).toBe(panel);
    expect(screen.queryByRole("complementary", { name: "Compose context" })).not.toBeInTheDocument();
    await waitFor(() => expect(panel).not.toHaveTextContent("Add a recipient to see your history with them."));
    expect(within(panel).getAllByRole("region", { name: /^About / })).toHaveLength(1);

    const to = within(composer).getByRole("textbox", { name: "To" });
    fireEvent.change(to, { target: { value: `${(to as HTMLInputElement).value}, carol@example.com,` } });
    expect((to as HTMLInputElement).value).toContain("carol@example.com");
    expect(within(panel).queryByRole("group", { name: "Showing history with" })).not.toBeInTheDocument();
    expect(within(panel).queryByRole("button", { name: /^Show history with / })).not.toBeInTheDocument();

    fireEvent.click(within(composer).getByRole("button", { name: "Save and Close Draft" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Reply Message" })).not.toBeInTheDocument());
    expect(within(screen.getByRole("complementary", { name: "Conversation context" })).getAllByRole("region", { name: /^About / })).toHaveLength(1);
  } finally {
    localStorage.removeItem("threestrands.demoCorrespondence");
  }
});

it("inserts open times from the reply's context panel into that reply instead of starting another", async () => {
  localStorage.removeItem("threestrands.demoCorrespondence");
  clearScheduleCache();
  const soonStart = new Date(Math.floor(Date.now() / 1000) * 1000 + 86_400_000).toISOString();
  vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
    { email: "calendar@example.com", connectedAt: "2026-09-18T00:00:00Z", status: "connected" },
  ]);
  vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
  vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
    // Inside the coming week that is searched.
    candidates: [{ start: soonStart, end: new Date(Date.parse(soonStart) + 30 * 60_000).toISOString(), status: "verified" }],
    checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
  });
  try {
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    const panel = screen.getByRole("complementary", { name: "Conversation context" });
    // Reading a conversation offers no availability to insert.
    expect(within(panel).queryByRole("region", { name: "Availability" })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    const composer = await screen.findByRole("dialog", { name: "Reply Message" });
    const editor = within(composer).getByRole("textbox", { name: "Message Body" });
    editor.innerHTML = "<p>Here is what I have</p>";
    fireEvent.input(editor);
    // Leave the caret after the user's line, as the panel's insert goes where they were typing.
    const caret = document.createRange();
    caret.selectNodeContents(editor.querySelector("p")!);
    caret.collapse(false);
    window.getSelection()!.removeAllRanges();
    window.getSelection()!.addRange(caret);
    fireEvent.blur(editor);
    const availability = await within(panel).findByRole("region", { name: "Availability" });
    fireEvent.click(within(availability).getByRole("button", { name: "Find Times" }));
    fireEvent.click(await within(availability).findByRole("button", { name: /^Insert / }));

    await waitFor(() => expect(editor.textContent).toContain(String(new Date(soonStart).getFullYear())));
    const text = editor.textContent ?? "";
    expect(text.indexOf("Here is what I have")).toBe(0);
    expect(text.indexOf("Here is what I have")).toBeLessThan(text.indexOf(String(new Date(soonStart).getFullYear())));
    expect(screen.getByRole("dialog", { name: "Reply Message" })).toBe(composer);
  } finally {
    localStorage.removeItem("threestrands.demoCorrespondence");
  }
});

it("finds times in a conversation's context panel with its account's availability profile", async () => {
  clearScheduleCache();
  const churchHours = [{ weekday: 2, start: "18:30", end: "21:00" }];
  saveAvailabilityPreferences({ ...readAvailabilityPreferences(), driveTimeBufferMinutes: 15 });
  saveAvailabilityProfiles({
    defaultProfile: { id: "default", name: "Work" },
    otherProfiles: [{ id: "church", name: "Church", workingWindows: churchHours, defaultDurationMinutes: 60 }],
    accountDefaults: { [DEMO_ACCOUNT_ID]: "church" },
  });
  vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
    { email: "calendar@example.com", connectedAt: "2026-09-18T00:00:00Z", status: "connected" },
  ]);
  vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
  const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
  try {
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    const panel = screen.getByRole("complementary", { name: "Conversation context" });
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    await screen.findByRole("dialog", { name: "Reply Message" });
    const availability = await within(panel).findByRole("region", { name: "Availability" });
    fireEvent.click(within(availability).getByRole("button", { name: "Find Times" }));

    await waitFor(() => expect(find).toHaveBeenCalledWith(expect.objectContaining({
      preferences: expect.objectContaining({ workingWindows: churchHours, defaultDurationMinutes: 60, driveTimeBufferMinutes: 15 }),
    })));
  } finally {
    localStorage.removeItem("threestrands.demoCorrespondence");
    localStorage.removeItem("threestrands.settings.availabilityProfiles");
  }
});

it("selects the associated lunch hours after Find Times reads the conversation", async () => {
  clearScheduleCache();
  const lunchHours = [{ weekday: 2, start: "12:00", end: "13:30" }];
  saveAvailabilityPreferences({ ...readAvailabilityPreferences(), driveTimeBufferMinutes: 15 });
  saveAvailabilityProfiles({ defaultProfile: { id: "default", name: "Meetings" },
    otherProfiles: [{ id: "lunch", name: "Lunch", workingWindows: lunchHours, defaultDurationMinutes: 60 }],
    accountDefaults: {}, meetingTypeProfiles: { lunch: "lunch" },
  });
  saveAiProvider("openai");
  saveAiFeatures({ ...DEFAULT_AI_FEATURES, proactiveBriefs: false, draftAssist: true });
  await setAiApiKey("test-key");
  vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
    { email: "calendar@example.com", connectedAt: "2026-09-18T00:00:00Z", status: "connected" },
  ]);
  vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
  vi.spyOn(mailClient, "findTimes").mockResolvedValue({
    meetingType: "lunch", rangeStart: new Date(Date.now() + 3600000).toISOString(), rangeEnd: new Date(Date.now() + 86400000 * 7).toISOString(),
    durationMinutes: null, weekdays: [], dayStart: null, dayEnd: null, reason: "Your draft asks Jimmy to grab lunch.",
  });
  const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
  try {
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    await screen.findByRole("dialog", { name: "Reply Message" });
    const panel = screen.getByRole("complementary", { name: "Conversation context" });
    const availability = await within(panel).findByRole("region", { name: "Availability" });
    fireEvent.click(within(availability).getByRole("button", { name: "Find Times" }));
    await waitFor(() => expect(find).toHaveBeenLastCalledWith(expect.objectContaining({
      preferences: expect.objectContaining({ workingWindows: lunchHours, defaultDurationMinutes: 60, driveTimeBufferMinutes: 15 }),
    })));
    expect(within(availability).getByRole("combobox", { name: "Hours" })).toHaveValue("lunch");
  } finally {
    localStorage.removeItem("threestrands.demoCorrespondence");
    localStorage.removeItem("threestrands.settings.availabilityProfiles");
    saveAiProvider("none");
    saveAiFeatures(DEFAULT_AI_FEATURES);
    await clearAiApiKey();
  }
});

it("searches a conversation with the profile chosen in its context panel", async () => {
  clearScheduleCache();
  const churchHours = [{ weekday: 2, start: "18:30", end: "21:00" }];
  saveAvailabilityPreferences({ ...readAvailabilityPreferences(), driveTimeBufferMinutes: 15 });
  saveAvailabilityProfiles({
    defaultProfile: { id: "default", name: "Work" },
    otherProfiles: [{ id: "church", name: "Church", workingWindows: churchHours, defaultDurationMinutes: 60 }],
    accountDefaults: {},
  });
  vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
    { email: "calendar@example.com", connectedAt: "2026-09-18T00:00:00Z", status: "connected" },
  ]);
  vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
  const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
    candidates: [{ start: "2030-01-08T23:30:00Z", end: "2030-01-09T00:30:00Z", status: "verified" }],
    checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
  });
  try {
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    const panel = screen.getByRole("complementary", { name: "Conversation context" });
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));
    await screen.findByRole("dialog", { name: "Reply Message" });
    const availability = await within(panel).findByRole("region", { name: "Availability" });
    fireEvent.click(within(availability).getByRole("button", { name: "Find Times" }));

    const profile = await within(availability).findByRole("combobox", { name: "Hours" });
    expect(profile).toHaveValue("default");
    fireEvent.change(profile, { target: { value: "church" } });

    await waitFor(() => expect(find).toHaveBeenLastCalledWith(expect.objectContaining({
      preferences: expect.objectContaining({ workingWindows: churchHours, defaultDurationMinutes: 60 }),
    })));
    expect(await within(availability).findByRole("combobox", { name: "Hours" })).toHaveValue("church");
  } finally {
    localStorage.removeItem("threestrands.demoCorrespondence");
    localStorage.removeItem("threestrands.settings.availabilityProfiles");
  }
});

it("moves between a new draft and its context panel with F6 or Mod+Shift+P, and Escape in the panel returns to the draft", async () => {
  render(<App />);
  await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
  fireEvent.click(screen.getByRole("button", { name: "New Message (c)" }));
  const composer = await screen.findByRole("dialog", { name: "New Message" });
  const panel = await screen.findByRole("complementary", { name: "Compose context" });
  const body = within(composer).getByRole("textbox", { name: "Message Body" });
  body.focus();

  fireEvent.keyDown(body, { key: "F6" });
  expect(panel.contains(document.activeElement)).toBe(true);
  fireEvent.keyDown(document.activeElement!, { key: "F6" });
  expect(body).toHaveFocus();

  fireEvent.keyDown(body, { key: "P", metaKey: true, shiftKey: true });
  expect(panel.contains(document.activeElement)).toBe(true);
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  expect(body).toHaveFocus();
  expect(screen.getByRole("dialog", { name: "New Message" })).toBe(composer);
});

it("shows the command palette's shortcut in its navigation tooltip", async () => {
  render(<App />);
  await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
  const button = screen.getByRole("button", { name: "Command Palette (Ctrl+K)" });
  expect(button.parentElement?.querySelector("[role=tooltip]")).toHaveTextContent("Command PaletteCtrl+K");
});

it("shows a conversation participant on the next meeting and opens its details in the calendar", async () => {
  clearScheduleCache();
  vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
    { email: "calendar@example.com", connectedAt: "2026-09-18T00:00:00Z", status: "connected" },
  ]);
  const start = new Date(Date.now() + 26 * 60 * 60 * 1000);
  vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
    events: [
      { id: "kickoff", accountId: "calendar@example.com", title: "Onboarding kickoff", allDay: false,
        start: start.toISOString(), end: new Date(start.getTime() + 30 * 60 * 1000).toISOString(), attendees: ["hello@threestrands.local"] },
      { id: "other", accountId: "calendar@example.com", title: "Unrelated sync", allDay: false,
        start: start.toISOString(), end: new Date(start.getTime() + 30 * 60 * 1000).toISOString(), attendees: ["someone@example.com"] },
    ],
    errors: [],
  });
  render(<App />);
  await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
  const panel = screen.getByRole("complementary", { name: "Conversation context" });

  const meetings = await within(panel).findByRole("region", { name: "Upcoming meetings" });
  expect(within(meetings).queryByText("Unrelated sync")).not.toBeInTheDocument();
  expect(within(meetings).getByRole("button", { name: /Onboarding kickoff/ })).toHaveTextContent("with ThreeStrands");
  fireEvent.click(within(meetings).getByRole("button", { name: /Onboarding kickoff/ }));

  expect(await screen.findByRole("region", { name: "Calendar week" })).toBeInTheDocument();
  expect(await screen.findByRole("region", { name: "Onboarding kickoff details" })).toBeInTheDocument();
  expect(screen.queryByRole("complementary", { name: "Conversation context" })).not.toBeInTheDocument();
});

it("shows what else is on an invitation's day in the context, and opens the schedule on that day with t", async () => {
  clearScheduleCache();
  clearInvitationEventCache();
  const originalGetThread = mailClient.getThread.bind(mailClient);
  vi.spyOn(mailClient, "getThread").mockImplementation(async (id) => {
    const detail = await originalGetThread(id);
    return id === "welcome" ? { ...detail, messages: detail.messages.map((message) => ({ ...message,
      attachments: [{ id: "invite", filename: "invite.ics", mimeType: "text/calendar; method=REQUEST", size: 100 }],
    })) } : detail;
  });
  vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([{ email: "calendar@example.com", connectedAt: "2026-10-01T00:00:00Z", status: "connected" }]);
  const day = new Date(2030, 0, 8);
  const at = (hour: number) => new Date(2030, 0, 8, hour).toISOString();
  vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [
    { id: "board", accountId: "calendar@example.com", title: "Board meeting", allDay: false, start: at(14), end: at(15) },
  ], errors: [] });
  vi.spyOn(mailClient, "previewCalendarAttachment").mockResolvedValue({ events: [{ uid: "summit@example.com", title: "Summit",
    start: at(14), end: at(16), allDay: false, timeZone: null,
    location: null, description: null, organizer: "Taylor", attendeeCount: 3, recurring: false, status: "CONFIRMED" }], truncated: false });
  vi.spyOn(mailClient, "findCalendarInvitation").mockResolvedValue(null);
  render(<App />);
  await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
  const panel = screen.getByRole("complementary", { name: "Conversation context" });

  const thatDay = await within(panel).findByRole("region", { name: "Your calendar that day" });
  expect(await within(thatDay).findByRole("button", { name: /Board meeting/ })).toHaveTextContent("Conflicts with this time");

  fireEvent.keyDown(window, { key: "t" });
  const schedule = await screen.findByRole("complementary", { name: "Schedule" });
  expect(within(schedule).getByRole("heading", { level: 2 })).toHaveTextContent(
    new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric" }).format(day));
});

describe("conversation brief", () => {
  const briefResult = {
    summary: { summary: "- Welcome to the app.\n- Nothing is due.", generatedAt: "2099-01-01T00:00:00Z", revision: "2099-01-01T00:00:00Z" },
    analysis: { proposals: [], hiddenCount: 0 },
  };

  // Only the named features, so each test states exactly what it relies on.
  const NO_AI_FEATURES: AiFeatureFlags = Object.fromEntries(
    Object.keys(DEFAULT_AI_FEATURES).map((flag) => [flag, false])) as AiFeatureFlags;

  async function enableAi(features: Partial<AiFeatureFlags>) {
    saveAiProvider("openai");
    saveAiFeatures({ ...NO_AI_FEATURES, ...features });
    await setAiApiKey("test-key");
  }

  afterEach(async () => {
    saveAiProvider("none");
    saveAiFeatures(DEFAULT_AI_FEATURES);
    await clearAiApiKey();
  });

  it.each(["none", "brief", "suggestions", "chat"] as const)("shows native invitation actions and suppresses AI event suggestions (%s)", async (mode) => {
    clearScheduleCache();
    if (mode !== "none") await enableAi({ summarize: mode === "brief", actionExtraction: true, threadChat: mode === "chat" });
    const originalGetThread = mailClient.getThread.bind(mailClient);
    vi.spyOn(mailClient, "getThread").mockImplementation(async (id) => {
      const detail = await originalGetThread(id);
      return id === "welcome" ? { ...detail, messages: detail.messages.map((message) => ({ ...message,
        attachments: [{ id: "invite", filename: "invite.ics", mimeType: "text/calendar; method=REQUEST", size: 100 }],
      })) } : detail;
    });
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([{ email: "calendar@example.com", connectedAt: "2026-10-01T00:00:00Z", status: "connected" }]);
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    vi.spyOn(mailClient, "previewCalendarAttachment").mockResolvedValue({ events: [{ uid: "invitation@example.com", title: "Existing invitation",
      start: "2030-01-08T18:00:00Z", end: "2030-01-08T20:00:00Z", allDay: false, timeZone: null,
      location: null, description: null, organizer: "Taylor", attendeeCount: 3, recurring: false, status: "CONFIRMED" }], truncated: false });
    vi.spyOn(mailClient, "findCalendarInvitation").mockResolvedValue({ id: "existing", accountId: "calendar@example.com", title: "Existing invitation",
      start: "2030-01-08T18:00:00Z", end: "2030-01-08T20:00:00Z", allDay: false, canRespond: true, responseStatus: "needsAction" });
    const meeting: MeetingProposal = { type: "meeting", intent: "attend", title: "Duplicate AI event", participants: [], location: null,
      rawTimeLanguage: "Tuesday", normalizedStart: null, normalizedEnd: null, searchRangeStart: null, searchRangeEnd: null,
      durationMinutes: 120, timeZone: null, confidence: 1, evidence: { sourceMessageId: "welcome-message", excerpt: "command palette" } };
    const analysis = { proposals: [meeting], hiddenCount: 0 };
    const brief = vi.spyOn(mailClient, "briefThread").mockResolvedValue({ ...briefResult, analysis });
    const analyze = vi.spyOn(mailClient, "analyzeThread").mockResolvedValue(analysis);
    const chat = vi.spyOn(mailClient, "threadChat").mockResolvedValue({ answer: "Here is the invitation.", analysis,
      replyDraft: null, sources: [], searched: [], attachments: [], availability: null });
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    const panel = screen.getByRole("complementary", { name: "Conversation context" });
    expect(within(panel).queryByRole("region", { name: "Invitation" })).not.toBeInTheDocument();
    const invitation = await screen.findByRole("region", { name: "Calendar invitation" });
    expect(await within(invitation).findByRole("button", { name: "Going" })).toBeEnabled();
    expect(within(invitation).getByRole("button", { name: "Maybe" })).toBeEnabled();
    expect(within(invitation).getByRole("button", { name: "Not going" })).toBeEnabled();
    expect(within(panel).queryByRole("button", { name: "Find Times" })).not.toBeInTheDocument();
    if (mode === "brief") {
      fireEvent.click(await within(panel).findByRole("button", { name: "Get Brief" }));
      await within(panel).findByText("Welcome to the app.");
      expect(brief).toHaveBeenCalledTimes(1);
    } else if (mode === "suggestions") {
      fireEvent.click(await within(panel).findByRole("button", { name: "Get Suggestions" }));
      await waitFor(() => expect(analyze).toHaveBeenCalledTimes(1));
      await waitFor(() => expect(within(panel).queryByText("Looking for suggestions…")).not.toBeInTheDocument());
    } else if (mode === "chat") {
      fireEvent.click(within(panel).getByRole("button", { name: /Ask about this conversation/ }));
      const input = within(panel).getByRole("textbox", { name: "Ask About This Conversation" });
      fireEvent.change(input, { target: { value: "What should I do with this invitation?" } });
      fireEvent.keyDown(input, { key: "Enter" });
      await within(panel).findByText("Here is the invitation.");
      expect(chat).toHaveBeenCalledTimes(1);
      expect(within(panel).queryByRole("button", { name: /Added 1 suggestion/ })).not.toBeInTheDocument();
    }
    expect(within(panel).queryByText("Duplicate AI event")).not.toBeInTheDocument();
    expect(within(panel).queryByRole("button", { name: "Add to Calendar" })).not.toBeInTheDocument();
    expect(within(panel).queryByRole("heading", { name: "Suggested" })).not.toBeInTheDocument();
    expect(within(invitation).getByRole("button", { name: "Suggest a different time" })).toBeEnabled();
  });

  it("fetches the whole brief in one request when Shift+A finds nothing yet", async () => {
    await enableAi({ summarize: true, actionExtraction: true });
    const briefThread = vi.spyOn(mailClient, "briefThread").mockResolvedValue(briefResult);
    const analyzeThread = vi.spyOn(mailClient, "analyzeThread");
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    const panel = screen.getByRole("complementary", { name: "Conversation context" });
    await within(panel).findByRole("button", { name: "Get Brief" });

    fireEvent.keyDown(window, { key: "A", shiftKey: true });

    await waitFor(() => expect(briefThread).toHaveBeenCalledTimes(1));
    expect(analyzeThread).not.toHaveBeenCalled();
    expect(await within(panel).findByText("Welcome to the app.")).toBeInTheDocument();
    // With nothing suggested, the brief stands alone rather than under an empty Suggested heading.
    expect(within(panel).queryByRole("heading", { name: "Suggested" })).not.toBeInTheDocument();
    expect(within(panel).queryByText("Nothing to schedule or follow up on.")).not.toBeInTheDocument();

    // Nothing is missing now, so the shortcuts ask again only through Refresh.
    fireEvent.keyDown(window, { key: "A", shiftKey: true });
    fireEvent.keyDown(window, { key: "i" });
    await waitFor(() => expect(within(panel).queryByRole("status")).not.toBeInTheDocument());
    expect(briefThread).toHaveBeenCalledTimes(1);
    fireEvent.click(within(panel).getByRole("button", { name: "Refresh brief" }));
    await waitFor(() => expect(briefThread).toHaveBeenCalledTimes(2));
  });

  it.each([false, true])("keeps a late summary off the conversation selected while it was pending (combined brief: %s)", async (combined) => {
    await enableAi({ summarize: true, actionExtraction: combined });
    let finishRequest!: () => void;
    const summarizeThread = vi.spyOn(mailClient, "summarizeThread").mockImplementation(() => new Promise((resolve) => {
      finishRequest = () => resolve(briefResult.summary);
    }));
    const briefThread = vi.spyOn(mailClient, "briefThread").mockImplementation(() => new Promise((resolve) => {
      finishRequest = () => resolve(briefResult);
    }));
    const other = await mailClient.getThread("roadmap");
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    const panel = screen.getByRole("complementary", { name: "Conversation context" });
    fireEvent.click(await within(panel).findByRole("button", { name: "Get Brief" }));
    await waitFor(() => expect(combined ? briefThread : summarizeThread).toHaveBeenCalledTimes(1));

    fireEvent.click(screen.getByRole("option", { name: new RegExp(other.thread.subject) }));
    await screen.findByRole("heading", { name: other.thread.subject });
    await act(async () => finishRequest());

    expect(screen.getByRole("heading", { name: other.thread.subject })).toBeInTheDocument();
    expect(within(panel).queryByText("Welcome to the app.")).not.toBeInTheDocument();
    expect(combined ? summarizeThread : briefThread).not.toHaveBeenCalled();
  });

  describe("scheduling meetings from the panel", () => {
    const hour = 3_600_000;
    // A fixed local time of day keeps the 30-minute meeting inside one day column
    // regardless of when the suite runs; a start near midnight would render it twice.
    const daysAheadAt10 = (days: number, minutes = 0) => {
      const date = new Date();
      date.setDate(date.getDate() + days);
      date.setHours(10, minutes, 0, 0);
      return date.toISOString();
    };
    const meetingAt = (daysAhead: number) => ({
      type: "meeting" as const, intent: "schedule", title: "Budget review", participants: ["jane@example.com"], location: null,
      rawTimeLanguage: "Thursday at 3", normalizedStart: daysAheadAt10(daysAhead),
      normalizedEnd: daysAheadAt10(daysAhead, 30), searchRangeStart: null, searchRangeEnd: null,
      durationMinutes: 30, timeZone: "America/New_York", confidence: 0.9,
      evidence: { sourceMessageId: "welcome-message", excerpt: "command palette" },
    });

    async function openWithMeeting(meeting: MeetingProposal, calendarEmails = ["calendar@example.com"]) {
      clearScheduleCache();
      await enableAi({ actionExtraction: true, threadChat: true });
      vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue(calendarEmails.map((email) => ({ email, connectedAt: "2026-09-01T00:00:00Z", status: "connected" as const })));
      vi.spyOn(mailClient, "listCalendarOptions").mockResolvedValue(calendarEmails.map((accountId) => ({ id: "primary", accountId, name: "Work", primary: true, selected: true, writable: true })));
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
      vi.spyOn(mailClient, "analyzeThread").mockResolvedValue({ proposals: [meeting], hiddenCount: 0 });
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
      const panel = screen.getByRole("complementary", { name: "Conversation context" });
      fireEvent.click(await within(panel).findByRole("button", { name: "Get Suggestions" }));
      const schedule = await within(panel).findByRole("group", { name: "Schedule" });
      return { panel, schedule };
    }

    it("accepts one offered time: the event dialog opens from the suggestion, and the confirmation is drafted once the event exists", async () => {
      clearScheduleCache();
      await enableAi({ summarize: true, actionExtraction: true });
      vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([{ email: "calendar@example.com", connectedAt: "2026-09-01T00:00:00Z", status: "connected" }]);
      vi.spyOn(mailClient, "listCalendarOptions").mockResolvedValue([{ id: "primary", accountId: "calendar@example.com", name: "Work", primary: true, selected: true, writable: true }]);
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
      const meeting = { ...meetingAt(3), rawTimeLanguage: "Monday at 2:00 or 3:00 pm", normalizedStart: null, normalizedEnd: null, location: "Alloy26" };
      const times = [{ sourceText: "Monday at 2:00 or 3:00 pm", localStart: "2099-11-02T14:00", durationMinutes: null, timeZone: null }];
      vi.spyOn(mailClient, "briefThread").mockResolvedValue({ ...briefResult, analysis: { proposals: [meeting], hiddenCount: 0 }, offeredTimes: { sourceMessageId: "welcome-message", times } });
      const slot = { start: "2099-11-02T19:00:00Z", end: "2099-11-02T19:30:00Z" };
      vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([{ ...slot, issue: null, outsideWorkingHours: false, check: { status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] } }]);
      const create = vi.spyOn(mailClient, "createCalendarEvent").mockResolvedValue({ id: "created", accountId: "calendar@example.com", title: "Budget review", start: slot.start, end: slot.end, allDay: false });
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
      const panel = screen.getByRole("complementary", { name: "Conversation context" });
      fireEvent.click(await within(panel).findByRole("button", { name: "Get Brief" }));

      const offered = await within(panel).findByRole("region", { name: "Proposed times" });
      const option = await within(offered).findByRole("checkbox", { name: /^Include 1\./ });
      await waitFor(() => expect(option).toBeEnabled());
      // The suggestion defers to the offered times instead of adding an event with no time.
      const schedule = within(panel).getByRole("group", { name: "Schedule" });
      expect(within(schedule).queryByRole("button", { name: "Add to Calendar" })).not.toBeInTheDocument();
      fireEvent.click(within(schedule).getByRole("button", { name: "Choose a Time in Availability" }));
      expect(option).toHaveFocus();

      fireEvent.click(option);
      fireEvent.click(within(offered).getByRole("button", { name: "Accept & Add to Calendar" }));
      const dialog = await screen.findByRole("dialog", { name: "New Event" });
      expect(within(dialog).getByLabelText("Title")).toHaveValue("Budget review");
      expect(within(dialog).getByLabelText("Location")).toHaveValue("Alloy26");
      expect(within(dialog).getByRole("button", { name: "Remove jane@example.com" })).toBeInTheDocument();
      expect(screen.queryByRole("dialog", { name: "Reply Message" })).not.toBeInTheDocument();
      await waitFor(() => expect(within(dialog).getByLabelText("Calendar")).toHaveValue("calendar@example.com\nprimary"));
      fireEvent.click(within(dialog).getByRole("button", { name: "Create event" }));

      await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({ title: "Budget review", start: new Date(slot.start).toISOString(), attendees: ["jane@example.com"] })));
      const reply = await screen.findByRole("dialog", { name: "Reply Message" });
      await waitFor(() => expect(within(reply).getByRole("textbox", { name: "Message Body" })).toHaveTextContent("That time works for me:"));
      expect(screen.getByText("Added to calendar")).toBeInTheDocument();
      expect(screen.queryByRole("region", { name: "Calendar week" })).not.toBeInTheDocument();
    });

    it("checks the proposed time, then adds it to the calendar through the prefilled event dialog", async () => {
      const meeting = meetingAt(1);
      const check = vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      const create = vi.spyOn(mailClient, "createCalendarEvent").mockResolvedValue({ id: "created", accountId: "calendar@example.com", title: "Budget review", start: meeting.normalizedStart, end: meeting.normalizedEnd, allDay: false });
      const { schedule } = await openWithMeeting(meeting);

      expect(await within(schedule).findByText("You’re free")).toBeInTheDocument();
      expect(check).toHaveBeenCalledWith(expect.objectContaining({ start: meeting.normalizedStart, end: meeting.normalizedEnd }));
      fireEvent.click(within(schedule).getByRole("button", { name: "Add to Calendar" }));

      const dialog = await screen.findByRole("dialog", { name: "New Event" });
      expect(within(dialog).getByLabelText("Title")).toHaveValue("Budget review");
      expect(within(dialog).getByRole("button", { name: "Remove jane@example.com" })).toBeInTheDocument();
      expect(within(dialog).getByLabelText("Description")).toHaveValue("Scheduled from “Welcome to ThreeStrands”.\n\n“command palette”");
      expect(create).not.toHaveBeenCalled();
      await waitFor(() => expect(within(dialog).getByLabelText("Calendar")).toHaveValue("calendar@example.com\nprimary"));
      fireEvent.click(within(dialog).getByRole("button", { name: "Create event" }));

      await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({
        accountId: "calendar@example.com", calendarId: "primary", title: "Budget review", attendees: ["jane@example.com"],
        start: new Date(meeting.normalizedStart).toISOString(),
        // Tagged with the email the suggestion was read from, to recognize it on the calendar later.
        sourceMessageId: "welcome-message",
      })));
      expect(await screen.findByText("Added to calendar")).toBeInTheDocument();
      expect(await screen.findByRole("region", { name: "Calendar week" })).toBeInTheDocument();
      expect(await screen.findByRole("region", { name: "Budget review details" })).toBeInTheDocument();
      fireEvent.keyDown(window, { key: "Escape" });
      await waitFor(() => expect(screen.queryByRole("region", { name: "Calendar week" })).not.toBeInTheDocument());
      expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();
      expect(within(screen.getByRole("complementary", { name: "Conversation context" })).queryByText("Budget review")).not.toBeInTheDocument();
    });

    it("defaults the event to the primary calendar of the account the email arrived on", async () => {
      const { schedule } = await openWithMeeting(meetingAt(1), ["calendar@example.com", DEMO_ACCOUNT_ID]);
      fireEvent.click(await within(schedule).findByRole("button", { name: "Add to Calendar" }));
      const dialog = await screen.findByRole("dialog", { name: "New Event" });
      await waitFor(() => expect(within(dialog).getByLabelText("Calendar")).toHaveValue(`${DEMO_ACCOUNT_ID}\nprimary`));
    });

    it("opens an announced date-only event with blank times and no invitees", async () => {
      const day = new Date(Date.now() + 5 * 86_400_000);
      const date = `${day.getFullYear()}-${String(day.getMonth() + 1).padStart(2, "0")}-${String(day.getDate()).padStart(2, "0")}`;
      const next = new Date(day.getFullYear(), day.getMonth(), day.getDate() + 1);
      const nextDate = `${next.getFullYear()}-${String(next.getMonth() + 1).padStart(2, "0")}-${String(next.getDate()).padStart(2, "0")}`;
      const event: MeetingProposal = {
        ...meetingAt(5), intent: "attend", title: "Girls group bonfire", participants: [], location: "Glenn's house",
        rawTimeLanguage: "time TBA", normalizedStart: null, normalizedEnd: null, eventDate: date,
      };
      const check = vi.spyOn(mailClient, "checkProposedTime");
      const create = vi.spyOn(mailClient, "createCalendarEvent").mockResolvedValue({ id: "created", accountId: "calendar@example.com", title: "Girls group bonfire", start: date, end: nextDate, allDay: true });
      const { panel, schedule } = await openWithMeeting(event);

      expect(within(panel).getByText("Event")).toBeInTheDocument();
      expect(within(schedule).getByText(/· Time not set$/)).toBeInTheDocument();
      fireEvent.click(within(schedule).getByRole("button", { name: "Add to Calendar" }));
      const dialog = await screen.findByRole("dialog", { name: "New Event" });
      expect(within(dialog).getByLabelText("All day")).not.toBeChecked();
      expect(within(dialog).getByLabelText("Start date")).toHaveValue(date);
      expect(within(dialog).getByLabelText("Start time")).toHaveValue("");
      expect(within(dialog).getByLabelText("End time")).toHaveValue("");
      // All-day creation is still available when explicitly selected.
      fireEvent.click(within(dialog).getByLabelText("All day"));
      expect(within(dialog).getByLabelText("Location")).toHaveValue("Glenn's house");
      // The sender is not invited to an event they announced.
      expect(within(dialog).queryByRole("button", { name: /^Remove / })).not.toBeInTheDocument();
      await waitFor(() => expect(within(dialog).getByLabelText("Calendar")).toHaveValue("calendar@example.com\nprimary"));
      fireEvent.click(within(dialog).getByRole("button", { name: "Create event" }));
      await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({
        title: "Girls group bonfire", start: date, end: nextDate, allDay: true, location: "Glenn's house", attendees: [],
      })));
      expect(check).not.toHaveBeenCalled();
    });

    it("replies that a free time works, and finds other times in place without opening the calendar", async () => {
      const meeting = meetingAt(2);
      vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      const { schedule } = await openWithMeeting(meeting);

      fireEvent.click(await within(schedule).findByRole("button", { name: "Reply “That Works”" }));
      const editor = await screen.findByRole("textbox", { name: "Message Body" });
      await waitFor(() => expect(editor).toHaveTextContent("That time works for me:"));

      const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      fireEvent.click(within(schedule).getByRole("button", { name: "Find Other Times" }));
      expect(await within(schedule).findByText("No open times within the selected hours for this range.")).toBeInTheDocument();
      expect(find).toHaveBeenCalledTimes(1);
      expect(within(schedule).queryByRole("button", { name: "More Times" })).not.toBeInTheDocument();
      expect(screen.queryByRole("complementary", { name: "Schedule" })).not.toBeInTheDocument();
    });

    it("keeps a failed chat suggestion reviewable, then opens the saved event and replaces the review link", async () => {
      const meeting = meetingAt(1);
      const unrelated = { ...meeting, title: "Another meeting" };
      vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      const { panel } = await openWithMeeting(unrelated);
      vi.spyOn(mailClient, "threadChat").mockResolvedValue({
        answer: "I've prepared the class for review.", analysis: { proposals: [meeting], hiddenCount: 0 },
        replyDraft: null, sources: [], searched: [], attachments: [], availability: null,
      });
      const saved = { id: "primary:created", calendarId: "primary", accountId: "calendar@example.com", title: "Budget review",
        start: meeting.normalizedStart, end: meeting.normalizedEnd, allDay: false };
      const create = vi.spyOn(mailClient, "createCalendarEvent")
        .mockRejectedValueOnce(new Error("Could not save event")).mockResolvedValueOnce(saved);
      vi.mocked(mailClient.listScheduleEvents).mockImplementation(async () => ({ events: create.mock.calls.length >= 2 ? [saved] : [], errors: [] }));
      const remove = vi.spyOn(mailClient, "removeThreadSuggestion").mockResolvedValue(true);
      fireEvent.click(within(panel).getByRole("button", { name: /Ask about this conversation/ }));
      const input = within(panel).getByRole("textbox", { name: "Ask About This Conversation" });
      fireEvent.change(input, { target: { value: "add this class to my calendar" } });
      fireEvent.keyDown(input, { key: "Enter" });
      const review = await within(panel).findByRole("button", { name: "Added 1 suggestion to review" });
      fireEvent.click(review);
      const card = within(panel).getByText("Budget review").closest("article")!;
      fireEvent.click(await within(card).findByRole("button", { name: "Add to Calendar" }));
      const dialog = await screen.findByRole("dialog", { name: "New Event" });
      await waitFor(() => expect(within(dialog).getByLabelText("Calendar")).toHaveValue("calendar@example.com\nprimary"));
      fireEvent.click(within(dialog).getByRole("button", { name: "Create event" }));
      expect(await within(dialog).findByRole("alert")).toHaveTextContent("Could not save event");
      expect(review).toBeInTheDocument();
      expect(remove).not.toHaveBeenCalled();
      fireEvent.click(within(dialog).getByRole("button", { name: "Create event" }));
      const week = await screen.findByRole("region", { name: "Calendar week" });
      expect(await within(week).findByRole("button", { name: /^Budget review/ })).toBeInTheDocument();
      expect(await screen.findByRole("region", { name: "Budget review details" })).toBeInTheDocument();
      expect(remove).toHaveBeenCalledWith("welcome", expect.any(String), meeting);

      fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
      const returned = await screen.findByRole("complementary", { name: "Conversation context" });
      expect(within(returned).queryByRole("button", { name: "Added 1 suggestion to review" })).not.toBeInTheDocument();
      expect(within(returned).getByText("Another meeting")).toBeInTheDocument();
      fireEvent.click(within(returned).getByRole("button", { name: "View Budget review in schedule" }));
      expect(await screen.findByRole("region", { name: "Budget review details" })).toBeInTheDocument();
      expect(create).toHaveBeenCalledTimes(2);
    });

    it("narrows a chat answer's open times to the days and hours asked for, like Find Times", async () => {
      clearScheduleCache();
      await enableAi({ threadChat: true, draftAssist: true });
      vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([{ email: "calendar@example.com", connectedAt: "2026-09-01T00:00:00Z", status: "connected" }]);
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
      const rangeStart = new Date(Date.now() + hour).toISOString();
      const rangeEnd = new Date(Date.now() + 7 * 24 * hour).toISOString();
      vi.spyOn(mailClient, "threadChat").mockResolvedValue({
        answer: "Here are Thursday afternoons from your calendar.", analysis: { proposals: [], hiddenCount: 0 }, replyDraft: null, sources: [], searched: [],
        attachments: [],
        availability: { rangeStart, rangeEnd, durationMinutes: null, weekdays: [4], dayStart: "12:00", dayEnd: null },
      });
      const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
      const panel = screen.getByRole("complementary", { name: "Conversation context" });

      fireEvent.keyDown(window, { key: "q" });
      const input = await within(panel).findByRole("textbox", { name: "Ask About This Conversation" });
      fireEvent.change(input, { target: { value: "When am I free Thursday afternoon?" } });
      fireEvent.keyDown(input, { key: "Enter" });

      await waitFor(() => expect(find).toHaveBeenCalled());
      const windows = find.mock.calls[0][0].preferences.workingWindows;
      expect(windows.length).toBeGreaterThan(0);
      expect(windows.every((window) => window.weekday === 4 && window.start >= "12:00")).toBe(true);
      // The chat box adjusts these times, so the answer adds no second text field.
      expect(await within(panel).findByRole("button", { name: "Afternoons" })).toHaveAttribute("aria-pressed", "true");
      expect(within(panel).queryByRole("textbox", { name: "Adjust times" })).not.toBeInTheDocument();
    });

    it("shows open times from the calendar when a chat answer asks for them", async () => {
      clearScheduleCache();
      await enableAi({ threadChat: true });
      vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([{ email: "calendar@example.com", connectedAt: "2026-09-01T00:00:00Z", status: "connected" }]);
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
      const rangeStart = new Date(Date.now() + hour).toISOString();
      const rangeEnd = new Date(Date.now() + 5 * 24 * hour).toISOString();
      vi.spyOn(mailClient, "threadChat").mockResolvedValue({
        answer: "Here are open times from your calendar.", analysis: { proposals: [], hiddenCount: 0 }, replyDraft: null, sources: [], searched: [],
        attachments: [],
        availability: { rangeStart, rangeEnd, durationMinutes: 45, weekdays: [], dayStart: null, dayEnd: null },
      });
      const slot = { start: new Date(Date.now() + 20 * hour).toISOString(), end: new Date(Date.now() + 20.75 * hour).toISOString(), status: "verified" as const };
      const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [slot], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
      const panel = screen.getByRole("complementary", { name: "Conversation context" });

      fireEvent.keyDown(window, { key: "q" });
      const input = await within(panel).findByRole("textbox", { name: "Ask About This Conversation" });
      fireEvent.change(input, { target: { value: "When am I free next week?" } });
      fireEvent.keyDown(input, { key: "Enter" });

      const times = await within(panel).findByRole("group", { name: "Open times" });
      expect(within(times).getAllByRole("button")).toHaveLength(1);
      expect(find).toHaveBeenCalledWith(expect.objectContaining({ rangeStart, rangeEnd: searchedRange({ kind: "range", start: rangeStart, end: rangeEnd }).end, maxPerDay: SLOTS_PER_DAY, preferences: expect.objectContaining({ defaultDurationMinutes: 45 }) }));
    });
  });

  describe("task suggestions", () => {
    const taskProposal = {
      type: "task" as const, kind: "action" as const, title: "Try the command palette", notes: null,
      dueKind: "none" as const, dueValue: null, timeZone: null, repeatIntervalDays: null, confidence: 0.9,
      evidence: { sourceMessageId: "welcome-message", excerpt: "command palette" },
    };

    it("removes a suggestion once its task is added and lists the task under Tasks", async () => {
      await enableAi({ actionExtraction: true });
      vi.spyOn(mailClient, "analyzeThread").mockResolvedValue({ proposals: [taskProposal, { ...taskProposal, title: "Star a conversation" }], hiddenCount: 0 });
      const createTask = vi.spyOn(mailClient, "createTask");
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
      const panel = screen.getByRole("complementary", { name: "Conversation context" });
      fireEvent.click(await within(panel).findByRole("button", { name: "Get Suggestions" }));
      const card = (await within(panel).findByText("Try the command palette")).closest("article")!;

      fireEvent.click(within(card as HTMLElement).getByRole("button", { name: "Add Task…" }));
      const dialog = await screen.findByRole("dialog", { name: "Add Task" });
      fireEvent.click(within(dialog).getByRole("button", { name: "Add Task" }));

      await waitFor(() => expect(createTask).toHaveBeenCalledWith(expect.objectContaining({ title: "Try the command palette", threadId: "welcome" })));
      expect(await screen.findByText("Task added from suggestion")).toBeInTheDocument();
      // The handled card leaves Suggested; the others stay to be worked through.
      const suggestions = within(panel).getByRole("region", { name: "Suggestions" });
      await waitFor(() => expect(within(suggestions).queryByText("Try the command palette")).not.toBeInTheDocument());
      expect(within(suggestions).getByText("Star a conversation")).toBeInTheDocument();
      const tasks = await within(panel).findByRole("region", { name: "Conversation tasks" });
      expect(within(tasks).getByText("Try the command palette")).toBeInTheDocument();
    });

    it("drops discarded and added suggestions from the saved copy, matching the original after an edit", async () => {
      await enableAi({ actionExtraction: true });
      const discardMe = { ...taskProposal, title: "Star a conversation" };
      vi.spyOn(mailClient, "analyzeThread").mockResolvedValue({ proposals: [taskProposal, discardMe], hiddenCount: 0 });
      const remove = vi.spyOn(mailClient, "removeThreadSuggestion").mockResolvedValue(true);
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
      const panel = screen.getByRole("complementary", { name: "Conversation context" });
      const revision = (await mailClient.getThread("welcome")).thread.lastMessageAt;
      fireEvent.click(await within(panel).findByRole("button", { name: "Get Suggestions" }));

      const discardCard = (await within(panel).findByText("Star a conversation")).closest("article") as HTMLElement;
      const suggestions = within(panel).getByRole("region", { name: "Suggestions" });
      fireEvent.click(within(discardCard).getByRole("button", { name: "More actions" }));
      fireEvent.click(within(discardCard).getByRole("menuitem", { name: "Dismiss" }));
      await waitFor(() => expect(remove).toHaveBeenCalledWith("welcome", revision, discardMe));

      // Edit first, then add: the saved copy still holds the provider's original wording.
      const card = within(suggestions).getByText("Try the command palette").closest("article") as HTMLElement;
      fireEvent.click(within(card).getByRole("button", { name: "More actions" }));
      fireEvent.click(within(card).getByRole("menuitem", { name: "Edit" }));
      const editor = await screen.findByRole("dialog", { name: "Edit Task Proposal" });
      fireEvent.change(within(editor).getByLabelText("Task"), { target: { value: "Open the palette with Cmd+K" } });
      fireEvent.click(within(editor).getByRole("button", { name: "Save Proposal" }));
      const edited = (await within(suggestions).findByText("Open the palette with Cmd+K")).closest("article") as HTMLElement;
      fireEvent.click(within(edited).getByRole("button", { name: "Add Task…" }));
      fireEvent.click(within(await screen.findByRole("dialog", { name: "Add Task" })).getByRole("button", { name: "Add Task" }));

      await waitFor(() => expect(remove).toHaveBeenLastCalledWith("welcome", revision, taskProposal));
      expect(remove).toHaveBeenCalledTimes(2);
    });
  });

  describe("thread chat", () => {
    const chatProposal = {
      type: "task" as const, kind: "action" as const, title: "Try the command palette", notes: null,
      dueKind: "none" as const, dueValue: null, timeZone: null, repeatIntervalDays: null, confidence: 0.9,
      evidence: { sourceMessageId: "welcome-message", excerpt: "command palette" },
    };

    it("opens with q, keeps typed letters out of shortcuts, and returns to read mode on Escape", async () => {
      await enableAi({ threadChat: true });
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
      const panel = screen.getByRole("complementary", { name: "Conversation context" });
      expect(within(panel).queryByRole("textbox")).not.toBeInTheDocument();

      fireEvent.keyDown(window, { key: "q" });
      const input = await within(panel).findByRole("textbox", { name: "Ask About This Conversation" });
      await waitFor(() => expect(input).toHaveFocus());
      fireEvent.keyDown(input, { key: "j" });
      fireEvent.keyDown(input, { key: "e" });
      expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();

      fireEvent.keyDown(input, { key: "Escape" });
      expect(within(panel).queryByRole("textbox")).not.toBeInTheDocument();
      fireEvent.keyDown(window, { key: "j" });
      expect(await screen.findByRole("heading", { name: "Phase 1: read and triage" })).toBeInTheDocument();
    });

    it("sends the question with earlier turns, files its tasks under Suggested, and opens a drafted reply for review", async () => {
      await enableAi({ threadChat: true, actionExtraction: true });
      const threadChat = vi.spyOn(mailClient, "threadChat")
        .mockResolvedValueOnce({ answer: "It introduces the shortcuts.", analysis: { proposals: [chatProposal], hiddenCount: 0 }, replyDraft: null, sources: [], searched: [], attachments: [], availability: null })
        .mockResolvedValueOnce({ answer: "Here is a reply.", analysis: { proposals: [], hiddenCount: 0 }, replyDraft: "Thanks for the tour!", sources: [], searched: [], attachments: [], availability: null });
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
      const panel = screen.getByRole("complementary", { name: "Conversation context" });

      fireEvent.keyDown(window, { key: "q" });
      const input = await within(panel).findByRole("textbox", { name: "Ask About This Conversation" });
      fireEvent.change(input, { target: { value: "What is this about?" } });
      fireEvent.click(within(panel).getByRole("checkbox", { name: "Search other mail" }));
      fireEvent.keyDown(input, { key: "Enter" });

      expect(await within(panel).findByText("It introduces the shortcuts.")).toBeInTheDocument();
      expect(threadChat).toHaveBeenLastCalledWith(expect.objectContaining({
        threadId: "welcome", question: "What is this about?", history: [], searchMailbox: true, searchCurrentAccountOnly: true, includeProposals: true,
      }), "openai", expect.any(String), null);
      const suggestions = within(panel).getByRole("region", { name: "Suggestions" });
      expect(within(suggestions).getByText("Try the command palette")).toBeInTheDocument();
      expect(within(suggestions).getByRole("button", { name: "Get Suggestions" })).toBeInTheDocument();

      fireEvent.change(input, { target: { value: "Draft a reply" } });
      fireEvent.keyDown(input, { key: "Enter" });
      expect(await within(panel).findByText("Thanks for the tour!")).toBeInTheDocument();
      expect(threadChat).toHaveBeenLastCalledWith(expect.objectContaining({
        searchMailbox: false,
        history: [{ role: "user", content: "What is this about?" }, { role: "assistant", content: "It introduces the shortcuts." }],
      }), "openai", expect.any(String), null);

      fireEvent.click(within(panel).getByRole("button", { name: "Use as Reply" }));
      const editor = await screen.findByRole("textbox", { name: "Message Body" });
      await waitFor(() => expect(editor).toHaveTextContent("Thanks for the tour!"));
    });

    it("leaves proposals out of the request when Suggestions is off and offers the question again after a failure", async () => {
      await enableAi({ threadChat: true });
      const threadChat = vi.spyOn(mailClient, "threadChat")
        .mockRejectedValueOnce(new Error("error sending request for url"))
        .mockResolvedValueOnce({ answer: "Answered.", analysis: { proposals: [], hiddenCount: 0 }, replyDraft: null, sources: [], searched: [], attachments: [], availability: null });
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
      const panel = screen.getByRole("complementary", { name: "Conversation context" });

      fireEvent.keyDown(window, { key: "q" });
      const input = await within(panel).findByRole("textbox", { name: "Ask About This Conversation" });
      fireEvent.change(input, { target: { value: "Anything due?" } });
      fireEvent.keyDown(input, { key: "Enter" });

      expect(await within(panel).findByText("Couldn't reach the AI provider. Check your connection and try again.")).toBeInTheDocument();
      expect(threadChat).toHaveBeenLastCalledWith(expect.objectContaining({ includeProposals: false }), "openai", expect.any(String), null);
      expect(within(panel).queryByText("Anything due?")).not.toBeInTheDocument();
      fireEvent.click(within(panel).getByRole("button", { name: "Try Again" }));
      expect(await within(panel).findByText("Answered.")).toBeInTheDocument();
      expect(threadChat).toHaveBeenLastCalledWith(expect.objectContaining({ question: "Anything due?", history: [] }), "openai", expect.any(String), null);
    });
    it("shares an attachment chosen with @ and keeps it shared for follow-up questions", async () => {
      await enableAi({ threadChat: true });
      const threadChat = vi.spyOn(mailClient, "threadChat").mockResolvedValue({
        answer: "It lists the shortcuts.", analysis: { proposals: [], hiddenCount: 0 }, replyDraft: null, sources: [], searched: [],
        attachments: [{ messageId: "welcome-message", attachmentId: "demo-guide", filename: "threestrands-shortcuts.txt", truncated: false }],
        availability: null,
      });
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
      const panel = screen.getByRole("complementary", { name: "Conversation context" });

      fireEvent.keyDown(window, { key: "q" });
      const input = await within(panel).findByRole("textbox", { name: "Ask About This Conversation" });
      fireEvent.change(input, { target: { value: "Summarize @short" } });
      fireEvent.click(within(within(panel).getByRole("listbox", { name: "Attachments" })).getByRole("option", { name: /threestrands-shortcuts\.txt/ }));
      fireEvent.keyDown(input, { key: "Enter" });

      expect(await within(panel).findByText("It lists the shortcuts.")).toBeInTheDocument();
      expect(within(panel).getByText("Shared threestrands-shortcuts.txt")).toBeInTheDocument();
      expect(threadChat).toHaveBeenLastCalledWith(expect.objectContaining({
        question: "Summarize @threestrands-shortcuts.txt",
        attachments: [{ messageId: "welcome-message", attachmentId: "demo-guide" }],
      }), "openai", expect.any(String), null);

      fireEvent.change(input, { target: { value: "Which one archives?" } });
      fireEvent.keyDown(input, { key: "Enter" });
      await waitFor(() => expect(threadChat).toHaveBeenCalledTimes(2));
      expect(threadChat).toHaveBeenLastCalledWith(expect.objectContaining({
        question: "Which one archives?",
        attachments: [{ messageId: "welcome-message", attachmentId: "demo-guide" }],
      }), "openai", expect.any(String), null);
    });

  });

  describe("proactive suggestions", () => {
    const dwell = proactiveDwellMs(2);

    afterEach(() => { vi.useRealTimers(); });

    it("prepares the brief once after the reader stays on a qualifying conversation", async () => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
      await enableAi({ summarize: true, actionExtraction: true, proactiveBriefs: true });
      const briefThread = vi.spyOn(mailClient, "briefThread").mockResolvedValue(briefResult);
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });

      // The welcome message offers unsubscribe, so it is treated as a mailing list.
      await vi.advanceTimersByTimeAsync(dwell + 1_000);
      expect(briefThread).not.toHaveBeenCalled();

      fireEvent.keyDown(window, { key: "j" });
      await screen.findByRole("heading", { name: "Phase 1: read and triage" });
      await vi.advanceTimersByTimeAsync(dwell - 1_000);
      expect(briefThread).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1_500);
      await waitFor(() => expect(briefThread).toHaveBeenCalledTimes(1));
      expect(briefThread.mock.calls[0][0]).toBe("roadmap");
      expect(await within(screen.getByRole("complementary", { name: "Conversation context" })).findByText("Welcome to the app.")).toBeInTheDocument();

      await vi.advanceTimersByTimeAsync(dwell * 3);
      expect(briefThread).toHaveBeenCalledTimes(1);
    });

  });

  it("keeps a failed brief retryable in the panel", async () => {
    await enableAi({ summarize: true, actionExtraction: true });
    const briefThread = vi.spyOn(mailClient, "briefThread")
      .mockRejectedValueOnce(new Error("The AI provider returned malformed thread brief JSON"))
      .mockResolvedValueOnce(briefResult);
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    const panel = screen.getByRole("complementary", { name: "Conversation context" });

    fireEvent.click(await within(panel).findByRole("button", { name: "Get Brief" }));
    expect(await within(panel).findByRole("alert")).toHaveTextContent("The AI's response couldn't be read.");
    fireEvent.click(within(panel).getByRole("button", { name: "Try Again" }));

    expect(await within(panel).findByText("Welcome to the app.")).toBeInTheDocument();
    expect(briefThread).toHaveBeenCalledTimes(2);
  });

  it.each([false,true])("wires a brief's offered alternatives to calendar checks and a reply without a meeting proposal (retry: %s)", async (retry) => {
    localStorage.removeItem("threestrands.demoCorrespondence");
    await enableAi({ summarize: true, actionExtraction: true });
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([{ email: "calendar@example.com", connectedAt: "2026-09-18T00:00:00Z", status: "connected" }]);
    const times = [{sourceText:"Tuesday at 7 PM for one hour",localStart:"2099-11-03T19:00",durationMinutes:60,timeZone:null}];
    const brief = vi.spyOn(mailClient, "briefThread").mockResolvedValue({ ...briefResult, offeredTimes: {sourceMessageId:"welcome-message",times} });
    if (retry) brief.mockResolvedValueOnce({...briefResult,offeredTimes:null,offeredTimesError:"Could not verify proposed meeting times."});
    const check = vi.spyOn(mailClient, "checkProposedTimes").mockResolvedValue([{start:"2099-11-04T00:00:00Z",end:"2099-11-04T01:00:00Z",issue:null,outsideWorkingHours:true,check:{status:"free",conflicts:[],checkedCalendarCount:1,totalCalendarCount:1,uncheckedCalendars:[],errors:[]}}]);
    const findTimes = vi.spyOn(mailClient,"findTimes");
    try {
      render(<App />);
      await screen.findByRole("heading", {name:"Welcome to ThreeStrands"});
      const panel = screen.getByRole("complementary", {name:"Conversation context"});
      fireEvent.click(await within(panel).findByRole("button", {name:"Get Brief"}));
      if (retry) {
        expect(await within(panel).findByRole("alert")).toHaveTextContent("Could not verify proposed meeting times.");
        expect(within(panel).getByText("Welcome to the app.")).toBeInTheDocument();
        expect(check).not.toHaveBeenCalled();
        fireEvent.click(within(panel).getByRole("button",{name:"Find Times"}));
      }
      const offered = await within(panel).findByRole("region", {name:"Proposed times"});
      // Slots stay disabled until the calendar check returns.
      await waitFor(() => expect(within(offered).getByRole("checkbox",{name:/^Include 1\./})).toBeEnabled());
      fireEvent.click(within(offered).getByRole("checkbox",{name:/^Include 1\./}));
      await waitFor(() => expect(within(offered).getByRole("button", {name:"Draft Reply With Selected Times"})).toBeEnabled());
      fireEvent.click(within(offered).getByRole("button", {name:"Draft Reply With Selected Times"}));
      const composer = await screen.findByRole("dialog", {name:"Reply Message"});
      await waitFor(() => expect(within(composer).getByRole("textbox", {name:"Message Body"})).toHaveTextContent("Here are some times that work for me:"));
      expect(check).toHaveBeenCalledTimes(2);
      expect(findTimes).not.toHaveBeenCalled();
    } finally { localStorage.removeItem("threestrands.demoCorrespondence"); }
  });

  it("offers a brief's meeting range in a reply's Find Times without asking the provider again", async () => {
    localStorage.removeItem("threestrands.demoCorrespondence");
    clearScheduleCache();
    await enableAi({ summarize: true, actionExtraction: true, draftAssist: true });
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
      { email: "calendar@example.com", connectedAt: "2026-09-18T00:00:00Z", status: "connected" },
    ]);
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const searchRangeStart = new Date(Date.now() + 4 * 86_400_000).toISOString();
    const searchRangeEnd = new Date(Date.now() + 9 * 86_400_000).toISOString();
    const meeting: MeetingProposal = {
      type: "meeting", intent: "schedule", title: "Walkthrough", participants: [], location: null, rawTimeLanguage: "early next week",
      normalizedStart: null, normalizedEnd: null, searchRangeStart, searchRangeEnd, durationMinutes: 45, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "welcome-message", excerpt: "early next week" },
    };
    vi.spyOn(mailClient, "briefThread").mockResolvedValue({ ...briefResult, analysis: { proposals: [meeting], hiddenCount: 0 } });
    const findTimes = vi.spyOn(mailClient, "findTimes");
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    try {
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
      const panel = screen.getByRole("complementary", { name: "Conversation context" });
      fireEvent.click(await within(panel).findByRole("button", { name: "Get Brief" }));
      expect(await within(panel).findByText("Walkthrough")).toBeInTheDocument();

      fireEvent.click(screen.getByRole("button", { name: "Reply" }));
      await screen.findByRole("dialog", { name: "Reply Message" });
      const availability = await within(panel).findByRole("region", { name: "Availability" });
      find.mockClear();
      fireEvent.click(within(availability).getByRole("button", { name: "Find Times" }));

      expect(await within(availability).findByText("From the suggested meeting: “early next week”.")).toBeInTheDocument();
      await waitFor(() => expect(find).toHaveBeenCalledWith(expect.objectContaining({
        rangeStart: searchRangeStart, rangeEnd: searchedRange({ kind: "range", start: searchRangeStart, end: searchRangeEnd }).end, preferences: expect.objectContaining({ defaultDurationMinutes: 45 }),
      })));
      expect(findTimes).not.toHaveBeenCalled();
    } finally {
      localStorage.removeItem("threestrands.demoCorrespondence");
    }
  });

  it("reads the conversation for Find Times in a reply's panel when Draft Assist is on", async () => {
    localStorage.removeItem("threestrands.demoCorrespondence");
    clearScheduleCache();
    await enableAi({ draftAssist: true });
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
      { email: "calendar@example.com", connectedAt: "2026-09-18T00:00:00Z", status: "connected" },
    ]);
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const rangeStart = new Date(Date.now() + 3 * 86_400_000).toISOString();
    const rangeEnd = new Date(Date.now() + 10 * 86_400_000).toISOString();
    const findTimes = vi.spyOn(mailClient, "findTimes").mockResolvedValue({
      rangeStart, rangeEnd, durationMinutes: 45, weekdays: [], dayStart: null, dayEnd: null, reason: "The welcome note suggests a call next week.",
    });
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    try {
      render(<App />);
      await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
      const panel = screen.getByRole("complementary", { name: "Conversation context" });
      fireEvent.click(screen.getByRole("button", { name: "Reply" }));
      await screen.findByRole("dialog", { name: "Reply Message" });
      const availability = await within(panel).findByRole("region", { name: "Availability" });
      fireEvent.click(within(availability).getByRole("button", { name: "Find Times" }));

      expect(await within(availability).findByText("The welcome note suggests a call next week.")).toBeInTheDocument();
      expect(findTimes).toHaveBeenCalledWith(
        expect.objectContaining({ sourceMessageId: expect.any(String), instruction: null, current: null }),
        // The reply's draft owns the request, so closing it cancels the read.
        "openai", expect.any(String), null, expect.any(String),
      );
      await waitFor(() => expect(find).toHaveBeenCalledWith(expect.objectContaining({
        rangeStart, rangeEnd: searchedRange({ kind: "range", start: rangeStart, end: rangeEnd }).end, preferences: expect.objectContaining({ defaultDurationMinutes: 45 }),
      })));
      expect(within(availability).getByRole("textbox", { name: "Adjust times" })).toBeInTheDocument();
    } finally {
      localStorage.removeItem("threestrands.demoCorrespondence");
    }
  });
});

it("opens archived contact timeline email in All Mail and keeps it selected after refresh", async () => {
  localStorage.removeItem("threestrands.settings.selectedMailboxByAccount");
  await mailClient.mutateThread({ kind: "archive", threadId: "roadmap", value: true });
  const contact: ContactProfile = {
    id: "contact:team@example.com", displayName: "Product Team", role: null, company: null,
    location: null, bio: null, notes: null, links: [], photoData: null, favorite: false,
    addresses: ["team@example.com"], sentCount: 1, receivedCount: 1, lastInteractedAt: null, birthday: null, keepInTouch: { intervalDays: null, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null }, keepInTouchDueAt: null,
  };
  const timelineItem: ContactTimelineItem = {
    threadId: "roadmap", accountId: "demo@example.com", contactEmail: "team@example.com", subject: "Phase 1: read and triage",
    snippet: "The first vertical slice includes local search and optimistic actions.",
    sentAt: "2026-03-05T14:15:00Z", labels: [],
  };
  vi.spyOn(mailClient, "listContactProfiles").mockResolvedValue([contact]);
  vi.spyOn(mailClient, "getContactProfile").mockResolvedValue(contact);
  vi.spyOn(mailClient, "contactTimeline").mockResolvedValue([timelineItem]);
  const listAllMail = mailClient.listAllMailPage.bind(mailClient);
  vi.spyOn(mailClient, "listAllMailPage").mockImplementation(async (accountId, offset, limit) => {
    const page = await listAllMail(accountId, offset, limit);
    return { ...page, threads: page.threads.filter((thread) => thread.id !== "roadmap") };
  });

  try {
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    fireEvent.click(screen.getByRole("button", { name: "Contacts (5)" }));
    await screen.findByDisplayValue("Product Team");
    fireEvent.click(screen.getByRole("button", { name: /Phase 1: read and triage/ }));

    expect(await screen.findByRole("listbox", { name: "All Mail" })).toBeInTheDocument();
    expect(await screen.findByRole("heading", { name: "Phase 1: read and triage" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Refresh Mail" }));

    expect(await screen.findByRole("heading", { name: "Phase 1: read and triage" })).toBeInTheDocument();
    expect(screen.getByRole("listbox", { name: "All Mail" })).toBeInTheDocument();
  } finally {
    await mailClient.mutateThread({ kind: "archive", threadId: "roadmap", value: false });
    localStorage.removeItem("threestrands.settings.selectedMailboxByAccount");
  }
});

it("formats today's mail with the time of day and older mail with the date", () => {
  const now = new Date(2026, 8, 14, 18, 0);
  const today = new Date(2026, 8, 14, 9, 5);
  const older = new Date(2026, 8, 13, 23, 55);

  expect(formatMailTimestamp(today.toISOString(), now)).toBe(new Intl.DateTimeFormat(undefined, {
    hour: "numeric",
    minute: "2-digit",
  }).format(today));
  expect(formatMailTimestamp(older.toISOString(), now)).toBe(new Intl.DateTimeFormat(undefined, {
    month: "short",
    day: "2-digit",
  }).format(older));
});

it("refreshes the open conversation when its inbox row receives a sent reply", async () => {
  const originalList = mailClient.listThreadsPage.bind(mailClient);
  const originalGetThread = mailClient.getThread.bind(mailClient);
  const originalListAccounts = mailClient.listAccounts.bind(mailClient);
  const syncStatus = await mailClient.syncStatus();
  let replyDelivered = false;

  vi.spyOn(mailClient, "sync").mockImplementation(async () => {
    replyDelivered = true;
    return syncStatus;
  });
  vi.spyOn(mailClient, "listAccounts").mockImplementation(async () =>
    (await originalListAccounts()).map((account) => account.email === "demo@example.com"
      ? { ...account, displayName: "Sam Rivera" }
      : account),
  );
  vi.spyOn(mailClient, "listThreadsPage").mockImplementation(async (...args) => {
    const page = await originalList(...args);
    if (!replyDelivered) return page;
    return {
      ...page,
      threads: page.threads.map((thread) => thread.id === "welcome" ? {
        ...thread,
        snippet: "Sent reply body",
        lastMessageAt: "2026-03-05T17:30:00Z",
      } : thread),
    };
  });
  vi.spyOn(mailClient, "getThread").mockImplementation(async (id) => {
    const detail = await originalGetThread(id);
    if (!replyDelivered || id !== "welcome") return detail;
    return {
      ...detail,
      thread: {
        ...detail.thread,
        snippet: "Sent reply body",
        lastMessageAt: "2026-03-05T17:30:00Z",
      },
      messages: [...detail.messages, {
        id: "sent-reply",
        threadId: "welcome",
        sender: "<demo@example.com>",
        recipients: ["hello@threestrands.local"],
        sentAt: "2026-03-05T17:30:00Z",
        bodyHtml: "<p>Sent reply body</p>",
        bodyText: "Sent reply body",
        unread: false,
        unsubscribe: null,
        attachments: [],
      }],
    };
  });

  render(<App />);
  await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
  fireEvent.click(screen.getByRole("button", { name: "Refresh Mail" }));

  await waitFor(() => {
    const bodies = screen.getAllByTestId("message-body") as HTMLIFrameElement[];
    expect(bodies.some((body) => body.srcdoc.includes("Sent reply body"))).toBe(true);
  });
  expect(screen.getByText("Sam Rivera", { selector: ".address-name" })).toBeInTheDocument();
});

it("keeps an unsaved reply mounted when a refresh changes its conversation placement", async () => {
  localStorage.removeItem("threestrands.demoCorrespondence");
  const originalList = mailClient.listThreadsPage.bind(mailClient);
  const originalGetThread = mailClient.getThread.bind(mailClient);
  const syncStatus = await mailClient.syncStatus();
  let refreshed = false;

  vi.spyOn(mailClient, "sync").mockImplementation(async () => {
    refreshed = true;
    return syncStatus;
  });
  vi.spyOn(mailClient, "listThreadsPage").mockImplementation(async (...args) => {
    const page = await originalList(...args);
    if (!refreshed) return page;
    return {
      ...page,
      threads: page.threads.map((thread) => thread.id === "welcome" ? {
        ...thread,
        snippet: "Conversation refreshed",
        lastMessageAt: "2026-03-05T18:00:00Z",
      } : thread),
    };
  });
  vi.spyOn(mailClient, "getThread").mockImplementation(async (id) => {
    const detail = await originalGetThread(id);
    if (!refreshed || id !== "welcome") return detail;
    return {
      ...detail,
      thread: {
        ...detail.thread,
        snippet: "Conversation refreshed",
        lastMessageAt: "2026-03-05T18:00:00Z",
      },
      // A cache reconciliation can replace the source-message rows while the
      // open local draft remains valid. That may change where the reply is
      // displayed, but must never recreate its browser-owned editor DOM.
      messages: detail.messages.map((message) => ({
        ...message,
        id: `refreshed-${message.id}`,
      })),
    };
  });

  try {
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));

    const editor = await screen.findByRole("textbox", { name: "Message Body" });
    editor.insertAdjacentHTML("afterbegin", "<p>Do not lose this long reply.</p>");
    fireEvent.input(editor);

    fireEvent.click(screen.getByRole("button", { name: "Refresh Mail" }));

    await waitFor(() => expect(screen.queryByRole("heading", { name: "Welcome to ThreeStrands" })).not.toBeInTheDocument());
    const refreshedEditor = screen.getByRole("textbox", { name: "Message Body" });
    expect(refreshedEditor).toBe(editor);
    expect(refreshedEditor).toHaveTextContent("Do not lose this long reply.");
  } finally {
    localStorage.removeItem("threestrands.demoCorrespondence");
  }
});

it("reloads the local inbox after a refresh even when one account sync fails", async () => {
  const originalList = mailClient.listThreadsPage.bind(mailClient);
  const originalStatus = mailClient.syncStatus.bind(mailClient);
  let listCalls = 0;

  vi.spyOn(mailClient, "listThreadsPage").mockImplementation(async (...args) => {
    listCalls += 1;
    return originalList(...args);
  });
  vi.spyOn(mailClient, "sync").mockRejectedValue(new Error("second@example.com failed"));
  vi.spyOn(mailClient, "syncStatus").mockImplementation(originalStatus);

  render(<App />);
  await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
  const callsBeforeRefresh = listCalls;

    fireEvent.click(screen.getByRole("button", { name: "Refresh Mail" }));

  await waitFor(() => expect(listCalls).toBeGreaterThan(callsBeforeRefresh));
});

it("opens the selected plain IMAP account’s folders from Mail Accounts", async () => {
  const originalAccounts = mailClient.listAccounts.bind(mailClient);
  vi.spyOn(mailClient, "listAccounts").mockImplementation(async () =>
    (await originalAccounts()).map((account) => ({
      ...account, provider: "imap" as const, labelModel: "imapNoUserLabels" as const,
    })),
  );
  vi.spyOn(mailClient, "listLabels").mockImplementation(async (accountId) =>
    accountId === "demo@example.com" ? [{ id: "folder:Planning", name: "Planning", kind: "folder" }] : [],
  );
  render(<App />);
  await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
  fireEvent.click(screen.getByRole("button", { name: "Settings (Ctrl+,)" }));
  const settings = await screen.findByRole("dialog", { name: "Settings" });
  fireEvent.click(within(settings).getByRole("button", { name: "Mail Accounts" }));
  const openFolders = await within(settings).findByRole("button", { name: "Manage Folders…" });
  openFolders.focus();
  fireEvent.click(openFolders);
  const dialog = await screen.findByRole("dialog", { name: "Manage Folders" });
  expect(await within(dialog).findByRole("option", { name: "Planning" })).toBeInTheDocument();
  fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
  expect(await screen.findByRole("dialog", { name: "Settings" })).toBeInTheDocument();
  expect(openFolders).toHaveFocus();
});

it("reloads the inbox after reconnecting an imported account", async () => {
  const originalAccounts = mailClient.listAccounts.bind(mailClient);
  const originalList = mailClient.listThreadsPage.bind(mailClient);
  let needsReconnect = true;
  let listCalls = 0;

  vi.spyOn(mailClient, "listAccounts").mockImplementation(async () =>
    (await originalAccounts()).map((account) => ({
      ...account,
      status: needsReconnect ? "needs_reauth" as const : "connected" as const,
    })),
  );
  vi.spyOn(mailClient, "reconnectAccount").mockImplementation(async (email) => {
    needsReconnect = false;
    return (await originalAccounts()).find((account) => account.email === email)!;
  });
  vi.spyOn(mailClient, "listThreadsPage").mockImplementation(async (...args) => {
    listCalls += 1;
    return originalList(...args);
  });

  render(<App />);
  await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
  expect((await screen.findByRole("radio", { name: /demo@example\.com.*Needs reconnect/ })).querySelector(".account-reconnect-badge")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Settings (Ctrl+,)" }));
  const dialog = await screen.findByRole("dialog", { name: "Settings" });
  fireEvent.click(within(dialog).getByRole("button", { name: "Mail Accounts" }));
  const callsBeforeReconnect = listCalls;

  fireEvent.click(await within(dialog).findByRole("button", { name: "Reconnect" }));

  await waitFor(() => expect(mailClient.reconnectAccount).toHaveBeenCalled());
  await waitFor(() => expect(listCalls).toBeGreaterThan(callsBeforeReconnect));
  await waitFor(() => expect(within(dialog).queryByText("Needs reconnect")).not.toBeInTheDocument());
  expect(within(dialog).queryByRole("button", { name: "Reconnect" })).not.toBeInTheDocument();
  expect(screen.queryByRole("radio", { name: /Needs reconnect/ })).not.toBeInTheDocument();
});

it("reloads the inbox and reports the error when reconnecting an account fails", async () => {
  const originalAccounts = mailClient.listAccounts.bind(mailClient);
  const originalList = mailClient.listThreadsPage.bind(mailClient);
  let listCalls = 0;

  vi.spyOn(mailClient, "listAccounts").mockImplementation(async () =>
    (await originalAccounts()).map((account) => ({ ...account, status: "needs_reauth" as const })),
  );
  vi.spyOn(mailClient, "reconnectAccount").mockRejectedValue(new Error("Google sign-in was cancelled"));
  vi.spyOn(mailClient, "listThreadsPage").mockImplementation(async (...args) => {
    listCalls += 1;
    return originalList(...args);
  });

  render(<App />);
  await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
  fireEvent.click(screen.getByRole("button", { name: "Settings (Ctrl+,)" }));
  const dialog = await screen.findByRole("dialog", { name: "Settings" });
  fireEvent.click(within(dialog).getByRole("button", { name: "Mail Accounts" }));
  const callsBeforeReconnect = listCalls;

  fireEvent.click(await within(dialog).findByRole("button", { name: "Reconnect" }));

  expect(await within(dialog).findByText("Google sign-in was cancelled")).toBeInTheDocument();
  await waitFor(() => expect(listCalls).toBeGreaterThan(callsBeforeReconnect));
});

it("shows a queued reply immediately and replaces it with the provider copy", async () => {
  const detail = await mailClient.getThread("welcome");
  const source = detail.messages.at(-1)!;
  const queued: OutboxItem = {
    id: "queued-reply",
    state: "undo_pending",
    deadline: Date.now() + 10_000,
    error: null,
    draft: {
      id: "reply-draft",
      revision: 2,
      account: "demo@example.com",
      mode: "reply",
      sourceId: source.id,
      threadId: detail.thread.providerThreadId,
      replyId: "source@example.com",
      references: [],
      to: '"Doe, Jane" <jane@example.com>, brian@example.com',
      cc: "team@example.com",
      bcc: "",
      subject: detail.thread.subject,
      body: "Immediate reply",
      bodyHtml: "<p>Immediate reply</p>",
      attachments: [{
        id: "inline-1",
        name: "image.png",
        mime: "image/png",
        size: 4,
        ready: true,
        messageId: null,
        providerId: null,
        inline: true,
        contentId: "inline-1@threestrands.local",
      }],
      updatedAt: Date.now(),
    },
  };

  const optimistic = messagesWithQueuedReplies(detail, [queued]);
  expect(optimistic).toHaveLength(detail.messages.length + 1);
  expect(optimistic.at(-1)).toMatchObject({
    id: "outbox-queued-reply",
    bodyText: "Immediate reply",
    recipients: ['"Doe, Jane" <jane@example.com>', "brian@example.com", "team@example.com"],
    attachments: [{
      id: "inline-1",
      filename: "image.png",
      mimeType: "image/png",
      inline: true,
      contentId: "inline-1@threestrands.local",
    }],
  });

  const followUp: OutboxItem = {
    ...queued, id: "follow-up", draft: { ...queued.draft, id: "follow-up-draft", sourceId: "outbox-queued-reply" },
  };
  expect(messagesWithQueuedReplies(detail, [{ ...queued, state: "sent" }, followUp]).map((m) => m.id))
    .toContain("outbox-follow-up");
  expect(messagesWithQueuedReplies(detail, [{ ...followUp, draft: { ...followUp.draft, account: "other@example.com" } }]))
    .toEqual(detail.messages);

  const providerDetail = {
    ...detail,
    messages: [...detail.messages, {
      ...optimistic.at(-1)!,
      id: "gmail-sent-reply",
      sentAt: new Date().toISOString(),
    }],
  };
  expect(messagesWithQueuedReplies(providerDetail, [{ ...queued, state: "sent", providerId: "gmail-sent-reply" }]))
    .toHaveLength(providerDetail.messages.length);
  expect(messagesWithQueuedReplies(detail, [{ ...queued, state: "canceled" }]))
    .toHaveLength(detail.messages.length);
});

it("shows a queued forward in its source conversation until the provider copy arrives", async () => {
  const detail = await mailClient.getThread("welcome");
  const source = detail.messages.at(-1)!;
  const queued: OutboxItem = {
    id: "queued-forward",
    state: "undo_pending",
    deadline: Date.now() + 10_000,
    error: null,
    draft: {
      id: "forward-draft",
      revision: 1,
      account: "demo@example.com",
      mode: "forward",
      sourceId: source.id,
      threadId: detail.thread.providerThreadId,
      replyId: "source@example.com",
      references: ["source@example.com"],
      to: "colleague@example.com, Me Elsewhere <me@example.org>, ",
      cc: "",
      bcc: "",
      subject: `Fwd: ${detail.thread.subject}`,
      body: "Passing this along",
      bodyHtml: "<p>Passing this along</p>",
      attachments: [],
      updatedAt: Date.now(),
    },
  };

  const optimistic = messagesWithQueuedReplies(detail, [queued]);
  expect(optimistic).toHaveLength(detail.messages.length + 1);
  expect(optimistic.at(-1)).toMatchObject({
    id: "outbox-queued-forward",
    bodyText: "Passing this along",
    recipients: ["colleague@example.com", "Me Elsewhere <me@example.org>"],
  });

  const providerDetail = {
    ...detail,
    messages: [...detail.messages, { ...optimistic.at(-1)!, id: "gmail-sent-forward" }],
  };
  expect(messagesWithQueuedReplies(providerDetail, [{ ...queued, state: "sent", providerId: "gmail-sent-forward" }]))
    .toHaveLength(providerDetail.messages.length);

  // A source without a Message-ID forwards as a new conversation, so its copy stays out of this one.
  expect(messagesWithQueuedReplies(detail, [{ ...queued, draft: { ...queued.draft, replyId: null, threadId: null, references: [] } }]))
    .toHaveLength(detail.messages.length);
});

it("renders a reply in the open conversation as soon as Send queues it", async () => {
  localStorage.removeItem("threestrands.demoCorrespondence");
  try {
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));

    const editor = await screen.findByRole("textbox", { name: "Message Body" });
    editor.innerHTML = "<p>Visible without waiting for delivery</p>";
    fireEvent.input(editor);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Reply Message" })).not.toBeInTheDocument());
    await waitFor(() => {
      const bodies = screen.getAllByTestId("message-body") as HTMLIFrameElement[];
      expect(bodies.some((body) => body.srcdoc.includes("Visible without waiting for delivery"))).toBe(true);
    });
    expect(screen.getByRole("status")).toHaveTextContent("Sending in");
  } finally {
    localStorage.removeItem("threestrands.demoCorrespondence");
  }
});

it("sends and marks the open conversation done with Mod+Shift+Enter", async () => {
  localStorage.removeItem("threestrands.demoCorrespondence");
  const mutateThreads = vi.spyOn(mailClient, "mutateThreads").mockResolvedValue();
  try {
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });
    fireEvent.click(screen.getByRole("button", { name: "Reply" }));

    const editor = await screen.findByRole("textbox", { name: "Message Body" });
    editor.innerHTML = "<p>Send this and mark the conversation done</p>";
    fireEvent.input(editor);
    fireEvent.keyDown(editor, { key: "Enter", metaKey: true, shiftKey: true });

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Reply Message" })).not.toBeInTheDocument());
    await waitFor(() => expect(mutateThreads).toHaveBeenCalledWith([
      { kind: "archive", threadId: "welcome", value: true },
    ]));
  } finally {
    localStorage.removeItem("threestrands.demoCorrespondence");
  }
});
