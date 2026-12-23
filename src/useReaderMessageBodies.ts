import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { mailClient } from "./data/client";
import type { Message, ReaderMessageBody, ThreadDetail } from "./domain";
import { errorMessage } from "./errors";

// Matches the backend SQLite reader pool size so expanded bodies load in parallel
// without queueing past the available read connections.
const READER_BODY_CONCURRENCY = 4;

type Outcome = { body: ReaderMessageBody } | { error: string };
type BodyReads = {
  threadId: string | null;
  outcomes: ReadonlyMap<string, Outcome>;
};
type MergedCacheEntry = {
  source: Message;
  body: ReaderMessageBody;
  merged: Message;
};

export function useReaderMessageBodies(headers: ThreadDetail | null, orderedIds: readonly string[]) {
  const threadId = headers?.thread.id ?? null;
  const [reads, setReads] = useState<BodyReads>(() => ({ threadId, outcomes: new Map() }));
  if (reads.threadId !== threadId) {
    setReads({ threadId, outcomes: new Map() });
  }
  const inFlightRef = useRef<Set<string>>(new Set());
  const generationRef = useRef(0);
  const mergedRef = useRef<{ threadId: string | null; entries: Map<string, MergedCacheEntry> }>({
    threadId: null,
    entries: new Map(),
  });

  useEffect(() => {
    const inFlight = inFlightRef.current;
    return () => {
      generationRef.current += 1;
      inFlight.clear();
    };
  }, [threadId]);

  useEffect(() => {
    if (!threadId || reads.threadId !== threadId) return;
    const firstId = orderedIds[0];
    if (!firstId) return;
    const firstSettled = reads.outcomes.has(firstId);
    const limit = firstSettled ? READER_BODY_CONCURRENCY : 1;
    const candidates = firstSettled ? orderedIds : [firstId];
    const inFlight = inFlightRef.current;
    const generation = generationRef.current;

    for (const id of candidates) {
      if (inFlight.size >= limit) break;
      if (reads.outcomes.has(id) || inFlight.has(id)) continue;
      inFlight.add(id);
      const finish = (outcome: Outcome) => {
        if (generationRef.current !== generation) return;
        inFlight.delete(id);
        setReads((current) => current.threadId === threadId
          ? { ...current, outcomes: new Map(current.outcomes).set(id, outcome) }
          : current);
      };
      void mailClient.getReaderMessageBody(threadId, id).then(
        (body) => finish({ body }),
        (reason: unknown) => finish({ error: errorMessage(reason) }),
      );
    }
  }, [threadId, orderedIds, reads]);

  const detail = useMemo(() => {
    if (!headers || reads.threadId !== threadId || !reads.outcomes.size) return headers;
    if (mergedRef.current.threadId !== threadId) {
      mergedRef.current = { threadId, entries: new Map() };
    }
    const entries = mergedRef.current.entries;
    const messages = headers.messages.map((message) => {
      const outcome = reads.outcomes.get(message.id);
      if (!message.bodyPending || !outcome || !("body" in outcome)) return message;
      const cached = entries.get(message.id);
      if (cached && cached.source === message && cached.body === outcome.body) return cached.merged;
      const merged: Message = { ...message, ...outcome.body, bodyPending: false };
      entries.set(message.id, { source: message, body: outcome.body, merged });
      return merged;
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
