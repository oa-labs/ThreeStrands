import { openUrl } from "./openExternal";
import { invoke } from "@tauri-apps/api/core";
import { invokeAi } from "./aiRequests";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { clearScheduleCache } from "./calendarScheduleCache";
import { mailClient } from "./data/client";
import { meetingProposalKey } from "./scheduling";
import { clearSchedulingSessions, ensureMeetingSession, readSchedulingSession, threadSessionKey } from "./schedulingSession";
import { AVAILABILITY_SECTION_ID } from "./RecipientSections";
import { briefScope, repeatsBriefLine, conversationPeople, meetingPlace, proposalDueText, ownNamesIn, participantName, participantsText, reminderTask, scheduleFollowUpTask, ThreadAssist, uncertaintyNote, type ThreadAssistProps } from "./ThreadAssist";
import type { ActionProposal, MeetingProposal, ThreadDetail } from "./domain";

vi.mock("./openExternal", () => ({ openUrl: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const detail: ThreadDetail = {
  thread: {
    id: "thread-1",
    providerThreadId: "provider-1",
    subject: "Website setup",
    snippet: "Please set up the website by Friday.",
    participants: ["client@example.com"],
    lastMessageAt: "2026-09-19T10:00:00Z",
    lastReceivedAt: "2026-09-19T10:00:00Z",
    unread: false,
    starred: false,
    archived: false,
    trashed: false,
    labels: ["INBOX"],
    accountId: "you@example.com",
    summary: null,
    summaryGeneratedAt: null,
    summaryRevision: null,
    hasAttachments: false,
  },
  messages: [{
    id: "message-1",
    threadId: "thread-1",
    sender: "client@example.com",
    recipients: ["you@example.com"],
    sentAt: "2026-09-19T10:00:00Z",
    bodyHtml: "<p>Please set up the website by Friday.</p>",
    bodyText: "Please set up the website by Friday.",
    unread: false,
    unsubscribe: null,
    attachments: [],
  }],
};

const firstMessage = detail.messages[0];
if (!firstMessage) throw new Error("expected a base message");

const summarized: ThreadDetail = {
  ...detail,
  thread: { ...detail.thread, summary: "- The client needs the website.\n- Due Friday.", summaryGeneratedAt: "2026-09-19T11:00:00Z" },
};

const taskProposal: ActionProposal = {
  type: "task",
  kind: "action",
  title: "Set up the website",
  notes: "Complete the requested setup.",
  dueKind: "date",
  dueValue: "2026-09-25",
  timeZone: "America/New_York",
  repeatIntervalDays: null,
  confidence: 0.86,
  evidence: { sourceMessageId: "message-1", excerpt: "Please set up the website by Friday." },
};

function props(overrides: Partial<Omit<ThreadAssistProps, "summary" | "suggestions" | "scheduling">> & {
  summary?: Partial<ThreadAssistProps["summary"]>;
  suggestions?: Partial<ThreadAssistProps["suggestions"]>;
  scheduling?: Partial<ThreadAssistProps["scheduling"]>;
} = {}): ThreadAssistProps {
  const { summary, suggestions, scheduling, ...rest } = overrides;
  return {
    detail,
    providerChosen: true,
    loading: false,
    error: null,
    onRun: vi.fn(),
    onOpenSettings: vi.fn(),
    ...rest,
    summary: { enabled: true, available: true, pending: false, ...summary },
    suggestions: {
      enabled: true,
      available: true,
      requested: false,
      proposals: [],
      hiddenCount: 0,
      onDiscard: vi.fn(),
      onReview: vi.fn(),
      ...suggestions,
    },
    scheduling: {
      calendarConnected: false,
      preferences: { timeZone: "America/New_York", workingWindows: [], defaultDurationMinutes: 30, slotIncrementMinutes: 30, driveTimeBufferMinutes: 0, minimumNoticeMinutes: 60, meetingBreakMinutes: 0, maxMeetingsPerDay: 0 },
      onAddToCalendar: vi.fn(),
      onReplyWithTimes: vi.fn(),
      onConfirmTime: vi.fn(),
      onOpenCalendarSettings: vi.fn(),
      ...scheduling,
    },
  };
}

describe("meetingPlace", () => {
  it("prefers the calendar copy's meeting link and keeps the place's own words", () => {
    expect(meetingPlace("Microsoft Teams", "https://meet.example.com/abc")).toEqual({ place: "Microsoft Teams", joinUrl: "https://meet.example.com/abc" });
    expect(meetingPlace("Room 4", null)).toEqual({ place: "Room 4", joinUrl: null });
    expect(meetingPlace("224 Fairoaks St.", null)).toEqual({ place: "224 Fairoaks St.", joinUrl: null });
    expect(meetingPlace(null, null)).toEqual({ place: "", joinUrl: null });
  });

  it("takes a web address written in the location as the link, without its trailing punctuation", () => {
    expect(meetingPlace("Video call: https://video.example.org/j/123.", null)).toEqual({ place: "Video call", joinUrl: "https://video.example.org/j/123" });
    expect(meetingPlace("https://video.example.org/j/123", undefined)).toEqual({ place: "", joinUrl: "https://video.example.org/j/123" });
  });

  it("never links anything but a web address", () => {
    expect(meetingPlace("Room 4", "javascript:alert(1)")).toEqual({ place: "Room 4", joinUrl: null });
    expect(meetingPlace("file:///etc/passwd", "ftp://files.example.com")).toEqual({ place: "file:///etc/passwd", joinUrl: null });
  });
});

describe("participantName", () => {
  it("reverses a directory-style name and leaves everything else as written", () => {
    expect(participantName("Dadeboe, Joshua")).toBe("Joshua Dadeboe");
    expect(participantName("Rivera, Ana María")).toBe("Ana María Rivera");
    expect(participantName("Joshua Dadeboe")).toBe("Joshua Dadeboe");
    expect(participantName("Smith, Jr.")).toBe("Smith, Jr.");
    expect(participantName("Acme, Inc")).toBe("Acme, Inc");
    expect(participantName("Van Dyke, Dick")).toBe("Van Dyke, Dick");
    expect(participantName("a, b, c")).toBe("a, b, c");
    expect(participantName("Finance team,")).toBe("Finance team,");
  });
});

describe("conversationPeople", () => {
  it("lists everyone else who wrote or received a message, once each and lowercased", () => {
    const messages = [
      { sender: "Chair <Chair@Example.org>", recipients: ["Jody <you@example.com>", "robert@example.org"], cc: ["Dana <dana@example.com>"] },
      { sender: "you@example.com", recipients: ["chair@example.org"], cc: [] },
    ];
    expect(conversationPeople(messages, ["YOU@example.com"])).toEqual(["chair@example.org", "dana@example.com", "robert@example.org"]);
    expect(conversationPeople([{ sender: "you@example.com", recipients: ["Undisclosed recipients:;"] }], ["you@example.com"])).toEqual([]);
  });
});

describe("proposalDueText", () => {
  it("reads a due day as task lists do, with the time when one was given", () => {
    const now = new Date();
    const tomorrow = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1, 11, 0);
    const day = `${tomorrow.getFullYear()}-${String(tomorrow.getMonth() + 1).padStart(2, "0")}-${String(tomorrow.getDate()).padStart(2, "0")}`;
    const time = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" }).format(tomorrow);
    expect(proposalDueText({ dueKind: "date", dueValue: day })).toBe("Tomorrow");
    expect(proposalDueText({ dueKind: "datetime", dueValue: tomorrow.toISOString() })).toBe(`Tomorrow, ${time}`);
    expect(proposalDueText({ dueKind: "date", dueValue: "2031-12-01" })).not.toContain("2031-12-01");
    expect(proposalDueText({ dueKind: "none", dueValue: null })).toBeNull();
    expect(proposalDueText({ dueKind: "datetime", dueValue: "not a time" })).toBeNull();
  });

  it("shows on a suggested task card", () => {
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [{ ...taskProposal, dueValue: "2031-12-01" }] } })} />);
    expect(screen.getByText(/^Complete the requested setup\. · Due /)).not.toHaveTextContent("2031-12-01");
  });
});

describe("repeatsBriefLine", () => {
  const lines = ["The client needs the website.", "To close: AP Group's employee sync is restored.", "Earlier: Roles kept vanishing."];
  it("matches a line ignoring prefix, case, spacing, and trailing punctuation", () => {
    expect(repeatsBriefLine("the  client needs the website", lines)).toBe(true);
    expect(repeatsBriefLine("AP Group's employee sync is restored and", lines)).toBe(false);
    expect(repeatsBriefLine("AP Group's employee sync is restored!", lines)).toBe(true);
    expect(repeatsBriefLine("To close: AP Group's employee sync is restored.", lines)).toBe(true);
    expect(repeatsBriefLine("roles kept vanishing", lines)).toBe(true);
  });
  it("does not match different or empty claims", () => {
    expect(repeatsBriefLine("The client needs a website by Friday.", lines)).toBe(false);
    expect(repeatsBriefLine("  ", lines)).toBe(false);
  });
});

