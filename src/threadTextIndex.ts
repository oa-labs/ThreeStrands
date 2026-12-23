import { useMemo, useRef } from "react";
import type { Message } from "./domain";
import { htmlToPlainText } from "./htmlPlainText";
import {
  buildThreadTextIndexFromEntries,
  EMPTY_PRIOR_THREAD_TEXT,
  tokenizeMessageText,
  type IndexedMessageText,
  type PriorThreadText,
  type ThreadTextIndex,
} from "./quotedHistory";
import { decodeHtmlEntities } from "./SafeMessage";

type TextMessage = Pick<Message, "bodyText" | "bodyHtml">;

const EMPTY_ENTRY = tokenizeMessageText("");
const messageEntryCache = new WeakMap<TextMessage, IndexedMessageText>();

function isNonEmptyMessage(message: TextMessage): boolean {
  return Boolean(message.bodyText.trim() || message.bodyHtml.trim());
}

function entryForMessage(message: TextMessage): IndexedMessageText {
  const cached = messageEntryCache.get(message);
  if (cached) return cached;
  const entry = isNonEmptyMessage(message)
    ? tokenizeMessageText(message.bodyText.trim()
      ? decodeHtmlEntities(message.bodyText)
      : htmlToPlainText(message.bodyHtml, { whitespace: "collapse" }))
    : EMPTY_ENTRY;
  messageEntryCache.set(message, entry);
  return entry;
}

/**
 * Indexes a conversation's messages, oldest first, so each message's quote
 * folding can recognize text repeated from the messages before it. A message
 * without a plain-text part is indexed from its HTML, flattened in an inert
 * document. Entries are cached per message object so progressive body loads
 * do not re-flatten and re-tokenize already-loaded messages.
 */
export function threadTextIndex(messages: readonly TextMessage[]): ThreadTextIndex {
  return buildThreadTextIndexFromEntries(messages.map(entryForMessage));
}

type PriorCacheEntry = {
  preceding: TextMessage[];
  prior: PriorThreadText;
};

/**
 * Returns per-message `PriorThreadText` objects whose references stay stable
 * while the non-empty messages before each index keep the same object identity.
 */
export function useStablePriorThreadTexts(
  messages: readonly TextMessage[],
  threadText: ThreadTextIndex,
): readonly PriorThreadText[] {
  const cacheRef = useRef<PriorCacheEntry[]>([]);
  return useMemo(() => {
    const previousCache = cacheRef.current;
    const nextCache: PriorCacheEntry[] = [];
    const preceding: TextMessage[] = [];
    const priors = messages.map((message, index) => {
      let prior: PriorThreadText;
      if (preceding.length === 0) {
        prior = EMPTY_PRIOR_THREAD_TEXT;
        nextCache[index] = { preceding: [], prior };
      } else {
        const cached = previousCache[index];
        if (cached
          && cached.preceding.length === preceding.length
          && cached.preceding.every((entry, offset) => entry === preceding[offset])) {
          prior = cached.prior;
          nextCache[index] = cached;
        } else {
          prior = threadText.before(index);
          nextCache[index] = { preceding: preceding.slice(), prior };
        }
      }
      if (isNonEmptyMessage(message)) preceding.push(message);
      return prior;
    });
    cacheRef.current = nextCache;
    return priors;
  }, [messages, threadText]);
}
