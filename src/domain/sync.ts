export type ThreadMutation =
  | { kind: "archive"; threadId: string; value: boolean }
  | { kind: "trash"; threadId: string; value: boolean }
  | { kind: "spam"; threadId: string; value: boolean }
  | { kind: "read"; threadId: string; value: boolean }
  | { kind: "star"; threadId: string; value: boolean }
  | { kind: "label"; threadId: string; labelId: string; value: boolean };

export type SyncStatus = {
  state: "idle" | "syncing" | "offline" | "error";
  lastSuccessfulSync: string | null;
  cursor: string | null;
  pendingMutations: number;
  failedMutations: FailedMutation[];
  quarantinedMessages: QuarantinedMessage[];
  error: string | null;
  /** Accounts whose latest check for new mail failed. Failed queued actions are not included. */
  fetchErrors?: AccountSyncError[];
};

export type AccountSyncError = {
  accountId: string;
  error: string;
};

/** Messages of one conversation set aside for the same reason. */
export type QuarantinedMessage = {
  /** One of the messages, named when it is the only one. */
  messageId: string;
  threadId: string;
  error: string;
  /** When the most recent of these messages was first set aside. */
  createdAt: string;
  messageCount: number;
};

/// Reported once at startup only when the local cache had to be recovered
/// (restored from a backup, or recreated fresh) — see `db::open_with_recovery`
/// on the Rust side. `null` (from `recoveryStatus()`) means the database
/// opened normally and no recovery happened.
export type RecoveryStatus =
  | { kind: "restoredFromBackup"; corruptPath: string | null; backupPath: string }
  | { kind: "freshDatabase"; corruptPath: string | null };

export type FailedMutation = {
  id: string;
  kind: ThreadMutation["kind"];
  threadId: string;
  attempts: number;
  error: string;
  createdAt: string;
};