describe("ThreadAssist", () => {
  beforeEach(() => { localStorage.clear(); clearSchedulingSessions(); clearScheduleCache(); });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("collapses from its heading, keeps its actions, and remembers the choice", () => {
    const onRun = vi.fn();
    const { unmount } = render(<ThreadAssist {...props({ onRun, detail: summarized, suggestions: { requested: true } })} />);
    const toggle = screen.getByRole("button", { name: "Brief" });
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText("The client needs the website.")).not.toBeVisible();
    // Copy and Refresh still work while collapsed.
    fireEvent.click(screen.getByRole("button", { name: "Refresh brief" }));
    expect(onRun).toHaveBeenCalledWith(true);
    expect(screen.getByRole("button", { name: "Copy brief" })).toBeInTheDocument();
    unmount();

    render(<ThreadAssist {...props({ detail: summarized, suggestions: { requested: true } })} />);
    expect(screen.getByRole("button", { name: "Brief" })).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(screen.getByRole("button", { name: "Brief" }));
    expect(screen.getByText("The client needs the website.")).toBeVisible();
  });

  it("folds only the brief from its heading, leaving Suggestions to their own section", () => {
    render(<ThreadAssist {...props({ detail: summarized, suggestions: { requested: true, proposals: [taskProposal] } })} />);
    fireEvent.click(within(screen.getByRole("heading", { name: "Brief" })).getByRole("button", { name: "Brief" }));
    expect(screen.getByText("The client needs the website.")).not.toBeVisible();
    const suggested = within(screen.getByRole("heading", { name: "Suggestions" })).getByRole("button", { name: "Suggestions" });
    expect(suggested).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Set up the website")).toBeVisible();
    fireEvent.click(suggested);
    expect(screen.getByText("Set up the website")).not.toBeVisible();
  });

  it("folds the cards from the heading when there is no brief, only suggestions", () => {
    render(<ThreadAssist {...props({ summary: { available: false }, suggestions: { requested: true, proposals: [taskProposal] } })} />);
    expect(screen.queryByRole("heading", { name: "Brief" })).not.toBeInTheDocument();
    expect(screen.getAllByRole("heading")).toHaveLength(1);
    fireEvent.click(within(screen.getByRole("heading", { name: "Suggestions" })).getByRole("button", { name: "Suggestions" }));
    expect(screen.getByText("Set up the website")).not.toBeVisible();
  });

  it("adds no note of what was shared, since the user chose the provider and pressed an AI action", () => {
    render(<ThreadAssist {...props({ detail: summarized, suggestions: { requested: true } })} />);
    expect(screen.getByText("The client needs the website.")).toBeInTheDocument();
    expect(screen.queryByText(/^Shared /)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "AI Activity" })).not.toBeInTheDocument();
  });

  it("emphasizes the lead, labels the outcome, and folds earlier context", () => {
    const thread: ThreadDetail = {
      ...summarized,
      thread: {
        ...summarized.thread,
        summary: "- Waiting on the vendor.\n- Earlier: Roles kept vanishing.\n- To close: the vendor fixes the sync.",
      },
    };
    render(<ThreadAssist {...props({ detail: thread, suggestions: { requested: true } })} />);
    const items = screen.getAllByRole("listitem");
    expect(items.map((item) => item.textContent)).toEqual(["Waiting on the vendor.", "To close: the vendor fixes the sync."]);
    expect(items[0]).toHaveClass("thread-assist-summary-lead");
    expect(items[1]).toHaveClass("thread-assist-summary-close");
    const secondItem = items[1];
    if (!secondItem) throw new Error("expected a second summary item");
    expect(within(secondItem).getByText("To close:").tagName).toBe("STRONG");
    const earlier = screen.getByText("Earlier context").parentElement as HTMLDetailsElement;
    expect(earlier.open).toBe(false);
    expect(screen.getByText("Roles kept vanishing.")).not.toBeVisible();
    fireEvent.click(screen.getByText("Earlier context"));
    expect(screen.getByText("Roles kept vanishing.")).toBeVisible();
  });

  it("says when a brief covers only the latest messages and reads the recap of earlier ones last", () => {
    const message = (id: string, sentAt: string) => ({ ...firstMessage, id, sentAt });
    const thread: ThreadDetail = {
      thread: {
        ...summarized.thread,
        lastMessageAt: "2026-09-21T10:00:00Z",
        summary: "- Earlier: The client asked for the website by Friday.\n- They now want it Monday instead.",
        summaryRevision: "2026-09-21T10:00:00Z",
        summaryFocusFrom: "2026-09-21T10:00:00Z",
      },
      messages: [message("m1", "2026-09-19T10:00:00Z"), message("m2", "2026-09-20T10:00:00Z"), message("m3", "2026-09-21T10:00:00Z")],
    };
    const { rerender } = render(<ThreadAssist {...props({ detail: thread, suggestions: { requested: true } })} />);
    expect(screen.getByText("Focused on the newest message, with earlier ones as background.")).toBeInTheDocument();
    expect(screen.getByText("They now want it Monday instead.")).toHaveClass("thread-assist-summary-lead");
    expect(screen.getByText("The client asked for the website by Friday.")).not.toBeVisible();
    expect(screen.getByText("Earlier context").compareDocumentPosition(screen.getByText("Focused on the newest message, with earlier ones as background.")) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.queryByText("Generation details")).not.toBeInTheDocument();

    rerender(<ThreadAssist {...props({ detail: { ...thread, thread: { ...thread.thread, summaryFocusFrom: "2026-09-20T10:00:00Z" } }, suggestions: { requested: true } })} />);
    expect(screen.getByText("Focused on the 2 newest messages, with earlier ones as background.")).toBeInTheDocument();
    // A brief of the whole conversation, or one saved before focus was recorded, needs no note.
    rerender(<ThreadAssist {...props({ detail: { ...thread, thread: { ...thread.thread, summaryFocusFrom: null } }, suggestions: { requested: true } })} />);
    expect(screen.queryByText(/^Focused on /)).not.toBeInTheDocument();
  });

  it("counts only messages the brief was written from, and at most what a brief sends", () => {
    const many: ThreadDetail = {
      thread: { ...summarized.thread, lastMessageAt: "2026-09-30T00:00:00Z", summaryRevision: "2026-09-25T00:00:00Z", summaryFocusFrom: "2026-09-24T00:00:00Z" },
      messages: Array.from({ length: 25 }, (_, index) => ({ ...firstMessage, id: `m${index}`, sentAt: `2026-09-${String(index + 6).padStart(2, "0")}T00:00:00Z` })),
    };
    // Sept 6 through 25 were covered (20 messages); Sept 24 and 25 were new.
    expect(briefScope(many)).toEqual({ newCount: 2, coveredCount: 20, sentCount: 15 });
  });

  it("offers one Get Brief action before anything has run and refreshes everything afterwards", () => {
    const onRun = vi.fn();
    const { rerender } = render(<ThreadAssist {...props({ onRun })} />);
    // Before anything has run, the section is just its button, beside the panel's other AI actions.
    const launcher = screen.getByRole("region", { name: "Brief" });
    expect(launcher).toHaveClass("context-ai-launcher");
    expect(within(launcher).queryByRole("heading")).not.toBeInTheDocument();
    const getBrief = within(launcher).getByRole("button", { name: "Get Brief" });
    expect(getBrief.querySelector("svg")).not.toBeNull();
    expect(getBrief).toHaveAttribute("aria-keyshortcuts", "i");
    const briefTooltip = within(getBrief.parentElement as HTMLElement).getByRole("tooltip");
    expect(within(briefTooltip).getByText("Get Brief")).toBeInTheDocument();
    expect(within(briefTooltip).getByText("i").tagName).toBe("KBD");
    fireEvent.click(getBrief);
    expect(onRun).toHaveBeenLastCalledWith(false);
    expect(screen.queryByRole("button", { name: "Refresh brief" })).not.toBeInTheDocument();

    rerender(<ThreadAssist {...props({ onRun, detail: summarized, suggestions: { requested: true } })} />);
    // With a brief, the section opens under a heading that collapses it, like
    // the panel's other sections; the AI mark stays on actions.
    const heading = screen.getByRole("heading", { name: "Brief" });
    expect(within(heading).getByRole("button", { name: "Brief" })).toHaveAttribute("aria-expanded", "true");
    expect(heading.querySelector(".lucide-sparkles")).toBeNull();
    expect(screen.getByText("The client needs the website.")).toBeInTheDocument();
    expect(screen.getByText("Due Friday.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Get Brief" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Refresh brief" }));
    expect(onRun).toHaveBeenLastCalledWith(true);
  });

  it("shows one run button before anything has run, then keeps actions in the section header", () => {
    const { rerender, container } = render(<ThreadAssist {...props()} />);
    expect(container.querySelector(".context-section-header")).toBeNull();
    expect(container.querySelectorAll(".thread-assist-run")).toHaveLength(1);

    // A brief without suggestions yet offers them on the Suggestions heading, not the Brief's,
    // so nothing is left under a folded Brief.
    rerender(<ThreadAssist {...props({ detail: summarized })} />);
    const briefHeader = screen.getByRole("region", { name: "Brief" }).querySelector(".context-section-header") as HTMLElement;
    expect(within(briefHeader).queryByRole("button", { name: "Get Suggestions" })).not.toBeInTheDocument();
    const suggestionsArea = screen.getByRole("region", { name: "Suggestions" });
    const suggestionsHeader = suggestionsArea.querySelector(".context-section-header") as HTMLElement;
    expect(within(suggestionsHeader).getByRole("button", { name: "Get Suggestions" })).toBeInTheDocument();
    expect(screen.getByText("The client needs the website.").compareDocumentPosition(suggestionsArea) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    fireEvent.click(within(briefHeader).getByRole("button", { name: "Brief" }));
    expect(within(suggestionsHeader).getByRole("button", { name: "Get Suggestions" })).toBeVisible();

    rerender(<ThreadAssist {...props({ detail: summarized, suggestions: { requested: true } })} />);
    expect(screen.queryByRole("button", { name: "Get Brief" })).not.toBeInTheDocument();
    expect(within(container.querySelector(".context-section-header") as HTMLElement).getByRole("button", { name: "Refresh brief" })).toBeInTheDocument();

    rerender(<ThreadAssist {...props({ loading: true })} />);
    expect(within(container.querySelector(".context-section-header") as HTMLElement).getByRole("status")).toHaveTextContent("Reading the conversation…");
    expect(screen.queryByRole("button", { name: "Get Brief" })).not.toBeInTheDocument();
  });

  it("asks only for the missing suggestions when a summary was saved earlier", () => {
    const onRun = vi.fn();
    render(<ThreadAssist {...props({ onRun, detail: summarized })} />);
    expect(screen.queryByRole("button", { name: "Get Brief" })).not.toBeInTheDocument();
    const getSuggestions = screen.getByRole("button", { name: "Get Suggestions" });
    expect(getSuggestions).not.toHaveAttribute("aria-keyshortcuts");
    fireEvent.click(getSuggestions);
    expect(onRun).toHaveBeenCalledWith(false);
  });

  it("shows a proactive brief as on its way instead of a button the automatic run would replace", () => {
    const onRun = vi.fn();
    const { rerender, container } = render(<ThreadAssist {...props({ onRun, detail: summarized, upcoming: true })} />);
    // Only suggestions are missing: the brief stays readable and the wait shows where they will appear.
    expect(screen.getByText("The client needs the website.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Get Suggestions" })).not.toBeInTheDocument();
    const suggestionsArea = screen.getByRole("region", { name: "Suggestions" });
    expect(within(suggestionsArea).getByRole("status")).toHaveTextContent("Looking for suggestions…");
    expect(within(container.querySelector(".context-section-header") as HTMLElement).queryByRole("status")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Refresh brief" })).not.toBeInTheDocument();

    // The request itself reads the same way.
    rerender(<ThreadAssist {...props({ onRun, detail: summarized, loading: true, suggestions: { requested: true } })} />);
    expect(within(screen.getByRole("region", { name: "Suggestions" })).getByRole("status")).toHaveTextContent("Looking for suggestions…");

    // With no brief yet, the whole section is on its way rather than a Get Brief button.
    rerender(<ThreadAssist {...props({ onRun, upcoming: true })} />);
    expect(screen.queryByRole("button", { name: "Get Brief" })).not.toBeInTheDocument();
    expect(within(container.querySelector(".context-section-header") as HTMLElement).getByRole("status")).toHaveTextContent("Reading the conversation…");
    expect(onRun).not.toHaveBeenCalled();
  });

  it("collapses Suggestions on their own and remembers it, leaving the brief open", () => {
    localStorage.clear();
    const { unmount } = render(<ThreadAssist {...props({ detail: summarized, suggestions: { requested: true, proposals: [taskProposal] } })} />);
    const toggle = within(screen.getByRole("heading", { name: "Suggestions" })).getByRole("button", { name: "Suggestions" });
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Set up the website")).toBeVisible();
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByText("Set up the website")).not.toBeVisible();
    expect(screen.getByText("The client needs the website.")).toBeVisible();
    unmount();
    render(<ThreadAssist {...props({ detail: summarized, suggestions: { requested: true, proposals: [taskProposal] } })} />);
    expect(within(screen.getByRole("heading", { name: "Suggestions" })).getByRole("button")).toHaveAttribute("aria-expanded", "false");
    localStorage.clear();
  });

  it("keeps the existing brief while queued or updating and shows its freshness once the run ends", () => {
    const oldBrief: ThreadDetail = {
      thread: {
        ...summarized.thread,
        summaryRevision: "2026-09-19T10:00:00Z",
        summaryFocusFrom: "2026-09-19T10:00:00Z",
        lastMessageAt: "2026-09-20T10:00:00Z",
      },
      messages: [
        { ...firstMessage, id: "earlier", sentAt: "2026-09-18T10:00:00Z" },
        ...detail.messages,
        { ...firstMessage, id: "new", sentAt: "2026-09-20T10:00:00Z" },
      ],
    };
    const base = { detail: oldBrief, suggestions: { requested: true } };
    const { rerender } = render(<ThreadAssist {...props({ ...base, upcoming: true })} />);
    const brief = screen.getByRole("region", { name: "Brief" });
    expect(within(brief).getByRole("status")).toHaveTextContent("Updating brief…");
    expect(within(brief).getByText("The client needs the website.")).toBeVisible();
    expect(screen.queryByText("Reading the conversation…")).not.toBeInTheDocument();
    expect(screen.queryByText("New messages since this brief.")).not.toBeInTheDocument();
    expect(screen.queryByText("Focused on the newest message, with earlier ones as background.")).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Suggestions" })).not.toBeInTheDocument();

    rerender(<ThreadAssist {...props({ ...base, loading: true, summary: { pending: true } })} />);
    expect(within(brief).getByRole("status")).toHaveTextContent("Updating brief…");
    expect(within(brief).getByText("The client needs the website.")).toBeVisible();
    fireEvent.click(within(brief).getByRole("button", { name: "Brief" }));
    expect(within(brief).getByRole("status")).toBeVisible();
    fireEvent.click(within(brief).getByRole("button", { name: "Brief" }));

    // A failed or cancelled update preserves the old brief without claiming
    // it covers the latest message. The footer no longer carries generation details.
    rerender(<ThreadAssist {...props({ ...base, error: "AI request cancelled" })} />);
    expect(within(brief).getByText("The client needs the website.")).toBeVisible();
    expect(screen.queryByText("Updating brief…")).not.toBeInTheDocument();
    expect(screen.getByText("New messages since this brief.")).toBeInTheDocument();
    expect(screen.queryByText("Focused on the newest message, with earlier ones as background.")).not.toBeInTheDocument();
    expect(within(brief).getByRole("alert")).toHaveTextContent("AI request cancelled");
    expect(within(brief).queryByText("Generation details")).not.toBeInTheDocument();

    // Only a result covering the newest revision earns the latest-message label.
    rerender(<ThreadAssist {...props({ ...base, detail: { ...oldBrief, thread: {
      ...oldBrief.thread, summary: "- Delivery is now due Monday.",
      summaryRevision: oldBrief.thread.lastMessageAt, summaryFocusFrom: oldBrief.thread.lastMessageAt,
    } } })} />);
    expect(screen.getByText("Delivery is now due Monday.")).toBeVisible();
    expect(screen.queryByText("New messages since this brief.")).not.toBeInTheDocument();
    expect(screen.getByText("Focused on the newest message, with earlier ones as background.")).toBeInTheDocument();
  });

  it("does not repeat brief lines as source claims but keeps their excerpts and links", () => {
    const evidence = (claim: string, excerpt: string) => ({ claim, source: { sourceMessageId: "message-1", excerpt } });
    const thread: ThreadDetail = {
      ...summarized,
      thread: {
        ...summarized.thread,
        summary: "- The client needs the website.\n- To close: Send the final files.",
        summaryEvidence: [
          evidence("The client needs the website.", "Please set up the website by Friday."),
          evidence("send the final files", "Send the files."),
          evidence("Friday is a hard deadline.", "Friday at the latest."),
        ],
      },
    };
    const onShowSource = vi.fn();
    render(<ThreadAssist {...props({ detail: thread, onShowSource })} />);
    const sources = screen.getByText("Brief sources").closest("details")!;
    // The lead claim appears once, in the brief itself.
    expect(screen.getAllByText("The client needs the website.")).toHaveLength(1);
    expect(within(sources).queryByText("send the final files")).not.toBeInTheDocument();
    expect(within(sources).getByText("Friday is a hard deadline.")).toBeInTheDocument();
    expect(within(sources).getByText("Please set up the website by Friday.")).toBeInTheDocument();
    expect(within(sources).getByText("Send the files.")).toBeInTheDocument();
    expect(within(sources).getAllByRole("button", { name: /^Show message from/ })).toHaveLength(3);
    expect(sources.querySelectorAll(".thread-assist-source")).toHaveLength(3);
  });

  it("keeps a compact Cancel beside progress even when folded, scoped to this conversation", async () => {
    const releases: (() => void)[] = [];
    vi.mocked(invoke).mockImplementation((command) => command === "ai_brief_thread" || command === "ai_thread_chat"
      ? new Promise<void>((resolve) => releases.push(resolve)) : Promise.resolve());
    const requests = [
      invokeAi("ai_brief_thread", {}, detail.thread.id),
      invokeAi("ai_brief_thread", {}, "other-thread"),
      invokeAi("ai_thread_chat", {}, detail.thread.id),
    ];
    try {
      render(<ThreadAssist {...props({ detail: summarized, loading: true, summary: { pending: true }, suggestions: { requested: true } })} />);
      const brief = screen.getByRole("region", { name: "Brief" });
      const header = brief.querySelector("header")!;
      const cancel = within(header).getByRole("button", { name: "Cancel" });
      expect(cancel.parentElement).toContainElement(within(header).getByRole("status"));
      expect(within(brief).getAllByRole("button", { name: "Cancel" })).toHaveLength(1);
      fireEvent.click(within(header).getByRole("button", { name: "Brief" }));
      expect(cancel).toBeVisible();
      fireEvent.click(cancel);
      await act(async () => {});
      const args = vi.mocked(invoke).mock.calls.find(([command]) => command === "ai_brief_thread")![1] as { config: { control: { requestId: string } } };
      expect(invoke).toHaveBeenCalledWith("cancel_ai_request", { requestId: args.config.control.requestId });
      expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === "cancel_ai_request")).toHaveLength(1);
      // The original request remains attached until native completion.
      expect(cancel).toBeVisible();
      await act(async () => {
        const release = releases[0];
        if (!release) throw new Error("expected a pending AI request");
        release();
        await requests[0];
      });
      expect(screen.queryByRole("button", { name: "Cancel" })).not.toBeInTheDocument();
    } finally {
      await act(async () => { releases.forEach((release) => release()); await Promise.all(requests); });
    }
  });

  it("flags a summary that predates the newest message", () => {
    render(<ThreadAssist {...props({ detail: { ...summarized, thread: { ...summarized.thread, lastMessageAt: "2026-09-20T09:00:00Z" } } })} />);
    expect(screen.getByText("New messages since this brief.")).toBeInTheDocument();
  });

  it("flags mail that arrived while the brief was being written, even though it predates the save", () => {
    // Written from the thread as of 10:00, saved at 11:00; a message sent at
    // 10:30 arrived during the provider call.
    const thread = { ...summarized.thread, summaryRevision: "2026-09-19T10:00:00Z", summaryGeneratedAt: "2026-09-19T11:00:00Z", lastMessageAt: "2026-09-19T10:30:00Z" };
    render(<ThreadAssist {...props({ detail: { ...summarized, thread } })} />);
    expect(screen.getByText("New messages since this brief.")).toBeInTheDocument();
  });

  it("titles the section Suggestions when summaries are off", () => {
    const { rerender } = render(<ThreadAssist {...props({ detail: summarized, summary: { enabled: false, available: false } })} />);
    const launcher = screen.getByRole("region", { name: "Suggestions" });
    expect(screen.queryByText("The client needs the website.")).not.toBeInTheDocument();
    expect(within(launcher).getByRole("button", { name: "Get Suggestions" })).toBeInTheDocument();
    rerender(<ThreadAssist {...props({ detail: summarized, summary: { enabled: false, available: false }, suggestions: { requested: true } })} />);
    expect(screen.getByRole("heading", { name: "Suggestions" })).toBeInTheDocument();
  });

  it("shows a non-retryable error verbatim without Try Again or technical details", () => {
    const onRun = vi.fn();
    const message = "AI briefs are disabled for this account";
    render(<ThreadAssist {...props({ onRun, error: message })} />);
    expect(screen.getByRole("alert")).toHaveTextContent(message);
    expect(screen.queryByRole("button", { name: "Try Again" })).not.toBeInTheDocument();
    expect(screen.queryByText("Technical details")).not.toBeInTheDocument();
    // The technical details sit in a disclosure, which is a group.
    expect(within(screen.getByRole("alert")).queryByRole("group")).not.toBeInTheDocument();
    expect(onRun).not.toHaveBeenCalled();
  });

  it("explains missing provider credentials separately from the feature flags", () => {
    const onOpenSettings = vi.fn();
    render(<ThreadAssist {...props({ onOpenSettings, summary: { available: false }, suggestions: { available: false } })} />);
    expect(screen.getByText("Set up an AI provider and API key in AI settings to get a brief of this conversation.")).toBeInTheDocument();
    expect(screen.queryByText("AI briefs and suggestions are off.")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "AI Settings" }));
    expect(onOpenSettings).toHaveBeenCalledTimes(1);

    // Switched off on purpose with a provider chosen: the section disappears instead of reminding.
    const { container } = render(<ThreadAssist {...props({ onOpenSettings, summary: { enabled: false, available: false }, suggestions: { enabled: false, available: false } })} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("is the single place that suggests setting up AI when no provider is chosen", () => {
    const onOpenSettings = vi.fn();
    render(<ThreadAssist {...props({ providerChosen: false, onOpenSettings, summary: { enabled: false, available: false }, suggestions: { enabled: false, available: false } })} />);
    const section = screen.getByRole("region", { name: "Brief" });
    expect(section).toHaveTextContent("Set up AI to get a brief of each conversation, suggested next steps, and answers to your questions about it.");
    expect(screen.queryByRole("button", { name: "Get Brief" })).not.toBeInTheDocument();
    // Opening settings sends nothing to a provider, so it carries no AI mark.
    const setUp = within(section).getByRole("button", { name: "Set Up AI" });
    expect(setUp.querySelector("svg")).toBeNull();
    fireEvent.click(setUp);
    expect(onOpenSettings).toHaveBeenCalledTimes(1);
  });

  it("previews typed proposals with evidence and review actions", () => {
    const onReview = vi.fn();
    const onDiscard = vi.fn();
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [taskProposal], onReview, onDiscard } })} />);

    expect(screen.getByRole("heading", { name: "Suggestions" })).toBeInTheDocument();
    expect(screen.getByText("Set up the website")).toBeInTheDocument();
    fireEvent.click(screen.getByText("From the email"));
    expect(screen.getByText("Please set up the website by Friday.")).toBeInTheDocument();
    expect(screen.getByText(/^client@example\.com · /)).toBeInTheDocument();
    expect(screen.queryByText(/confidence/i)).not.toBeInTheDocument();
    // An uncertainty note would read as one of these (see the uncertainty test below).
    expect(uncertaintyNote(taskProposal)).toBeNull();
    expect(screen.queryByText(/Some details may be wrong|not stated|Unclear/)).not.toBeInTheDocument();
    // One way to add the task, which opens its review; Edit and Dismiss wait in ⋯ as on a meeting.
    const card = screen.getByText("Set up the website").closest("article") as HTMLElement;
    // With no action row, the only buttons are the menu and the calendar setup link.
    expect(within(card).getAllByRole("button").map((button) => button.textContent)).toEqual(["", "Add Task…"]);
    fireEvent.click(within(card).getByRole("button", { name: "Add Task…" }));
    expect(onReview).toHaveBeenCalledWith(0, taskProposal, "accept");
    fireEvent.click(within(card).getByRole("button", { name: "More actions" }));
    fireEvent.click(within(card).getByRole("menuitem", { name: "Edit" }));
    expect(onReview).toHaveBeenLastCalledWith(0, taskProposal, "edit");
    fireEvent.click(within(card).getByRole("button", { name: "More actions" }));
    fireEvent.click(within(card).getByRole("menuitem", { name: "Dismiss" }));
    expect(onDiscard).toHaveBeenCalledWith(0);
    // What was sent is said in words; the request itself is in Settings → AI.
    expect(screen.queryByText("What was shared with AI")).not.toBeInTheDocument();
    expect(document.querySelector("pre")).toBeNull();
  });

  it.each([
    { id: "invite", filename: "invite.ics", mimeType: "application/octet-stream", size: 100 },
    { id: "invite", filename: "", mimeType: "TEXT/CALENDAR; method=REQUEST", size: 100 },
  ])("never shows an AI meeting from an invitation, while preserving task actions", (attachment) => {
    const invitationDetail = { ...summarized, messages: [{ ...firstMessage, attachments: [attachment] }] };
    const meeting: ActionProposal = {
      type: "meeting", intent: "attend", title: "Duplicate invitation", participants: [], location: null,
      rawTimeLanguage: "Tuesday at 1pm", normalizedStart: null, normalizedEnd: null,
      searchRangeStart: null, searchRangeEnd: null, durationMinutes: 30, timeZone: null, confidence: 1,
      evidence: taskProposal.evidence,
    };
    const onReview = vi.fn();
    const onDiscard = vi.fn();
    const { rerender } = render(<ThreadAssist {...props({ detail: invitationDetail, suggestions: { requested: true, proposals: [meeting, taskProposal], onReview, onDiscard } })} />);
    expect(screen.queryByText("Duplicate invitation")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Add to Calendar" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Add Task…" }));
    expect(onReview).toHaveBeenCalledWith(1, taskProposal, "accept");
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Dismiss" }));
    expect(onDiscard).toHaveBeenCalledWith(1);
    rerender(<ThreadAssist {...props({ detail: invitationDetail, suggestions: { requested: true, proposals: [meeting] } })} />);
    expect(screen.queryByRole("heading", { name: "Suggestions" })).not.toBeInTheDocument();
    expect(screen.queryByText("Nothing to schedule or follow up on.")).not.toBeInTheDocument();
  });

  it.each([true, false])("prioritizes booking with a secondary scheduler (calendar connected: %s)", async (calendarConnected) => {
    const meeting: ActionProposal = {
      type: "meeting", intent: "schedule", title: "Podcast interview", participants: ["Jennifer Williams"], location: null,
      rawTimeLanguage: "book a time here", normalizedStart: null, normalizedEnd: null, searchRangeStart: null, searchRangeEnd: null,
      durationMinutes: 30, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "message-1", excerpt: "Please book a time here." },
    };
    vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    const bookingDetail = { ...detail, messages: [{ ...firstMessage, bodyHtml: '<p><a href="https://appointments.example.org/podcast?host=jen">Book a time here</a></p>', bodyText: "Please book a time here." }] };
    const onReplyWithTimes = vi.fn();
    render(<ThreadAssist {...props({ detail: bookingDetail, suggestions: { requested: true, proposals: [meeting] }, scheduling: { calendarConnected, onReplyWithTimes } })} />);
    const open = screen.getByRole("link", { name: "Open booking page" });
    expect(open).toHaveClass("btn-primary");
    expect(open).toHaveAttribute("href", "https://appointments.example.org/podcast?host=jen");
    expect(screen.queryByRole("group", { name: "Schedule" })).not.toBeInTheDocument();
    const offer = screen.getByRole("button", { name: "Offer my own times" });
    expect(offer).not.toHaveClass("btn-primary");
    expect(offer).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(open);
    expect(openUrl).toHaveBeenCalledWith("https://appointments.example.org/podcast?host=jen");
    expect(onReplyWithTimes).not.toHaveBeenCalled();
    fireEvent.click(offer);
    expect(offer).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("group", { name: "Schedule" })).toBeVisible();
    fireEvent.click(offer);
    expect(screen.queryByRole("group", { name: "Schedule" })).not.toBeInTheDocument();
  });

  it.each([".", " ... ", "\u201c.\u201d", "\u2014", "", " \t\n"])("keeps evidence accessible when meeting timing contains no words or numbers: %j", (rawTimeLanguage) => {
    const meeting: ActionProposal = {
      type: "meeting", intent: "attend", title: "Website kickoff", participants: [], location: null,
      rawTimeLanguage, normalizedStart: null, normalizedEnd: null, searchRangeStart: null, searchRangeEnd: null,
      durationMinutes: 30, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "message-1", excerpt: "Let's discuss the website." },
    };
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [meeting] } })} />);

    expect(screen.getByText("Time not specified")).toBeVisible();
    expect(screen.queryByLabelText(/^From the email: /)).not.toBeInTheDocument();
    const evidence = screen.getByText("From the email");
    fireEvent.click(evidence);
    expect(evidence.closest("details")).toHaveAttribute("open");
    expect(screen.getByText(meeting.evidence.excerpt)).toBeVisible();
  });

  it.each([".", " ... ", "\u201c.\u201d", "\u2014", "", " \t\n"])("omits Asked for note on a range meeting task card when timing has no words or numbers: %j", (rawTimeLanguage) => {
    const meeting: ActionProposal = {
      type: "meeting", intent: "schedule", title: "Website kickoff", participants: [], location: null,
      rawTimeLanguage, normalizedStart: null, normalizedEnd: null, searchRangeStart: null, searchRangeEnd: null,
      durationMinutes: 30, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "message-1", excerpt: "Let's discuss the website." },
    };
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [meeting] } })} />);

    expect(screen.getByText("Task")).toBeInTheDocument();
    expect(screen.getByText("Schedule: Website kickoff")).toBeInTheDocument();
    expect(screen.queryByText(/Asked for/)).not.toBeInTheDocument();
    expect(screen.getByText("Due Tomorrow")).toBeInTheDocument();
    const evidence = screen.getByText("From the email");
    fireEvent.click(evidence);
    expect(evidence.closest("details")).toHaveAttribute("open");
    expect(screen.getByText(meeting.evidence.excerpt)).toBeVisible();
  });

  it.each(["next week", "14:30", "\u4e0b\u5468\u4e8c"])("preserves meeting timing with words or numbers: %s", (rawTimeLanguage) => {
    const meeting: ActionProposal = {
      type: "meeting", intent: "attend", title: "Website kickoff", participants: [], location: null,
      rawTimeLanguage, normalizedStart: null, normalizedEnd: null, searchRangeStart: null, searchRangeEnd: null,
      durationMinutes: 30, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "message-1", excerpt: `Let's meet ${rawTimeLanguage}.` },
    };
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [meeting] } })} />);

    expect(screen.queryByText("Time not specified")).not.toBeInTheDocument();
    const timing = screen.getByText(rawTimeLanguage);
    expect(timing).toHaveClass("proposal-time-language");
    fireEvent.click(timing);
    expect(timing.closest("details")).toHaveAttribute("open");
    expect(screen.getByText(meeting.evidence.excerpt)).toBeVisible();
  });

  it.each(["\u2014", ".", ""])("omits Time not specified when a meeting already has a resolved start time: %j", async (rawTimeLanguage) => {
    const start = new Date(Date.now() + 72 * 3_600_000).toISOString();
    const meeting: ActionProposal = {
      type: "meeting", intent: "attend", title: "All Elders and Wives Gathering", participants: [], location: "North Way Wexford",
      rawTimeLanguage, normalizedStart: start, normalizedEnd: null, eventDate: null, searchRangeStart: null, searchRangeEnd: null,
      durationMinutes: 30, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "message-1", excerpt: "Saturday, January 23rd at 8:30 a.m." },
    };
    vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [meeting] }, scheduling: { calendarConnected: true } })} />);

    expect(screen.queryByText("Time not specified")).not.toBeInTheDocument();
    expect(screen.getByText("From the email")).toBeVisible();
    expect(await screen.findByText(/You’re free/)).toBeVisible();
  });

  it.each(["\u2014", ".", ""])("omits Time not specified when a meeting already has a resolved eventDate: %j", (rawTimeLanguage) => {
    const meeting: ActionProposal = {
      type: "meeting", intent: "attend", title: "Annual Gathering", participants: [], location: null,
      rawTimeLanguage, normalizedStart: null, normalizedEnd: null, eventDate: "2099-01-23", searchRangeStart: null, searchRangeEnd: null,
      durationMinutes: null, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "message-1", excerpt: "Save the date for January 23." },
    };
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [meeting] } })} />);

    expect(screen.queryByText("Time not specified")).not.toBeInTheDocument();
    expect(screen.getByText("From the email")).toBeVisible();
  });

  it("flags uncertain suggestions for a closer look and schedules an unzoned meeting in the user's time zone", async () => {
    const meeting: ActionProposal = {
      type: "meeting",
      intent: "schedule",
      title: "Website kickoff",
      participants: [],
      location: null,
      rawTimeLanguage: "sometime next week",
      normalizedStart: null,
      normalizedEnd: null,
      searchRangeStart: null,
      searchRangeEnd: null,
      durationMinutes: 30,
      timeZone: null,
      confidence: 0.4,
      uncertain: "Unclear which week",
      evidence: { sourceMessageId: "message-unknown", excerpt: "Let's meet next week." },
    };
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    const onReview = vi.fn();
    const onFindTimes = vi.fn();
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [meeting], onReview }, scheduling: { calendarConnected: true, onFindTimes } })} />);

    // Open-ended range meetings render as follow-up Task cards instead of a second Find Times button.
    expect(screen.getByText("Task")).toBeInTheDocument();
    expect(screen.getByText("Schedule: Website kickoff")).toBeInTheDocument();
    expect(screen.getByText("Asked for \u201csometime next week\u201d \u00b7 Due Tomorrow")).toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Schedule" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Find Times" })).not.toBeInTheDocument();
    expect(find).not.toHaveBeenCalled();

    // The flag names what may be wrong; Edit stays in the shared card menu.
    expect(screen.getByText("Unclear which week").closest(".proposal-uncertain")).not.toBeNull();
    expect(screen.queryByRole("button", { name: /Edit to check/ })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Edit" }));
    expect(onReview).toHaveBeenCalledWith(0, expect.objectContaining({ type: "task", title: "Schedule: Website kickoff" }), "edit");
    expect(screen.queryByText(/%/)).not.toBeInTheDocument();

    // Primary action opens task creation for the derived follow-up task.
    fireEvent.click(screen.getByRole("button", { name: "Add Task…" }));
    expect(onReview).toHaveBeenCalledWith(0, expect.objectContaining({ type: "task", title: "Schedule: Website kickoff" }), "accept");
    expect(onFindTimes).not.toHaveBeenCalled();

    // Evidence remains accessible under "From the email".
    fireEvent.click(screen.getByText("From the email"));
    expect(screen.getByText("Let's meet next week.")).toBeVisible();
    expect(screen.queryByText(/message-unknown/)).not.toBeInTheDocument();
  });

  it("schedules meetings only, and hands Add to Calendar the card's own suggestion", async () => {
    const meeting: ActionProposal = {
      type: "meeting", intent: "schedule", title: "Budget review", participants: ["jane@example.com"], location: null,
      rawTimeLanguage: "Thursday at 3", normalizedStart: new Date(Date.now() + 26 * 3_600_000).toISOString(), normalizedEnd: new Date(Date.now() + 26.5 * 3_600_000).toISOString(),
      searchRangeStart: null, searchRangeEnd: null, durationMinutes: 30, timeZone: "America/New_York", confidence: 0.9,
      evidence: { sourceMessageId: "message-1", excerpt: "Please set up the website by Friday." },
    };
    vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    const onAddToCalendar = vi.fn();
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [taskProposal, meeting] }, scheduling: { calendarConnected: true, onAddToCalendar } })} />);

    expect(screen.getAllByRole("group", { name: "Schedule" })).toHaveLength(1);
    fireEvent.click(await screen.findByRole("button", { name: "Add to Calendar" }));
    expect(onAddToCalendar).toHaveBeenCalledWith(1, meeting, { kind: "specific", start: new Date(meeting.normalizedStart!).toISOString(), end: new Date(meeting.normalizedEnd!).toISOString() });
  });

  it("points a meeting still to be agreed at the offered times instead of adding it without a time", async () => {
    const day = new Date(Date.now() + 4 * 86_400_000);
    const meeting: ActionProposal = {
      type: "meeting", intent: "schedule", title: "Meeting with Carolyn", participants: ["carolyn@example.com"], location: "Alloy26",
      rawTimeLanguage: "Monday at 2:00 or 3:00 pm", normalizedStart: null, normalizedEnd: null,
      eventDate: `${day.getFullYear()}-${String(day.getMonth() + 1).padStart(2, "0")}-${String(day.getDate()).padStart(2, "0")}`,
      searchRangeStart: null, searchRangeEnd: null, durationMinutes: null, timeZone: null, confidence: 0.6,
      evidence: { sourceMessageId: "message-1", excerpt: "Monday at 2:00 or 3:00 pm" },
    };
    const event: ActionProposal = { ...meeting, intent: "attend", title: "Alloy26 keynote" };
    const onAddToCalendar = vi.fn();
    const onReview = vi.fn();
    const target = document.createElement("section");
    target.id = AVAILABILITY_SECTION_ID;
    target.innerHTML = '<input type="checkbox" disabled aria-label="past"><input type="checkbox" aria-label="first open">';
    document.body.append(target);
    try {
      render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [meeting, event], onReview }, scheduling: { calendarConnected: true, onAddToCalendar, offeredTimesShown: true } })} />);
      const [pointer, announced] = screen.getAllByRole("group", { name: "Schedule" });
      if (!pointer || !announced) throw new Error("expected two schedule groups");
      expect(within(pointer).queryByText(/Time not set/)).not.toBeInTheDocument();
      expect(within(pointer).queryByRole("button", { name: "Add to Calendar" })).not.toBeInTheDocument();
      fireEvent.click(within(pointer).getByRole("button", { name: "Choose a Time in Availability" }));
      await waitFor(() => expect(within(target).getByRole("checkbox", { name: "first open" })).toHaveFocus());
      // Remind Me stays in ⋯: the offered times can still be answered later.
      const meetingCard = pointer.closest("article") as HTMLElement;
      fireEvent.click(within(meetingCard).getByRole("button", { name: "More actions" }));
      fireEvent.click(within(meetingCard).getByRole("menuitem", { name: "Remind Me" }));
      expect(onReview).toHaveBeenCalledWith(-1, expect.objectContaining({ type: "task" }), "accept");
      // An announced event has a set date, so it keeps its own Add to Calendar.
      expect(within(announced).getByRole("button", { name: "Add to Calendar" })).toBeInTheDocument();
    } finally { target.remove(); }
  });

  it("reports withheld suggestions instead of claiming there was nothing to do", () => {
    const { rerender } = render(<ThreadAssist {...props({ suggestions: { requested: true, hiddenCount: 2 } })} />);
    expect(screen.getByText("2 suggestions couldn’t be verified, so they were hidden.")).toBeInTheDocument();
    expect(screen.queryByText("Nothing to schedule or follow up on.")).not.toBeInTheDocument();

    rerender(<ThreadAssist {...props({ suggestions: { requested: true, hiddenCount: 1 } })} />);
    expect(screen.getByText("1 suggestion couldn’t be verified, so it was hidden.")).toBeInTheDocument();
    const notice = screen.getByText("1 suggestion couldn’t be verified, so it was hidden.");
    fireEvent.click(notice);
    expect(screen.getByText(/Open Settings → Diagnostics on this device/)).toBeVisible();

    rerender(<ThreadAssist {...props({ suggestions: { requested: true } })} />);
    expect(screen.getByText("Nothing to schedule or follow up on.")).toBeInTheDocument();
  });

  it("lets a brief stand alone when nothing was suggested", () => {
    render(<ThreadAssist {...props({ detail: summarized, suggestions: { requested: true } })} />);
    expect(screen.getByText("The client needs the website.")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Suggestions" })).not.toBeInTheDocument();
    expect(screen.queryByText("Nothing to schedule or follow up on.")).not.toBeInTheDocument();
  });

  it("reports suggestions past the limit separately from withheld ones", () => {
    const { rerender } = render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [taskProposal], extraCount: 3 } })} />);
    expect(screen.getByText("3 more suggestions weren’t shown. Ask about one by name to add it.")).toBeInTheDocument();
    expect(screen.queryByText(/couldn’t be verified/)).not.toBeInTheDocument();
    rerender(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [taskProposal], extraCount: 1 } })} />);
    expect(screen.getByText("1 more suggestion wasn’t shown. Ask about it by name to add it.")).toBeInTheDocument();
    rerender(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [taskProposal], extraCount: 0 } })} />);
    expect(screen.queryByText(/more suggestion/)).not.toBeInTheDocument();
  });

  it("labels announced events and keeps each card's calendar check when an earlier card is discarded", async () => {
    const check = vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    const event: ActionProposal = {
      type: "meeting", intent: "attend", title: "Bonfire", participants: [], location: "224 Fairoaks St",
      rawTimeLanguage: "Saturday, starting around 6:45 PM", normalizedStart: new Date(Date.now() + 3 * 86_400_000).toISOString(),
      normalizedEnd: null, eventDate: null, searchRangeStart: null, searchRangeEnd: null, durationMinutes: 120,
      timeZone: "America/New_York", confidence: 0.8, evidence: { sourceMessageId: "message-1", excerpt: "Please set up the website" },
    };
    const scheduling = { calendarConnected: true };
    const { rerender } = render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [taskProposal, event] }, scheduling })} />);
    expect(screen.getByText("Event")).toBeInTheDocument();
    expect(await screen.findByText("You’re free")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reply “That Works”" })).not.toBeInTheDocument();

    rerender(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [event] }, scheduling })} />);
    expect(screen.getByText("You’re free")).toBeInTheDocument();
    expect(screen.queryByText("Checking your calendar…")).not.toBeInTheDocument();
    expect(check).toHaveBeenCalledTimes(1);
  });

  it("folds a suggested event already on the calendar by its title into a line that opens it there", async () => {
    clearScheduleCache();
    const start = new Date(Date.now() + 4 * 86_400_000).toISOString();
    const end = new Date(Date.parse(start) + 2 * 3_600_000).toISOString();
    vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "conflicting", conflicts: [{ start, end }], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    const added = { id: "added", accountId: "you@example.com", title: "Entrepreneur Day 2026", allDay: false, start, end };
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [added], errors: [] });
    const event: ActionProposal = {
      type: "meeting", intent: "attend", title: "Entrepreneur Day 2026", participants: [], location: "1435 Bedford Ave",
      rawTimeLanguage: "November 17 at 4:00 PM", normalizedStart: start, normalizedEnd: end, eventDate: null,
      searchRangeStart: null, searchRangeEnd: null, durationMinutes: 120,
      timeZone: "America/New_York", confidence: 0.9, evidence: { sourceMessageId: "message-1", excerpt: "You're invited to Entrepreneur Day 2026" },
    };
    const onOpenCalendarEvent = vi.fn();
    const onReview = vi.fn();
    const onDiscard = vi.fn();
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [event], onReview, onDiscard }, scheduling: { calendarConnected: true, onOpenCalendarEvent } })} />);
    const line = (await screen.findByText(/is already on your calendar/)).closest(".proposal-on-calendar") as HTMLElement;
    const open = within(line).getByRole("button", { name: "Open in Calendar" });
    // The actions get their own row under the sentence rather than a column beside it.
    expect(open.parentElement).toHaveClass("proposal-on-calendar-actions");
    expect(open.parentElement?.previousElementSibling).toHaveTextContent(/is already on your calendar\.$/);
    // Named the same on the calendar, so the line does not repeat the title.
    expect(line).toHaveTextContent(/^Entrepreneur Day 2026 is already on your calendar\.Open in Calendar$/);
    fireEvent.click(open);
    expect(onOpenCalendarEvent).toHaveBeenCalledWith(added);

    // Nothing else is asked of the user: the card, its time, and its actions are put away.
    expect(screen.queryByRole("article")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Add to Calendar" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "More actions" })).not.toBeInTheDocument();
    expect(screen.queryByText("November 17 at 4:00 PM")).not.toBeInTheDocument();
    expect(onReview).not.toHaveBeenCalled();
    expect(onDiscard).not.toHaveBeenCalled();
  });

  it("folds a reminder email's event when someone from the conversation is on a calendar event at that time", async () => {
    clearScheduleCache();
    const start = new Date(Date.now() + 2 * 86_400_000).toISOString();
    const end = new Date(Date.parse(start) + 3_600_000).toISOString();
    vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "conflicting", conflicts: [{ start, end }], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    const invitation = { id: "invite", accountId: "you@example.com", title: "FY2026/2027 US Central Accelerator Call", allDay: false, start, end, attendees: ["robert@example.org", "organizer@example.org"] };
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [invitation], errors: [] });
    const reminder: ThreadDetail = { ...detail, messages: [{ ...firstMessage, sender: "Chair <chair@example.org>", recipients: ["you@example.com", "Robert <robert@example.org>"] }] };
    const call: ActionProposal = {
      type: "meeting", intent: "attend", title: "Central Region Chairs call", participants: [], location: null,
      rawTimeLanguage: "Wednesday at 11am EST", normalizedStart: start, normalizedEnd: end, eventDate: null,
      searchRangeStart: null, searchRangeEnd: null, durationMinutes: 60,
      timeZone: "America/New_York", confidence: 0.9, evidence: { sourceMessageId: "message-1", excerpt: "our call is Wednesday at 11am EST" },
    };
    render(<ThreadAssist {...props({ detail: reminder, ownEmails: ["you@example.com"], suggestions: { requested: true, proposals: [call, taskProposal] }, scheduling: { calendarConnected: true, onOpenCalendarEvent: vi.fn() } })} />);
    const line = (await screen.findByText(/is already on your calendar/)).closest(".proposal-on-calendar") as HTMLElement;
    expect(within(line).getByRole("button", { name: "Open in Calendar" })).toBeInTheDocument();
    expect(line).toHaveTextContent("Central Region Chairs call is already on your calendar as FY2026/2027 US Central Accelerator Call.");
    expect(screen.queryByText(/Conflicts with/)).not.toBeInTheDocument();
    // Other suggestions stay as cards.
    expect(screen.getAllByRole("article")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Add Task…" })).toBeInTheDocument();
  });

  it("offers to join an online meeting from the link on its calendar copy", async () => {
    clearScheduleCache();
    const start = new Date(Date.now() + 4 * 86_400_000).toISOString();
    const end = new Date(Date.parse(start) + 3_600_000).toISOString();
    vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "conflicting", conflicts: [{ start, end }], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
      events: [{ id: "council", accountId: "you@example.com", title: "Finance Council", allDay: false, start, end, conferenceUrl: "https://meet.example.com/council" }],
      errors: [],
    });
    const event: ActionProposal = {
      type: "meeting", intent: "attend", title: "Finance Council", participants: [], location: "Microsoft Teams",
      rawTimeLanguage: "next week", normalizedStart: start, normalizedEnd: end, eventDate: null,
      searchRangeStart: null, searchRangeEnd: null, durationMinutes: 60,
      timeZone: "America/New_York", confidence: 0.9, evidence: { sourceMessageId: "message-1", excerpt: "Finance Council on Teams" },
    };
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [event] }, scheduling: { calendarConnected: true } })} />);
    // Before the calendar copy is found, a place with no address is only a place.
    expect(screen.queryByRole("link", { name: "Join" })).not.toBeInTheDocument();
    const join = await screen.findByRole("link", { name: "Join" });
    expect(join).toHaveAttribute("title", "https://meet.example.com/council");
    // The event folds to one line, which keeps the way in.
    expect(join.closest(".proposal-on-calendar")).toHaveTextContent("Finance Council is already on your calendar.");
    fireEvent.click(join);
    expect(openUrl).toHaveBeenCalledWith("https://meet.example.com/council");
  });

  it("offers to join from a web address written as the location", () => {
    const meeting: ActionProposal = {
      type: "meeting", intent: "attend", title: "Office hours", participants: [], location: "https://video.example.org/j/123",
      rawTimeLanguage: "Thursday", normalizedStart: null, normalizedEnd: null, eventDate: null,
      searchRangeStart: null, searchRangeEnd: null, durationMinutes: 30, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "message-1", excerpt: "Office hours Thursday" },
    };
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [meeting] } })} />);
    expect(screen.queryByText("https://video.example.org/j/123")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("link", { name: "Join video meeting" }));
    expect(openUrl).toHaveBeenCalledWith("https://video.example.org/j/123");
  });

  it("shows a meeting's place and people with icons, names in reading order", () => {
    const meeting: ActionProposal = {
      type: "meeting", intent: "attend", title: "Finance Council", participants: ["Dadeboe, Joshua", "Rivera, Ana", "Smith, Jr."],
      location: "Microsoft Teams", rawTimeLanguage: "December 9th", normalizedStart: null, normalizedEnd: null, eventDate: null,
      searchRangeStart: null, searchRangeEnd: null, durationMinutes: 60, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "message-1", excerpt: "Finance Council on December 9th" },
    };
    render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [meeting] } })} />);
    expect(screen.getByText("December 9th")).toBeInTheDocument();
    expect(screen.getByLabelText("From the email: December 9th")).toBeInTheDocument();
    expect(screen.getByText("Microsoft Teams").closest(".proposal-detail")?.querySelector("svg")).not.toBeNull();
    const people = screen.getByText(/Joshua Dadeboe/);
    expect(people).toHaveTextContent(/^Joshua Dadeboe, Ana Rivera,? and Smith, Jr\.$/);
    expect(people.closest(".proposal-detail")?.querySelector("svg")).not.toBeNull();
    // Before the meeting is on the calendar, Edit and Dismiss wait in the header's ⋯, with the email excerpt last.
    const card = people.closest("article") as HTMLElement;
    expect(within(card).queryByRole("button", { name: "Dismiss" })).not.toBeInTheDocument();
    expect(within(card).queryByRole("button", { name: "Edit" })).not.toBeInTheDocument();
    // With no action row, the only buttons are the menu and the calendar setup link.
    expect(within(card).getAllByRole("button").map((button) => button.getAttribute("aria-label") ?? button.textContent)).toEqual(["More actions", "Calendar Settings"]);
    fireEvent.click(within(card).getByRole("button", { name: "More actions" }));
    expect(within(card).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Edit", "Dismiss"]);
    // The email's time words open the excerpt they came from, right under the title.
    expect(screen.getByText("December 9th").closest("summary")?.parentElement).toHaveClass("proposal-evidence");
    expect(within(card).getByText("Finance Council").nextElementSibling).toHaveClass("proposal-evidence");
    // The disclosure uses the app's chevron rather than the browser's triangle.
    expect(card.querySelector(".proposal-evidence > summary > svg.proposal-evidence-chevron")).not.toBeNull();
  });

  it("names the user as you, last, among a meeting's people", () => {
    expect(participantsText(["jody@example.com", "Marek Hajn"], ["Jody@Example.com"])).toBe("Marek Hajn and you");
    expect(participantsText(["Me <jody@example.com>", "Marek Hajn", "Ana Rivera"], ["jody@example.com"])).toBe("Marek Hajn, Ana Rivera, and you");
    expect(participantsText(["Marek Hajn"], ["jody@example.com"])).toBe("Marek Hajn");
    // A meeting with only the user names no one.
    expect(participantsText(["jody@example.com"], ["jody@example.com"])).toBe("");
    // The AI may name the user as the conversation does, without an address.
    expect(participantsText(["Carol Vance", "Sam Rivera"], ["jody@example.com"], ["sam rivera"])).toBe("Carol Vance and you");
    // A bare name only matches a whole name; an address is matched by address alone.
    expect(participantsText(["Sam Riveras", "sam.rivera@other.example"], ["jody@example.com"], ["Sam Rivera"])).toBe("Sam Riveras and sam.rivera@other.example");
  });

  it("learns the user's names from their own addresses in the conversation", () => {
    expect(ownNamesIn([
      { sender: "Carol Vance <carolyn@example.com>", recipients: ["Sam Rivera <JODY@example.com>"], cc: ["Sam <sam@example.com>"] },
      { sender: "jody@example.com", recipients: ["Carol Vance <carolyn@example.com>"] },
      { sender: "Sam R. <jody@example.com>", recipients: [] },
    ], ["jody@example.com"])).toEqual(["Sam Rivera", "Sam R."]);
  });

  it("says what a suggestion may have wrong, from the AI's note or what the app can tell", () => {
    const meeting = { type: "meeting" as const, intent: "schedule", title: "Plan", participants: [], location: null, rawTimeLanguage: "December",
      normalizedStart: null, normalizedEnd: null, searchRangeStart: null, searchRangeEnd: null, durationMinutes: null, timeZone: null,
      confidence: 0.5, evidence: taskProposal.evidence };
    expect(uncertaintyNote({ ...meeting, uncertain: "Unclear which week" })).toBe("Unclear which week");
    expect(uncertaintyNote(meeting)).toBe("Length not stated");
    expect(uncertaintyNote({ ...meeting, durationMinutes: 45 })).toBe("Some details may be wrong");
    expect(uncertaintyNote({ ...meeting, confidence: 0.9, uncertain: "Unclear which week" })).toBeNull();
    expect(uncertaintyNote({ ...taskProposal, dueKind: "datetime", dueValue: "2026-12-01T10:00:00", timeZone: null })).toBe("Time zone not stated");
  });

  it("renders an open-ended range meeting as a follow-up task due tomorrow without a second Find Times", async () => {
    const meeting: MeetingProposal = {
      type: "meeting", intent: "schedule", title: "Joint event planning with Marek Hajn", participants: ["Marek Hajn", "you@example.com"], location: null,
      rawTimeLanguage: "sometime in December", normalizedStart: null, normalizedEnd: null,
      searchRangeStart: null, searchRangeEnd: null, durationMinutes: null, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "message-1", excerpt: "send a few December times" },
    };
    const onReview = vi.fn();
    render(<ThreadAssist {...props({ ownEmails: ["you@example.com"], suggestions: { requested: true, proposals: [meeting], onReview }, scheduling: { calendarConnected: true } })} />);
    expect(screen.getByText("Task")).toBeInTheDocument();
    expect(screen.getByText("Schedule: Joint event planning with Marek Hajn")).toBeInTheDocument();
    expect(screen.getByText("Asked for \u201csometime in December\u201d \u00b7 Due Tomorrow")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Find Times" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    expect(screen.queryByRole("menuitem", { name: "Remind Me" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Add Task…" }));
    const firstCall = onReview.mock.calls[0];
    if (!firstCall) throw new Error("expected onReview to be called");
    const [index, task, intent] = firstCall;
    expect(index).toBe(0);
    expect(intent).toBe("accept");
    const tomorrow = new Date();
    tomorrow.setDate(tomorrow.getDate() + 1);
    expect(task).toMatchObject({ type: "task", title: "Schedule: Joint event planning with Marek Hajn", dueKind: "date", evidence: meeting.evidence });
    expect(task.dueValue).toBe(`${tomorrow.getFullYear()}-${String(tomorrow.getMonth() + 1).padStart(2, "0")}-${String(tomorrow.getDate()).padStart(2, "0")}`);
    expect(scheduleFollowUpTask(meeting, new Date(2026, 11, 31)).dueValue).toBe("2027-01-01");
    expect(scheduleFollowUpTask({ ...meeting, title: "Schedule kickoff" }, new Date(2026, 11, 31)).title).toBe("Schedule kickoff");
    expect(scheduleFollowUpTask({ ...meeting, rawTimeLanguage: " — " }, new Date(2026, 11, 31)).notes).toBeNull();
  });

  it("offers Remind Me on a concrete-time meeting still to be arranged, as a task due tomorrow for review", async () => {
    const start = new Date(Date.now() + 26 * 3_600_000).toISOString();
    const meeting: MeetingProposal = {
      type: "meeting", intent: "schedule", title: "Joint event planning with Marek Hajn", participants: ["Marek Hajn", "you@example.com"], location: null,
      rawTimeLanguage: "Thursday at 3", normalizedStart: start, normalizedEnd: new Date(Date.parse(start) + 30 * 60_000).toISOString(),
      searchRangeStart: null, searchRangeEnd: null, durationMinutes: 30, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "message-1", excerpt: "Thursday at 3?" },
    };
    vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const onReview = vi.fn();
    render(<ThreadAssist {...props({ ownEmails: ["you@example.com"], suggestions: { requested: true, proposals: [meeting], onReview }, scheduling: { calendarConnected: true } })} />);
    expect(screen.getByText("Marek Hajn and you")).toBeInTheDocument();
    // A less common choice than checking the proposed time, so it waits in ⋯ beside Edit and Dismiss.
    expect(screen.queryByRole("button", { name: "Remind Me" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Remind Me" }));
    const firstCall = onReview.mock.calls[0];
    if (!firstCall) throw new Error("expected onReview to be called");
    const [index, task, intent] = firstCall;
    // Not a listed suggestion, so adding it leaves the meeting card in place.
    expect(index).toBe(-1);
    expect(intent).toBe("accept");
    const tomorrow = new Date();
    tomorrow.setDate(tomorrow.getDate() + 1);
    expect(task).toMatchObject({ type: "task", title: "Reply with times: Joint event planning with Marek Hajn", dueKind: "date", evidence: meeting.evidence });
    expect(task.dueValue).toBe(`${tomorrow.getFullYear()}-${String(tomorrow.getMonth() + 1).padStart(2, "0")}-${String(tomorrow.getDate()).padStart(2, "0")}`);
    expect(reminderTask(meeting, new Date(2026, 11, 31)).dueValue).toBe("2027-01-01");
  });

  it("explains unreadable provider output in plain language and keeps the details available", () => {
    const onRun = vi.fn();
    render(<ThreadAssist {...props({ onRun, error: "The AI provider returned malformed thread brief JSON" })} />);

    expect(screen.getByRole("alert")).toHaveTextContent("The AI's response couldn't be read. Try again, or choose a different model in AI settings.");
    expect(screen.getByText("The AI provider returned malformed thread brief JSON")).toBeInTheDocument();
    expect(within(screen.getByRole("alert")).getByRole("group")).toHaveTextContent("Technical details");
    expect(screen.queryByRole("button", { name: "Get Brief" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Try Again" }));
    expect(onRun).toHaveBeenCalledWith(false);
  });

  it("offers Try Again without redundant technical details when output space runs out", () => {
    const onRun = vi.fn();
    const message = "The AI model ran out of output space before answering. Try again, or choose a model that reasons less.";
    render(<ThreadAssist {...props({ onRun, error: message })} />);

    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent(message);
    expect(within(alert).queryByText("Technical details")).not.toBeInTheDocument();
    expect(within(alert).queryByRole("group")).not.toBeInTheDocument();
    fireEvent.click(within(alert).getByRole("button", { name: "Try Again" }));
    expect(onRun).toHaveBeenCalledWith(false);
  });

  it("forces a refresh when retrying a failed refresh of a fresh brief", () => {
    const onRun = vi.fn();
    const message = "The AI model ran out of output space before answering. Try again, or choose a model that reasons less.";
    render(<ThreadAssist {...props({ detail: summarized, suggestions: { requested: true }, onRun, error: message })} />);

    fireEvent.click(within(screen.getByRole("alert")).getByRole("button", { name: "Try Again" }));
    expect(onRun).toHaveBeenCalledWith(true);
  });

  it("renders and copies a single takeaway as a paragraph, retaining lists for multiple takeaways", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const single = { ...summarized, thread: { ...summarized.thread, summary: "• Please reply by Friday." } };
    const { rerender } = render(<ThreadAssist {...props({ detail: single })} />);
    expect(screen.getByText("Please reply by Friday.").tagName).toBe("P");
    expect(screen.queryByRole("list")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Copy brief" }));
    expect(writeText).toHaveBeenCalledWith("Please reply by Friday.");
    await screen.findByRole("button", { name: "Copied brief" });
    rerender(<ThreadAssist {...props({ detail: summarized })} />);
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
  });

  it("offers no copy action before a brief exists", () => {
    render(<ThreadAssist {...props()} />);
    expect(screen.queryByRole("button", { name: "Copy brief" })).not.toBeInTheDocument();
  });

  it("copies the brief to the clipboard and confirms it until the brief changes", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const bulleted: ThreadDetail = {
      ...summarized,
      thread: { ...summarized.thread, summary: "- The client needs the website.\n• Due Friday." },
    };
    const { rerender } = render(<ThreadAssist {...props({ detail: bulleted })} />);

    fireEvent.click(screen.getByRole("button", { name: "Copy brief" }));

    expect(writeText).toHaveBeenCalledWith("- The client needs the website.\n- Due Friday.");
    expect(await screen.findByRole("button", { name: "Copied brief" })).toBeInTheDocument();

    rerender(<ThreadAssist {...props({ detail: summarized })} />);
    expect(screen.getByRole("button", { name: "Copy brief" })).toBeInTheDocument();
  });

  it("reports when the brief cannot be copied", async () => {
    const writeText = vi.fn().mockRejectedValue(new Error("clipboard unavailable"));
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<ThreadAssist {...props({ detail: summarized })} />);

    fireEvent.click(screen.getByRole("button", { name: "Copy brief" }));

    expect(await screen.findByRole("status")).toHaveTextContent("Could not copy brief");
    expect(screen.getByRole("button", { name: "Copy brief" })).toBeInTheDocument();
  });

  it("stays read-only: no text entry or pickers in the AI section", () => {
    render(<ThreadAssist {...props({ detail: summarized, suggestions: { requested: true, proposals: [taskProposal] } })} />);
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    expect(screen.queryByRole("combobox")).not.toBeInTheDocument();
  });

  it("renders a meeting suggestion's range as a task card, keeping the AI section free of Find Times and text entry", async () => {
    const meeting: ActionProposal = {
      type: "meeting", intent: "schedule", title: "Website kickoff", participants: [], location: null,
      rawTimeLanguage: "next week", normalizedStart: null, normalizedEnd: null,
      searchRangeStart: null, searchRangeEnd: null, durationMinutes: 30, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "message-1", excerpt: "Let's meet next week." },
    };
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    const findTimes = vi.spyOn(mailClient, "findTimes");
    render(<ThreadAssist {...props({ detail: summarized, suggestions: { requested: true, proposals: [taskProposal, meeting] }, scheduling: { calendarConnected: true } })} />);

    // No Find Times, chips, text entry, or calendar check here; the header's
    // Find Times reuses the meeting's range instead.
    expect(screen.queryByRole("button", { name: "Find Times" })).not.toBeInTheDocument();
    expect(screen.getByText("Schedule: Website kickoff")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Add Task…" })).toHaveLength(2);
    expect(screen.queryByRole("button", { name: "Afternoons" })).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    expect(find).not.toHaveBeenCalled();
    expect(findTimes).not.toHaveBeenCalled();
  });

  describe("scheduling sessions from suggestions", () => {
    const day = (offset: number) => new Date(Date.now() + offset * 86_400_000);
    const rangeMeeting = (title: string): MeetingProposal => ({
      type: "meeting", intent: "schedule", title, participants: [], location: null, rawTimeLanguage: "next week",
      normalizedStart: null, normalizedEnd: null, searchRangeStart: day(4).toISOString(), searchRangeEnd: day(9).toISOString(),
      durationMinutes: 45, timeZone: null, confidence: 0.9, evidence: { sourceMessageId: "message-1", excerpt: "Let's meet next week." },
    });
    // The guarded start the app provides, so the revision behavior below
    // is the shared session's, not the mock's.
    const seeding = () => vi.fn((proposal: MeetingProposal) => ensureMeetingSession(
      threadSessionKey(detail.thread.id), proposal,
      { title: proposal.title, location: proposal.location, sourceMessageId: proposal.evidence.sourceMessageId, people: conversationPeople(detail.messages, []) },
      new Date(), 30,
    ));
    const availability = () => {
      const target = document.createElement("section");
      target.id = AVAILABILITY_SECTION_ID;
      target.innerHTML = '<input type="checkbox" disabled aria-label="past"><input type="checkbox" aria-label="first open">';
      document.body.append(target);
      return target;
    };

    it("starts the session once for a booking-link range meeting, focuses Availability, and lets a second meeting take over", async () => {
      const first: MeetingProposal = { ...rangeMeeting("Planning"), rawTimeLanguage: "book a time here", evidence: { sourceMessageId: "message-1", excerpt: "Please book a time here." } };
      const second: MeetingProposal = { ...rangeMeeting("Planning review"), rawTimeLanguage: "book a time here", evidence: { sourceMessageId: "message-1", excerpt: "Please book a time here." } };
      const bookingDetail = { ...detail, messages: [{ ...firstMessage, bodyHtml: '<p><a href="https://appointments.example.org/planning">Book a time here</a></p>', bodyText: "Please book a time here." }] };
      const onFindTimes = seeding();
      const target = availability();
      try {
        render(<ThreadAssist {...props({ detail: bookingDetail, suggestions: { requested: true, proposals: [first, second] }, scheduling: { calendarConnected: true, threadId: detail.thread.id, onFindTimes } })} />);
        const [firstOffer, secondOffer] = screen.getAllByRole("button", { name: "Offer my own times" });
        if (!firstOffer || !secondOffer) throw new Error("expected two offer buttons");
        fireEvent.click(firstOffer);
        fireEvent.click(secondOffer);
        const [firstButton, secondButton] = screen.getAllByRole("button", { name: "Find Times" });
        if (!firstButton || !secondButton) throw new Error("expected two Find Times buttons");
        fireEvent.click(firstButton);
        expect(onFindTimes).toHaveBeenCalledWith(first);
        await waitFor(() => expect(within(target).getByRole("checkbox", { name: "first open" })).toHaveFocus());
        const started = readSchedulingSession(threadSessionKey(detail.thread.id));
        expect(started).toMatchObject({ revision: 1, source: { kind: "suggestion", proposalKey: meetingProposalKey(first) }, meeting: { proposalKey: meetingProposalKey(first) } });
        expect(started?.plan.query?.kind).toBe("range");
        expect(started?.plan.durationMinutes).toBe(45);
        // Pressing again with the same meeting changes nothing.
        fireEvent.click(firstButton);
        expect(readSchedulingSession(threadSessionKey(detail.thread.id))?.revision).toBe(1);
        // A second meeting takes the session over.
        fireEvent.click(secondButton);
        const takeover = readSchedulingSession(threadSessionKey(detail.thread.id));
        expect(takeover).toMatchObject({ revision: 2, source: { kind: "suggestion", proposalKey: meetingProposalKey(second) } });
        await waitFor(() => expect(within(target).getByRole("checkbox", { name: "first open" })).toHaveFocus());
      } finally { target.remove(); }
    });

    it("keeps its own check for exact, announced, dated, and undated meetings", async () => {
      const future = day(3).toISOString();
      const exact: MeetingProposal = { ...rangeMeeting("Exact"), normalizedStart: future, normalizedEnd: new Date(Date.parse(future) + 30 * 60_000).toISOString(), searchRangeStart: null, searchRangeEnd: null };
      const announced: MeetingProposal = { ...exact, intent: "attend", title: "Announced" };
      const dated: MeetingProposal = { ...rangeMeeting("Dated"), normalizedStart: null, searchRangeStart: null, searchRangeEnd: null, eventDate: `${day(5).getFullYear()}-${String(day(5).getMonth() + 1).padStart(2, "0")}-${String(day(5).getDate()).padStart(2, "0")}` };
      const undated: MeetingProposal = { ...rangeMeeting("Undated"), intent: "attend", searchRangeStart: null, searchRangeEnd: null };
      vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
      render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [exact, announced, dated, undated] }, scheduling: { calendarConnected: true } })} />);
      expect(screen.queryByRole("button", { name: "Find Times" })).not.toBeInTheDocument();
      expect(screen.getAllByRole("group", { name: "Schedule" })).toHaveLength(4);
      expect(await screen.findAllByText("You’re free")).toHaveLength(2);
    });

    it("sends Find Other Times to the shared session and keeps the check here", async () => {
      const start = new Date(Date.now() + 26 * 3_600_000).toISOString();
      const meeting: MeetingProposal = {
        type: "meeting", intent: "schedule", title: "Budget review", participants: [], location: null, rawTimeLanguage: "Thursday at 3",
        normalizedStart: start, normalizedEnd: new Date(Date.parse(start) + 30 * 60_000).toISOString(),
        searchRangeStart: null, searchRangeEnd: null, durationMinutes: 30, timeZone: "America/New_York", confidence: 0.9,
        evidence: { sourceMessageId: "message-1", excerpt: "Thursday at 3" },
      };
      vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
      vi.spyOn(mailClient, "listOfferedHolds").mockResolvedValue([]);
      const target = availability();
      try {
        render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [meeting] }, scheduling: { calendarConnected: true, threadId: detail.thread.id } })} />);
        expect(await screen.findByText("You’re free")).toBeInTheDocument();
        fireEvent.click(screen.getByRole("button", { name: "Find Other Times" }));
        await waitFor(() => expect(within(target).getByRole("checkbox", { name: "first open" })).toHaveFocus());
        const session = readSchedulingSession(threadSessionKey(detail.thread.id));
        expect(session).toMatchObject({ source: { kind: "suggestion", proposalKey: meetingProposalKey(meeting) } });
        expect(session?.plan.query?.kind).toBe("range");
        expect(session?.plan.durationMinutes).toBe(30);
        expect(screen.getByText("You’re free")).toBeInTheDocument();
      } finally { target.remove(); }
    });

    it("sends Find New Times to the shared session when the time has passed", async () => {
      const start = new Date(Date.now() - 26 * 3_600_000).toISOString();
      const meeting: MeetingProposal = {
        type: "meeting", intent: "schedule", title: "Budget review", participants: [], location: null, rawTimeLanguage: "Thursday at 3",
        normalizedStart: start, normalizedEnd: new Date(Date.parse(start) + 30 * 60_000).toISOString(),
        searchRangeStart: null, searchRangeEnd: null, durationMinutes: 30, timeZone: "America/New_York", confidence: 0.9,
        evidence: { sourceMessageId: "message-1", excerpt: "Thursday at 3" },
      };
      vi.spyOn(mailClient, "listOfferedHolds").mockResolvedValue([]);
      const target = availability();
      try {
        render(<ThreadAssist {...props({ suggestions: { requested: true, proposals: [meeting] }, scheduling: { calendarConnected: true, threadId: detail.thread.id } })} />);
        expect(await screen.findByText("That time has already passed.")).toBeInTheDocument();
        fireEvent.click(screen.getByRole("button", { name: "Find New Times" }));
        await waitFor(() => expect(within(target).getByRole("checkbox", { name: "first open" })).toHaveFocus());
        const session = readSchedulingSession(threadSessionKey(detail.thread.id));
        expect(session?.plan.query?.kind).toBe("range");
        expect(session?.plan.durationMinutes).toBe(30);
      } finally { target.remove(); }
    });
  });
});
