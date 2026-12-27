import { describe, expect, it } from "vitest";
import type { FrontierConflict } from "./FrontierConflictEditor";
import {
  createConflictDeviceFormatter,
  formatConflictEntityType,
  formatConflictField,
  formatConflictHeading,
  formatConflictValue,
} from "./frontierConflictDisplay";
import { USE_DEFAULT_MEETING_SUMMARY_INSTRUCTIONS } from "./meetingSummaryInstructions";
import type { DeviceRosterEntry } from "./replicatedSync";

const baseConflict = (overrides: Partial<FrontierConflict> = {}): FrontierConflict => ({
  entityType: "task",
  entityId: "task-1",
  field: "title",
  candidates: [],
  ...overrides,
});

describe("frontierConflictDisplay", () => {
  it("formats known and fallback entity types in Title Case", () => {
    expect(formatConflictEntityType("calendar_account")).toBe("Calendar Account");
    expect(formatConflictEntityType("mail_account")).toBe("Mail Account");
    expect(formatConflictEntityType("split_inbox")).toBe("Split Inbox");
    expect(formatConflictEntityType("preferences")).toBe("Settings");
    expect(formatConflictEntityType("sender_rule")).toBe("Muted Sender");
    expect(formatConflictEntityType("custom_widget")).toBe("Custom Widget");
  });

  it("formats field labels with context for sortOrder and camelCase fallback", () => {
    expect(formatConflictField("calendar_account", "sortOrder")).toBe("Account Order");
    expect(formatConflictField("mail_account", "sortOrder")).toBe("Account Order");
    expect(formatConflictField("split_inbox", "sortOrder")).toBe("List Order");
    expect(formatConflictField("preferences", "meetingSummaryInstructions")).toBe("Meeting Summary Instructions");
    expect(formatConflictField("preferences", "aiFeatures")).toBe("AI Features");
    expect(formatConflictField("task", "customDueDate")).toBe("Custom Due Date");
  });

  it("builds human-readable headings using entity labels or account emails", () => {
    expect(formatConflictHeading(baseConflict({ entityType: "preferences", entityId: "portable", field: "aiFeatures" })))
      .toEqual({ title: "AI Features", subtitle: "Settings" });
    expect(formatConflictHeading(baseConflict({ entityType: "retention", entityId: "mail", field: "days" })))
      .toEqual({ title: "Mail Retention", subtitle: "Retention Days" });
    expect(formatConflictHeading(baseConflict({ entityType: "calendar_account", entityId: "work@example.com", field: "sortOrder" })))
      .toEqual({ title: "Calendar Account: work@example.com", subtitle: "Account Order" });
    expect(formatConflictHeading(baseConflict({ entityType: "split_inbox", entityId: "inbox-1", field: "name" }), "Work"))
      .toEqual({ title: "Split Inbox: Work", subtitle: "Name" });
    expect(formatConflictHeading(baseConflict({ entityType: "task", entityId: "task-1", field: "title" })))
      .toEqual({ title: "Task — Title", subtitle: null });
  });

  it("formats candidate values cleanly without raw JSON for simple types", () => {
    expect(formatConflictValue(baseConflict({ entityType: "calendar_account", field: "sortOrder" }), 2))
      .toEqual({ text: "Position 3", mono: false });
    expect(formatConflictValue(baseConflict({ entityType: "calendar_account", field: "sortOrder" }), -1))
      .toEqual({ text: "-1", mono: false });
    expect(formatConflictValue(baseConflict(), null)).toEqual({ text: "Not set", mono: false });
    expect(formatConflictValue(baseConflict(), undefined)).toEqual({ text: "Not set", mono: false });
    expect(formatConflictValue(baseConflict(), true)).toEqual({ text: "On", mono: false });
    expect(formatConflictValue(baseConflict(), false)).toEqual({ text: "Off", mono: false });
    expect(formatConflictValue(baseConflict(), "")).toEqual({ text: "Empty", mono: false });
    expect(formatConflictValue(baseConflict({ entityType: "contact", field: "location" }), ""))
      .toEqual({ text: "Cleared by user", mono: false });
    expect(formatConflictValue(baseConflict({ entityType: "mail_account", field: "displayName" }), ""))
      .toEqual({ text: "Cleared by user", mono: false });
    expect(formatConflictValue(baseConflict(), "Draft title")).toEqual({ text: "Draft title", mono: false });
    expect(formatConflictValue(baseConflict(), 42)).toEqual({ text: "42", mono: false });
    expect(formatConflictValue(baseConflict({ entityType: "preferences", entityId: "portable", field: "meetingSummaryInstructions" }), USE_DEFAULT_MEETING_SUMMARY_INSTRUCTIONS))
      .toEqual({ text: "Use default instructions", mono: false });
    expect(formatConflictValue(baseConflict({ entityType: "preferences", field: "aiFeatures" }), { a: true }))
      .toEqual({ text: '{"a":true}', mono: true });
  });

  it("appends short device IDs only when roster display names collide", () => {
    const roster: DeviceRosterEntry[] = [
      { deviceId: "aaaa1111-self", status: "active", isSelf: true, label: "MacBook Pro" },
      { deviceId: "bbbb2222-dup1", status: "active", isSelf: false, label: "MacBook Air" },
      { deviceId: "cccc3333-dup2", status: "active", isSelf: false, label: "MacBook Air" },
    ];
    const format = createConflictDeviceFormatter(roster, (device) => device.label || (device.isSelf ? "This device" : "Unlabeled device"));

    expect(format("aaaa1111-self")).toEqual({ name: "MacBook Pro", isSelf: true });
    expect(format("bbbb2222-dup1")).toEqual({ name: "MacBook Air (bbbb2222)", isSelf: false });
    expect(format("cccc3333-dup2")).toEqual({ name: "MacBook Air (cccc3333)", isSelf: false });
    expect(format("dddd4444-unknown")).toEqual({ name: "Device dddd4444", isSelf: false });
  });
});
