import { useEffect, useState } from "react";
import { ChevronDown, ChevronRight, Sparkles } from "lucide-react";
import { readAiRequestConfig } from "./aiSettings";
import { mailClient } from "./data/client";
import { formatDateTime } from "./dateFormatting";
import type { Message, ThreadDetail } from "./domain";
import { parseAddress } from "./emailAddress";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { formatMessageExcerpt, formatProposalSender } from "./inboxAssistantCard";

function countParticipants(detail: ThreadDetail): number {
  const seen = new Set<string>();
  const add = (raw: string) => {
    const trimmed = raw.trim();
    if (!trimmed) return;
    const email = parseAddress(trimmed).email.trim().toLowerCase();
    seen.add(email || trimmed.toLowerCase());
  };
  for (const p of detail.thread.participants) add(p);
  for (const m of detail.messages) {
    add(m.sender);
    for (const r of m.recipients) add(r);
    for (const c of m.cc ?? []) add(c);
  }
  return seen.size;
}

function formatMessageDate(iso: string): string {
  const ts = Date.parse(iso);
  return Number.isFinite(ts) ? formatDateTime(new Date(ts)) : "";
}

function recipientSummary(msg: Message): string | null {
  const cc = msg.cc ?? [];
  if (msg.recipients.length <= 1 && cc.length === 0) return null;
  const parts: string[] = [];
  if (msg.recipients.length > 0) {
    parts.push(`To ${msg.recipients.map((r) => formatProposalSender(r).label).join(", ")}`);
  }
  if (cc.length > 0) {
    parts.push(`Cc ${cc.map((c) => formatProposalSender(c).label).join(", ")}`);
  }
  return parts.join(" · ");
}

