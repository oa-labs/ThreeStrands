import { describe, expect, it } from "vitest";
import {
  conversationLabelGroups,
  formatLabelName,
  isManageableLabel,
  labelCapabilities,
  labelIdsForConversationDisplay,
  openMailboxSystemLabelIds,
  sortLabelIdsForDisplay,
} from "./labels";

describe("formatLabelName", () => {
  it("strips the CATEGORY_ prefix from Gmail's system category labels", () => {
    expect(formatLabelName({ name: "CATEGORY_UPDATES" })).toBe("UPDATES");
    expect(formatLabelName({ name: "CATEGORY_SOCIAL" })).toBe("SOCIAL");
    expect(formatLabelName({ name: "CATEGORY_PROMOTIONS" })).toBe("PROMOTIONS");
    expect(formatLabelName({ name: "CATEGORY_FORUMS" })).toBe("FORUMS");
    expect(formatLabelName({ name: "CATEGORY_PERSONAL" })).toBe("PERSONAL");
  });

  it("leaves other label names untouched", () => {
    expect(formatLabelName({ name: "INBOX" })).toBe("INBOX");
    expect(formatLabelName({ name: "Work" })).toBe("Work");
  });
});

describe("sortLabelIdsForDisplay", () => {
  it("puts INBOX first, category labels next, then other labels in their original order", () => {
    const ids = ["important-clients", "CATEGORY_PERSONAL", "INBOX", "STARRED", "CATEGORY_UPDATES"];
    expect(sortLabelIdsForDisplay(ids)).toEqual([
      "INBOX",
      "CATEGORY_PERSONAL",
      "CATEGORY_UPDATES",
      "important-clients",
      "STARRED",
    ]);
  });

  it("is a no-op when there's no INBOX or category label", () => {
    const ids = ["work", "family"];
    expect(sortLabelIdsForDisplay(ids)).toEqual(["work", "family"]);
  });

  it("handles an empty list", () => {
    expect(sortLabelIdsForDisplay([])).toEqual([]);
  });
});

describe("labelIdsForConversationDisplay", () => {
  it("hides message-level state while retaining conversation labels", () => {
    expect(labelIdsForConversationDisplay([
      "SENT",
      "client",
      "STARRED",
      "INBOX",
      "UNREAD",
      "CATEGORY_PERSONAL",
      "DRAFT",
      "IMPORTANT",
    ])).toEqual(["INBOX", "CATEGORY_PERSONAL", "client", "IMPORTANT"]);
  });
});

describe("isManageableLabel", () => {
  it("includes every user label", () => {
    expect(isManageableLabel({ id: "Label_1", kind: "user" })).toBe(true);
  });

  it("includes system labels without a dedicated control, like categories and IMPORTANT", () => {
    expect(isManageableLabel({ id: "CATEGORY_UPDATES", kind: "system" })).toBe(true);
    expect(isManageableLabel({ id: "CATEGORY_PERSONAL", kind: "system" })).toBe(true);
    expect(isManageableLabel({ id: "IMPORTANT", kind: "system" })).toBe(true);
  });

  it("excludes folder labels: a mailbox a conversation lives in is a location, not a toggle", () => {
    expect(isManageableLabel({ id: "folder:Folders/Projects", kind: "folder" })).toBe(false);
    // Even a folder whose id happens to match nothing special stays out.
    expect(isManageableLabel({ id: "anything", kind: "folder" })).toBe(false);
  });

  it("keeps IMAP label folders (kind user) manageable like any user label", () => {
    expect(isManageableLabel({ id: "lf:Clients", kind: "user" })).toBe(true);
  });

  it("excludes system labels that already have a dedicated control elsewhere", () => {
    for (const id of ["INBOX", "SENT", "DRAFT", "TRASH", "SPAM", "UNREAD", "STARRED", "CHAT"]) {
      expect(isManageableLabel({ id, kind: "system" })).toBe(false);
    }
  });
});

