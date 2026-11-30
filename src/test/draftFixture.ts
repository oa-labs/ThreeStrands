import type { Draft } from "../correspondence";

/**
 * An empty new draft. Pass the fields a test depends on (at least `id` and
 * `account`) so the assertions can be read against the call site.
 */
export function baseDraft(overrides: Partial<Draft> = {}): Draft {
  return {
    id: "draft-1", revision: 0, account: "me@example.com", mode: "new",
    sourceId: null, threadId: null, replyId: null, references: [],
    to: "", cc: "", bcc: "", subject: "", body: "", attachments: [], updatedAt: 0,
    ...overrides,
  };
}