/** Lightweight plain-text preview of a conversation inside the Assistants detail pane. */
export function AssistantThreadPreview({
  threadId,
  fallbackSnippet,
  aiConfigured,
  onOpenThread,
}: {
  threadId: string;
  fallbackSnippet?: string;
  aiConfigured: boolean;
  onOpenThread(threadId: string): void;
}) {
  const [detail, setDetail] = useState<ThreadDetail | null>(null);
  const [failed, setFailed] = useState(false);
  const [expandedIds, setExpandedIds] = useState<ReadonlySet<string>>(() => new Set());
  const [fullTextIds, setFullTextIds] = useState<ReadonlySet<string>>(() => new Set());
  const [generatedSummary, setGeneratedSummary] = useState<string | null>(null);
  const [summarizing, setSummarizing] = useState(false);
  const [summaryError, setSummaryError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setDetail(null);
    setFailed(false);
    setExpandedIds(new Set());
    setFullTextIds(new Set());
    setGeneratedSummary(null);
    setSummarizing(false);
    setSummaryError(null);

    mailClient
      .getThread(threadId)
      .then((loaded) => {
        if (cancelled) return;
        setDetail(loaded);
      })
      .catch(() => {
        if (cancelled) return;
        setFailed(true);
      });

    return () => {
      cancelled = true;
    };
  }, [threadId]);

  if (failed || !detail) {
    const snippet = fallbackSnippet?.trim();
    if (!failed || !snippet) return null;
    return (
      <section className="assistant-thread-preview" aria-label="Conversation Preview">
        <div className="assistant-thread-preview-header">
          <h4>Conversation Preview</h4>
          <button type="button" className="btn-link assistant-preview-open-link" onClick={() => onOpenThread(threadId)}>
            Open in Mail
          </button>
        </div>
        <p className="assistant-preview-fallback">{snippet}</p>
      </section>
    );
  }

  const messages = detail.messages;
  const participantCount = countParticipants(detail);
  const scopeParts = [
    `${messages.length} ${messages.length === 1 ? "message" : "messages"}`,
    ...(participantCount === 2 ? ["1:1"] : participantCount > 0 ? [`${participantCount} participants`] : []),
  ];
  const summaryText = generatedSummary?.trim() || detail.thread.summary?.trim() || null;

  const toggleMessage = (id: string) => {
    setExpandedIds((curr) => {
      const next = new Set(curr);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const toggleFullText = (id: string) => {
    setFullTextIds((curr) => {
      const next = new Set(curr);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const handleSummarize = async () => {
    if (summarizing) return;
    setSummarizing(true);
    setSummaryError(null);
    try {
      const { provider, model, endpoint, reasoning } = readAiRequestConfig("summarizing", "summary");
      const result = await mailClient.summarizeThread(threadId, provider, model, endpoint, reasoning);
      setGeneratedSummary(result.summary);
    } catch (reason) {
      setSummaryError(errorMessage(reason));
    } finally {
      setSummarizing(false);
    }
  };

  return (
    <section className="assistant-thread-preview" aria-label="Conversation Preview">
      <div className="assistant-thread-preview-header">
        <div className="assistant-thread-preview-title">
          <h4>Conversation Preview</h4>
          <span className="assistant-thread-preview-scope">{scopeParts.join(" · ")}</span>
        </div>
        <div className="assistant-thread-preview-tools">
          {aiConfigured && messages.length >= 2 && !summaryText ? (
            <button
              type="button"
              className="btn btn-sm"
              disabled={summarizing}
              onClick={() => void handleSummarize()}
            >
              <Sparkles size={ICON_SIZE.xs} aria-hidden="true" />
              {summarizing ? "Summarizing…" : "Summarize Thread"}
            </button>
          ) : null}
          <button type="button" className="btn-link assistant-preview-open-link" onClick={() => onOpenThread(threadId)}>
            Open in Mail
          </button>
        </div>
      </div>

      {summaryError ? <p className="assistant-preview-summary-error">{summaryError}</p> : null}

      {summaryText ? (
        <div className="assistant-preview-summary">
          <span className="assistant-preview-label">Thread summary</span>
          <p className="assistant-preview-summary-text">{summaryText}</p>
        </div>
      ) : null}

      <div className="assistant-preview-messages">
        {messages.map((msg, idx) => {
          const isLatest = idx === messages.length - 1;
          const isExpanded = isLatest || expandedIds.has(msg.id);
          const sender = formatProposalSender(msg.sender);
          const dateLabel = formatMessageDate(msg.sentAt);
          const snippet = formatMessageExcerpt(msg.bodyText, msg.bodyHtml, 110).text;
          const showFull = fullTextIds.has(msg.id);
          const excerpt = formatMessageExcerpt(msg.bodyText, msg.bodyHtml);
          const fullText = showFull ? formatMessageExcerpt(msg.bodyText, msg.bodyHtml, Number.MAX_SAFE_INTEGER).text : excerpt.text;
          const recipientsLine = recipientSummary(msg);

          if (!isExpanded) {
            return (
              <button
                key={msg.id}
                type="button"
                className="assistant-preview-collapsed-row"
                aria-expanded={false}
                onClick={() => toggleMessage(msg.id)}
              >
                <ChevronRight size={ICON_SIZE.xs} aria-hidden="true" />
                <span className="assistant-preview-row-sender" title={sender.title}>{sender.label}</span>
                {snippet ? <span className="assistant-preview-row-snippet">{snippet}</span> : null}
                {dateLabel ? <span className="assistant-preview-row-date">{dateLabel}</span> : null}
              </button>
            );
          }

          return (
            <div key={msg.id} className="assistant-preview-message">
              <div className="assistant-preview-message-head">
                {!isLatest ? (
                  <button
                    type="button"
                    className="assistant-preview-collapse-btn"
                    aria-expanded
                    aria-label={`Collapse message from ${sender.label}`}
                    onClick={() => toggleMessage(msg.id)}
                  >
                    <ChevronDown size={ICON_SIZE.xs} aria-hidden="true" />
                    <span className="assistant-sender-label" title={sender.title}>{sender.label}</span>
                  </button>
                ) : (
                  <span className="assistant-sender-label" title={sender.title}>{sender.label}</span>
                )}
                {dateLabel ? <span className="assistant-preview-message-date">{dateLabel}</span> : null}
              </div>
              {recipientsLine ? <p className="assistant-preview-recipients">{recipientsLine}</p> : null}
              {fullText ? (
                <p className="assistant-preview-body">{fullText}</p>
              ) : (
                <p className="assistant-preview-body-empty">(No text content)</p>
              )}
              {excerpt.truncated ? (
                <button
                  type="button"
                  className="btn-link assistant-preview-toggle"
                  onClick={() => toggleFullText(msg.id)}
                >
                  {showFull ? "Show less" : "Show more"}
                </button>
              ) : null}
            </div>
          );
        })}
      </div>
    </section>
  );
}