describe("conversationLabelGroups", () => {
  const catalog = [
    { id: "INBOX", name: "Inbox", kind: "system" as const },
    { id: "CATEGORY_PERSONAL", name: "CATEGORY_PERSONAL", kind: "system" as const },
    { id: "Label_1", name: "Todo", kind: "user" as const },
    { id: "Label_2", name: "Personal", kind: "user" as const },
  ];

  it("separates system labels from user labels, formatting both by name", () => {
    const result = conversationLabelGroups(["INBOX", "CATEGORY_PERSONAL", "Label_1", "Label_2"], catalog);
    expect(result.systemLabelNames).toEqual(["Inbox", "PERSONAL"]);
    expect(result.userLabels).toEqual([
      { id: "Label_1", name: "Todo", kind: "user" },
      { id: "Label_2", name: "Personal", kind: "user" },
    ]);
  });

  it("drops an unresolved opaque user-label id instead of flashing it, matching a thread with no user labels", () => {
    for (const labelIds of [["INBOX", "Label_99"], ["INBOX"]]) {
      const result = conversationLabelGroups(labelIds, catalog);
      expect(result.systemLabelNames).toEqual(["Inbox"]);
      expect(result.userLabels).toEqual([]);
    }
  });

  it("falls back to the raw id for an unresolved non-opaque id", () => {
    const result = conversationLabelGroups(["some-custom-id"], catalog);
    expect(result.systemLabelNames).toEqual(["some-custom-id"]);
    expect(result.userLabels).toEqual([]);
  });

  it("shows IMAP label folders as user labels and folders as plain context, by display name", () => {
    const imap = [
      ...catalog,
      { id: "lf:Clients", name: "Clients", kind: "user" as const },
      { id: "folder:Folders/Projects", name: "Folders/Projects", kind: "folder" as const },
    ];
    const result = conversationLabelGroups(["INBOX", "lf:Clients", "folder:Folders/Projects"], imap);
    expect(result.userLabels).toEqual([{ id: "lf:Clients", name: "Clients", kind: "user" }]);
    expect(result.systemLabelNames).toEqual(["Inbox", "Folders/Projects"]);
  });

  it("drops unresolved IMAP dynamic ids instead of flashing them, like opaque Gmail ids", () => {
    for (const labelIds of [["INBOX", "lf:Clients"], ["INBOX", "folder:Folders/Projects"], ["INBOX", "LF:Clients"]]) {
      const result = conversationLabelGroups(labelIds, catalog);
      expect(result.systemLabelNames).toEqual(["Inbox"]);
      expect(result.userLabels).toEqual([]);
    }
    const noCatalog = conversationLabelGroups(["INBOX", "lf:Clients"], undefined);
    expect(noCatalog.systemLabelNames).toEqual(["INBOX"]);
  });

  it("handles a missing catalog by falling back to raw system ids", () => {
    const result = conversationLabelGroups(["INBOX", "Label_1"], undefined);
    expect(result.systemLabelNames).toEqual(["INBOX"]);
    expect(result.userLabels).toEqual([]);
  });

  it("omits the given system label ids while keeping the rest, matched by id not display name", () => {
    const result = conversationLabelGroups(
      ["INBOX", "CATEGORY_PERSONAL", "Label_1"],
      catalog,
      openMailboxSystemLabelIds("inbox"),
    );
    expect(result.systemLabelNames).toEqual(["PERSONAL"]);
    expect(result.userLabels).toEqual([{ id: "Label_1", name: "Todo", kind: "user" }]);
    // A catalog that renames INBOX still omits it, because the id is what matches.
    const renamed = [{ id: "INBOX", name: "Your Inbox", kind: "system" as const }];
    expect(conversationLabelGroups(["INBOX"], renamed, ["INBOX"]).systemLabelNames).toEqual([]);
  });
});

describe("openMailboxSystemLabelIds", () => {
  it("names the system label of the folder currently open", () => {
    expect(openMailboxSystemLabelIds("inbox")).toEqual(["INBOX"]);
    expect(openMailboxSystemLabelIds("split")).toEqual(["INBOX"]);
    expect(openMailboxSystemLabelIds("sent")).toEqual(["SENT"]);
    expect(openMailboxSystemLabelIds("trash")).toEqual(["TRASH"]);
    expect(openMailboxSystemLabelIds("drafts")).toEqual(["DRAFT"]);
  });

  it("omits nothing for mailboxes with no single system label", () => {
    expect(openMailboxSystemLabelIds("allMail")).toEqual([]);
    expect(openMailboxSystemLabelIds("snoozed")).toEqual([]);
    expect(openMailboxSystemLabelIds("outbox")).toEqual([]);
  });

  it("never omits SPAM, the only place the eyebrow says a conversation is spam", () => {
    const spamLabels = [{ id: "SPAM", name: "SPAM", kind: "system" as const }];
    for (const mailbox of ["inbox", "split", "allMail", "sent", "trash", "drafts", "snoozed", "outbox"] as const) {
      expect(openMailboxSystemLabelIds(mailbox)).not.toContain("SPAM");
      expect(conversationLabelGroups(["SPAM"], spamLabels, openMailboxSystemLabelIds(mailbox)).systemLabelNames).toEqual(["SPAM"]);
    }
  });
});

describe("labelCapabilities", () => {
  it("offers native IMAP label actions without physical folders", () => {
    expect(labelCapabilities("imapNativeLabels")).toEqual({
      canManageFolders: false,
      canManageLabels: true,
      canCreateLabels: true,
      canDeleteLabels: true,
      canRenameLabels: true,
      unavailableReason: null,
    });
  });
  it("allows every label action for Gmail's many-to-many model", () => {
    expect(labelCapabilities("gmailLabels")).toEqual({
      canManageFolders: false,
      canManageLabels: true,
      canCreateLabels: true,
      canDeleteLabels: true,
      canRenameLabels: true,
      unavailableReason: null,
    });
  });

  it("offers all label and folder actions for IMAP label folders", () => {
    expect(labelCapabilities("imapLabelFolders")).toEqual({
      canManageFolders: true,
      canManageLabels: true,
      canCreateLabels: true,
      canDeleteLabels: true,
      canRenameLabels: true,
      unavailableReason: null,
    });
  });

  it("offers folder management and keyword creation and membership", () => {
    expect(labelCapabilities("imapKeywords")).toEqual({
      canManageFolders: true,
      canManageLabels: true,
      canCreateLabels: true,
      canDeleteLabels: false,
      canRenameLabels: false,
      unavailableReason: null,
    });
  });

  it("offers only folder management for accounts without user-label storage", () => {
    const capabilities = labelCapabilities("imapNoUserLabels");
    expect(capabilities.canManageFolders).toBe(true);
    expect(capabilities.canManageLabels).toBe(false);
    expect(capabilities.canRenameLabels).toBe(false);
    expect(capabilities.unavailableReason).toBeTruthy();
    expect(capabilities.unavailableReason).not.toMatch(/gmail/i);
  });

  it("defaults to the permissive Gmail model when the model is unknown (data still loading)", () => {
    expect(labelCapabilities(undefined)).toEqual({
      canManageFolders: false,
      canManageLabels: true,
      canCreateLabels: true,
      canDeleteLabels: true,
      canRenameLabels: true,
      unavailableReason: null,
    });
  });
});
