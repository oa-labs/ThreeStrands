import type { MessageFilterKind } from "../messageFilters";
import type { Label, SplitInbox, Thread, ThreadPage } from "../domain";
import type { MailClient } from "./clientTypes";

type LabelsSources = {
  labels(): Label[];
  setLabels(next: Label[]): void;
  splitInboxes(): SplitInbox[];
  setSplitInboxes(next: SplitInbox[]): void;
  threads(): Thread[];
  setThreads(next: Thread[]): void;
  visibleSplitInbox(splitInboxId: string): Thread[];
  threadPage(items: Thread[], offset: number, limit: number, filters?: MessageFilterKind[]): ThreadPage;
};

/** In-memory labels and Split Inboxes for the browser demo. */
export function createDemoLabels(sources: LabelsSources): Pick<MailClient,
  | "listLabels" | "createLabel" | "updateLabel" | "deleteLabel" | "listSplitInboxes"
  | "createSplitInbox" | "updateSplitInbox" | "relinkSplitInboxLabel" | "deleteSplitInbox"
  | "reorderSplitInboxes" | "listSplitInboxPage"> {
  return {
    async listLabels() {
      return structuredClone(sources.labels());
    },
    async createLabel(name, _accountId, folder) {
      const normalized = name.trim();
      if (!normalized) throw new Error("Label name is required");
      const label: Label = {
        id: `demo-${crypto.randomUUID()}`,
        name: normalized,
        kind: folder ? "folder" : "user",
        color: null,
      };
      sources.setLabels([...sources.labels(), label]);
      return structuredClone(label);
    },
    async updateLabel(id, name) {
      const label = sources.labels().find((candidate) => candidate.id === id);
      if (!label) throw new Error("Label not found");
      label.name = name.trim();
      return structuredClone(label);
    },
    async deleteLabel(id) {
      sources.setLabels(sources.labels().filter((label) => label.id !== id || label.kind === "system"));
      sources.setThreads(sources.threads().map((thread) => ({
        ...thread,
        labels: thread.labels.filter((labelId) => labelId !== id),
      })));
    },
    async listSplitInboxes() {
      return structuredClone(sources.splitInboxes());
    },
    async createSplitInbox(name, matchKind, matchValue, accountId) {
      const normalizedName = name.trim();
      const normalizedValue = matchValue.trim();
      if (!normalizedName) throw new Error("Split inbox name cannot be empty");
      if (!normalizedValue) throw new Error("Split inbox match value cannot be empty");
      const splitInbox: SplitInbox = {
        id: `demo-${crypto.randomUUID()}`,
        name: normalizedName,
        matchKind,
        matchValue: matchKind === "label" ? normalizedValue : normalizedValue.toLocaleLowerCase(),
        sortOrder: sources.splitInboxes().length,
        createdAt: new Date().toISOString(),
        accountId,
      };
      sources.setSplitInboxes([...sources.splitInboxes(), splitInbox]);
      return structuredClone(splitInbox);
    },
    async updateSplitInbox(id, name) {
      const splitInbox = sources.splitInboxes().find((candidate) => candidate.id === id);
      if (!splitInbox) throw new Error("Split inbox not found");
      const normalizedName = name.trim();
      if (!normalizedName) throw new Error("Split inbox name cannot be empty");
      splitInbox.name = normalizedName;
      return structuredClone(splitInbox);
    },
    async relinkSplitInboxLabel(id, labelId) {
      const splitInbox = sources.splitInboxes().find((item) => item.id === id);
      if (splitInbox?.matchKind !== "label" ||
          !sources.labels().some((label) => label.id === labelId && label.kind === "user")) {
        throw new Error("Choose an available label from this Split Inbox’s account.");
      }
      splitInbox.matchValue = labelId;
      return structuredClone(splitInbox);
    },
    async deleteSplitInbox(id) {
      sources.setSplitInboxes(sources.splitInboxes().filter((candidate) => candidate.id !== id));
    },
    async reorderSplitInboxes(ids) {
      sources.setSplitInboxes(ids
        .map((id, index) => {
          const splitInbox = sources.splitInboxes().find((candidate) => candidate.id === id);
          return splitInbox ? { ...splitInbox, sortOrder: index } : null;
        })
        .filter((splitInbox): splitInbox is SplitInbox => splitInbox !== null));
    },
    async listSplitInboxPage(splitInboxId, offset, limit, filters): Promise<ThreadPage> {
      const items = sources.visibleSplitInbox(splitInboxId);
      return sources.threadPage(items, offset, limit, filters);
    },
  };
}
