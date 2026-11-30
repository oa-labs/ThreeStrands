import { useCallback, useEffect, useMemo, useState } from "react";
import { mailClient } from "./data/client";
import type { ReaderMessageBody, ThreadDetail } from "./domain";
import { errorMessage } from "./errors";

type Outcome = { body: ReaderMessageBody } | { error: string };
type BodyReads = {
  threadId: string | null;
  pending: string | null;
  outcomes: ReadonlyMap<string, Outcome>;
};

export function useReaderMessageBodies(headers: ThreadDetail | null, orderedIds: readonly string[]) {
  const threadId = headers?.thread.id ?? null;
  const [reads, setReads] = useState<BodyReads>(() => ({ threadId, pending: null, outcomes: new Map() }));
  if (reads.threadId !== threadId) {
    setReads({ threadId, pending: null, outcomes: new Map() });
  }

  const next = reads.threadId === threadId && !reads.pending
    ? orderedIds.find((id) => !reads.outcomes.has(id))
    : undefined;
  useEffect(() => {
    if (!next) return;
    setReads((current) => current === reads ? { ...current, pending: next } : current);
  }, [next, reads]);

  const pending = reads.threadId === threadId ? reads.pending : null;
  useEffect(() => {
    if (!threadId || !pending) return;
    let cancelled = false;
    const finish = (outcome: Outcome) => {
      if (cancelled) return;
      setReads((current) => current.threadId === threadId && current.pending === pending
        ? { ...current, pending: null, outcomes: new Map(current.outcomes).set(pending, outcome) }
        : current);
    };
    void mailClient.getReaderMessageBody(threadId, pending).then(
      (body) => finish({ body }),
      (reason: unknown) => finish({ error: errorMessage(reason) }),
    );
    return () => { cancelled = true; };
  }, [threadId, pending]);

  const detail = useMemo(() => {
    if (!headers || reads.threadId !== threadId || !reads.outcomes.size) return headers;
    const messages = headers.messages.map((message) => {
      const outcome = reads.outcomes.get(message.id);
      return message.bodyPending && outcome && "body" in outcome
        ? { ...message, ...outcome.body, bodyPending: false }
        : message;
    });
    return { ...headers, messages };
  }, [headers, reads.threadId, reads.outcomes, threadId]);

  const retry = useCallback((messageId: string) => {
    setReads((current) => {
      const outcome = current.outcomes.get(messageId);
      if (!outcome || !("error" in outcome)) return current;
      const outcomes = new Map(current.outcomes);
      outcomes.delete(messageId);
      return { ...current, outcomes };
    });
  }, []);

  return { detail, outcomes: reads.outcomes, retry };
}
