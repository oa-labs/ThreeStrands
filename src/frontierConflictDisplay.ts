import type { FrontierConflict } from "./FrontierConflictEditor";
import { isDefaultMeetingSummaryInstructions } from "./meetingSummaryInstructions";
import type { DeviceRosterEntry } from "./replicatedSync";

const ENTITY_TYPE_LABELS: Readonly<Record<string, string>> = {
  calendar_account: "Calendar Account",
  calendar_selection: "Calendar Selection",
  mail_account: "Mail Account",
  split_inbox: "Split Inbox",
  task: "Task",
  snippet: "Snippet",
  preferences: "Settings",
  retention: "Mail Retention",
  contact: "Contact",
  contact_group: "Contact Group",
  goal: "Goal",
  signature: "Signature",
  signature_defaults: "Signature Defaults",
  sender_rule: "Muted Sender",
  draft: "Draft",
  note: "Note",
  note_attachment: "Note Attachment",
  task_attachment: "Task Attachment",
  conversation_snooze: "Snoozed Conversation",
  offered_time_hold: "Offered Time Hold",
  sender_confirmation: "Sender Confirmation",
  scheduled_send_summary: "Scheduled Send Summary",
};

const FIELD_LABELS: Readonly<Record<string, string>> = {
  meetingSummaryInstructions: "Meeting Summary Instructions",
  aiFeatures: "AI Features",
  displayName: "Display Name",
  nickname: "Nickname",
  color: "Color",
  name: "Name",
  title: "Title",
  body: "Body",
  notes: "Notes",
  status: "Status",
  kind: "Kind",
  dueValue: "Due Date",
  dueKind: "Due Date Type",
  matchKind: "Match Rule",
  matchValue: "Match Value",
  days: "Retention Days",
  email: "Email",
  provider: "Provider",
  starred: "Starred",
  trashed: "Trashed",
};

function toTitleWords(text: string): string {
  return text
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .replaceAll("_", " ")
    .split(/\s+/)
    .filter(Boolean)
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
    .join(" ");
}

export function formatConflictEntityType(entityType: string): string {
  return ENTITY_TYPE_LABELS[entityType] ?? toTitleWords(entityType);
}

export function formatConflictField(entityType: string, field: string): string {
  if (field === "sortOrder") {
    return entityType === "mail_account" || entityType === "calendar_account"
      ? "Account Order"
      : "List Order";
  }
  return FIELD_LABELS[field] ?? toTitleWords(field);
}

export function formatConflictHeading(
  conflict: FrontierConflict,
  entityLabel?: string | null,
): { title: string; subtitle: string | null } {
  const fieldLabel = formatConflictField(conflict.entityType, conflict.field);
  if (conflict.entityType === "preferences") {
    return { title: fieldLabel, subtitle: "Settings" };
  }
  if (conflict.entityType === "retention") {
    return { title: "Mail Retention", subtitle: fieldLabel };
  }
  const trimmedLabel = entityLabel?.trim();
  const isAccountEntity = conflict.entityType === "calendar_account"
    || conflict.entityType === "mail_account"
    || conflict.entityType === "calendar_selection";
  const resolvedLabel = trimmedLabel || (isAccountEntity && conflict.entityId.includes("@") ? conflict.entityId : "");
  const entityLabelText = formatConflictEntityType(conflict.entityType);
  if (resolvedLabel) {
    return { title: `${entityLabelText}: ${resolvedLabel}`, subtitle: fieldLabel };
  }
  return { title: `${entityLabelText} — ${fieldLabel}`, subtitle: null };
}

export function formatConflictValue(
  conflict: FrontierConflict,
  value: unknown,
): { text: string; mono: boolean } {
  const isMeetingSummary = conflict.entityType === "preferences"
    && conflict.entityId === "portable"
    && conflict.field === "meetingSummaryInstructions";
  if (isMeetingSummary && isDefaultMeetingSummaryInstructions(value)) {
    return { text: "Use default instructions", mono: false };
  }
  if (conflict.field === "sortOrder" && typeof value === "number" && Number.isInteger(value) && value >= 0) {
    return { text: `Position ${value + 1}`, mono: false };
  }
  if (value === null || value === undefined) {
    return { text: "Not set", mono: false };
  }
  if (typeof value === "boolean") {
    return { text: value ? "On" : "Off", mono: false };
  }
  if (typeof value === "string") {
    const isClearableText = (conflict.entityType === "contact" && conflict.field === "location")
      || (conflict.entityType === "mail_account" && conflict.field === "displayName");
    return { text: value === "" ? (isClearableText ? "Cleared by user" : "Empty") : value, mono: false };
  }
  if (typeof value === "number") {
    return { text: String(value), mono: false };
  }
  return { text: JSON.stringify(value), mono: true };
}

export function createConflictDeviceFormatter(
  roster: readonly DeviceRosterEntry[],
  displayName: (device: DeviceRosterEntry) => string,
): (deviceId: string) => { name: string; isSelf: boolean } {
  const counts = new Map<string, number>();
  for (const entry of roster) {
    const name = displayName(entry);
    counts.set(name, (counts.get(name) ?? 0) + 1);
  }
  return (deviceId: string) => {
    const device = roster.find((entry) => entry.deviceId === deviceId);
    if (!device) {
      return { name: `Device ${deviceId.slice(0, 8)}`, isSelf: false };
    }
    const baseName = displayName(device);
    const duplicate = (counts.get(baseName) ?? 0) > 1;
    return {
      name: duplicate ? `${baseName} (${deviceId.slice(0, 8)})` : baseName,
      isSelf: device.isSelf,
    };
  };
}
