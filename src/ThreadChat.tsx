import { AiCancelButton } from "./AiRequestControls";
import { HiddenSuggestionsNotice } from "./HiddenSuggestionsNotice";
import { Check, Copy, MessageSquareText, NotebookText, RotateCcw, Sparkles, X } from "lucide-react";
import { useEffect, useEffectEvent, useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import {
  MAX_CHAT_ATTACHMENTS,
  activeMention,
  applyMention,
  attachmentKey,
  matchAttachments,
  type ChatAttachmentOption,
  type Mention,
} from "./chatAttachments";
import type { ChatAttachmentSource, ChatAvailability, ChatEvidence, ChatSource, ScheduleEvent } from "./domain";
import { ICON_SIZE } from "./iconSizes";
import { AttachmentIcon } from "./AttachmentIcon";
import { extraSuggestionsText } from "./ThreadAssist";
import { HoverTooltip } from "./AppChrome";
import { linkifyText } from "./SafeMessage";
import { chatAnswerText } from "./chatAnswerNote";

export type ChatEntry =
  | {
    id: string;
    role: "user";
    content: string;
    searchMailbox: boolean;
    searchCurrentAccountOnly?: boolean;
    /** Attachments first shared with this question. */
    attachments: ChatAttachmentOption[];
  }
  | {
    id: string;
    role: "assistant";
    content: string;
    replyDraft: string | null;
    addedSuggestions: number;
    /** Handled suggestions no longer offer a review action. */
    handledSuggestions?: number;
    calendarEvents?: ScheduleEvent[];
    hiddenSuggestions: number;
    /** Valid suggestions past the per-answer limit, which weren't added. */
    extraSuggestions?: number;
    sources: ChatSource[];
    evidence?: ChatEvidence[];
    searched: ChatSource[];
    /** Attachments whose text the answer could see. */
    attachments: ChatAttachmentSource[];
    /** A range to show open times for, taken from the user's calendar. */
    availability: ChatAvailability | null;
  };

/** The question an answer replies to. */
function lastQuestionBefore(entries: ChatEntry[], index: number): string | undefined {
  const previous = entries[index - 1];
  return previous?.role === "user" ? previous.content : undefined;
}

function searchedOtherMail(entry: ChatEntry | undefined): boolean {
  return entry?.role === "user" && entry.searchMailbox;
}

/** Attachments the chat's questions shared so far, each once, in order. */
export function sharedChatAttachments(entries: ChatEntry[]): ChatAttachmentOption[] {
  const shared = new Map<string, ChatAttachmentOption>();
  for (const entry of entries) {
    if (entry.role !== "user") continue;
    for (const attachment of entry.attachments) {
      if (!shared.has(attachmentKey(attachment))) shared.set(attachmentKey(attachment), attachment);
    }
  }
  return [...shared.values()];
}

/** Copy and Save as Note for one answer: icons that appear on hover or focus, below its text on the right. */
function AnswerActions({ text, onSaveAsNote }: { text: string; onSaveAsNote?(): Promise<void> }) {
  const [status, setStatus] = useState<"copied" | "copy-failed" | "saving" | "saved" | null>(null);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setStatus("copied");
    } catch {
      setStatus("copy-failed");
    }
  };
  const save = async () => {
    if (!onSaveAsNote) return;
    setStatus("saving");
    try {
      await onSaveAsNote();
      setStatus("saved");
    } catch {
      // The app reports why the note couldn't be made.
      setStatus(null);
    }
  };
  const copyLabel = status === "copied" ? "Copied" : "Copy";
  return <div className="thread-chat-answer-actions">
    <HoverTooltip title={copyLabel} placement="bottom">
      <button type="button" className="btn-icon btn-icon-sm" aria-label={copyLabel} onClick={() => void copy()}>
        {status === "copied" ? <Check size={ICON_SIZE.sm} aria-hidden="true" /> : <Copy size={ICON_SIZE.sm} aria-hidden="true" />}
      </button>
    </HoverTooltip>
    {onSaveAsNote ? <HoverTooltip title="Save as Note" placement="bottom">
      <button type="button" className="btn-icon btn-icon-sm" aria-label="Save as Note" disabled={status === "saving"} onClick={() => void save()}>
        {status === "saved" ? <Check size={ICON_SIZE.sm} aria-hidden="true" /> : <NotebookText size={ICON_SIZE.sm} aria-hidden="true" />}
      </button>
    </HoverTooltip> : null}
    {/* Spoken, not shown, except a failure the icons can't explain. */}
    <span className={status === "copy-failed" ? "context-status" : "sr-only"} role="status">
      {status === "copied" ? "Copied" : status === "copy-failed" ? "Could not copy" : status === "saved" ? "Saved to Notes" : ""}
    </span>
  </div>;
}

export const QUICK_QUESTIONS = [
  "Draft a reply",
  "What do they need from me?",
  "What’s still open here?",
] as const;

/**
 * Questions about the open conversation. In read mode it is a single
 * prompt button, so single-key shortcuts stay available; clicking it or
 * pressing the chat shortcut (which bumps `focusRequest`) turns it into a
 * text box marked as an entry surface. Escape returns to read mode and to
 * whatever had focus before, keeping any unsent text.
 *
 * Typing @ lists the conversation's readable attachments; choosing one
 * shares its text with the provider for this question and the rest of the
 * chat. Nothing is shared unless the user picks it.
 */
export function ThreadChat({
  threadId,
  enabled,
  available,
  entries,
  pending,
  error,
  focusRequest,
  attachments = [],
  sharedAttachments = [],
  onAsk,
  onRetry,
  onUseReply,
  onOpenThread,
  onOpenMessage,
  onShowSuggestions,
  onOpenCalendarEvent,
  onOpenSettings,
  onSaveAsNote,
  renderAvailability,
}: {
  threadId?: string;
  enabled: boolean;
  available: boolean;
  entries: ChatEntry[];
  pending: boolean;
  error: string | null;
  focusRequest: number;
  /** Readable attachments in the conversation, offered after @. */
  attachments?: ChatAttachmentOption[];
  /** Attachments earlier questions in this chat already shared. */
  sharedAttachments?: ChatAttachmentOption[];
  onAsk(question: string, searchMailbox: boolean, attachments: ChatAttachmentOption[], searchCurrentAccountOnly?: boolean): void;
  onRetry(): void;
  onUseReply(text: string): void;
  onOpenThread(threadId: string): void;
  onOpenMessage?(threadId: string, messageId: string): void;
  onShowSuggestions(): void;
  onOpenCalendarEvent?(event: ScheduleEvent): void;
  onOpenSettings(): void;
  /** Makes a note from an answer. Rejects when the note couldn't be made; the app says why. */
  onSaveAsNote?(answer: string, question: string | undefined): Promise<void>;
  /** Shows open times for an answer that asked for them; entryId lets App re-apply that answer's search. */
  renderAvailability?(availability: ChatAvailability, entryId: string): ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState("");
  const [searchMailbox, setSearchMailbox] = useState(false);
  const [searchCurrentAccountOnly, setSearchCurrentAccountOnly] = useState(true);
  const [selected, setSelected] = useState<ChatAttachmentOption[]>([]);
  const [mention, setMention] = useState<Mention | null>(null);
  const [dismissedMention, setDismissedMention] = useState<number | null>(null);
  const [highlighted, setHighlighted] = useState(0);
  const pendingCaret = useRef<number | null>(null);
  // React can report a selection change for a keystroke after the handler
  // already replaced the text; such a report describes the old text.
  const latestDraft = useRef("");
  const menuId = useId();
  const input = useRef<HTMLTextAreaElement>(null);
  const returnFocus = useRef<HTMLElement | null>(null);
  const log = useRef<HTMLDivElement>(null);

  const activate = () => {
    if (!available) return;
    const active = document.activeElement;
    returnFocus.current = active instanceof HTMLElement && active !== document.body && !active.closest(".thread-chat") ? active : null;
    setOpen(true);
  };

  // Only a request made while this conversation is shown activates the box;
  // one made for an earlier conversation must not reopen it on mount.
  const handledRequest = useRef(focusRequest);
  // Only a new request should activate; availability changes should not.
  const activateForRequest = useEffectEvent(activate);
  useEffect(() => {
    if (focusRequest === handledRequest.current) return;
    handledRequest.current = focusRequest;
    activateForRequest();
  }, [focusRequest]);

  useEffect(() => {
    if (open) input.current?.focus();
  }, [open, focusRequest]);

  useEffect(() => {
    log.current?.scrollTo?.({ top: log.current.scrollHeight });
  }, [entries.length, pending]);

  // The log grows into free panel space, so its own box height can exceed its
  // content. Publish the content height as the log's floor; CSS caps it, so a
  // full panel still shows a short log instead of reserving blank space.
  useLayoutEffect(() => {
    const element = log.current;
    if (!element) return;
    const measure = () => {
      const first = element.firstElementChild;
      const last = element.lastElementChild;
      const height = first && last ? last.getBoundingClientRect().bottom - first.getBoundingClientRect().top : 0;
      const value = `${Math.ceil(height)}px`;
      if (element.style.getPropertyValue("--thread-chat-log-content") !== value) element.style.setProperty("--thread-chat-log-content", value);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    // Measure on the next frame: changing the floor inside the callback would
    // resize the observed log within the same notification pass.
    let frame = 0;
    const observer = new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(measure);
    });
    observer.observe(element);
    for (const child of element.children) observer.observe(child);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
    };
  }, [entries, pending]);

  const leave = () => {
    setOpen(false);
    const target = returnFocus.current;
    returnFocus.current = null;
    if (target?.isConnected) target.focus({ preventScroll: true });
    else input.current?.blur();
  };

  useLayoutEffect(() => {
    if (pendingCaret.current === null || !input.current) return;
    input.current.setSelectionRange(pendingCaret.current, pendingCaret.current);
    pendingCaret.current = null;
  }, [draft]);

  const sharedKeys = new Set([...sharedAttachments, ...selected].map(attachmentKey));
  const atLimit = sharedKeys.size >= MAX_CHAT_ATTACHMENTS;
  const offered = attachments.filter((attachment) => !sharedKeys.has(attachmentKey(attachment)));
  const matches = mention && mention.start !== dismissedMention ? matchAttachments(offered, mention.query) : [];
  const menuOpen = mention !== null && mention.start !== dismissedMention && (matches.length > 0 || (atLimit && offered.length > 0));
  const active = matches.length > 0 ? Math.min(highlighted, matches.length - 1) : -1;

  const updateDraft = (text: string) => {
    latestDraft.current = text;
    setDraft(text);
  };

  const trackMention = (text: string, caret: number | null) => {
    if (text !== latestDraft.current) return;
    const next = caret === null ? null : activeMention(text, caret);
    if (next?.start !== mention?.start || next?.query !== mention?.query) setHighlighted(0);
    setMention((current) => current?.start === next?.start && current?.query === next?.query ? current : next);
    setDismissedMention((dismissed) => next?.start === dismissed ? dismissed : null);
  };

  const choose = (option: ChatAttachmentOption) => {
    if (!mention || atLimit) return;
    const caret = input.current?.selectionStart ?? draft.length;
    const next = applyMention(draft, mention, caret, option.filename);
    pendingCaret.current = next.caret;
    updateDraft(next.text);
    setSelected((current) => [...current, option]);
    setMention(null);
    input.current?.focus();
  };

  const ask = (question: string) => {
    const text = question.trim();
    if (!text || pending) return;
    if (searchMailbox && searchCurrentAccountOnly) onAsk(text, true, selected, true);
    else onAsk(text, searchMailbox, selected);
    updateDraft("");
    setSearchMailbox(false);
    setSearchCurrentAccountOnly(true);
    setSelected([]);
    setMention(null);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (menuOpen && event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      setDismissedMention(mention!.start);
    } else if (menuOpen && matches.length > 0 && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      setHighlighted((active + step + matches.length) % matches.length);
    } else if (menuOpen && matches.length > 0 && !atLimit && (event.key === "Enter" || event.key === "Tab") && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      const match = matches[active];
      if (match) choose(match);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      leave();
    } else if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      ask(draft);
    }
  };

  // Switched off, or no AI provider chosen: Thread Chat isn't offered at all.
  if (!enabled) return null;
  return <section className="context-section thread-chat" aria-label="Ask about this conversation">
    {entries.length > 0 ? <div className="thread-chat-log" role="log" aria-label="Conversation with AI" ref={log}>
      {entries.map((entry, index) => entry.role === "user" ? (
        <p key={entry.id} className="thread-chat-question">
          {entry.content}
          {entry.attachments.length > 0 ? <small>Shared {entry.attachments.map((attachment) => attachment.filename).join(", ")}</small> : null}
          {entry.searchMailbox ? <small>{entry.searchCurrentAccountOnly ? "Searched cached mail in this account" : "Searched all mail (cached on this device)"}</small> : null}
        </p>
      ) : (
        <div key={entry.id} className="thread-chat-answer">
          <p>{linkifyText(entry.content)}</p>
          {entry.availability && renderAvailability ? renderAvailability(entry.availability, entry.id) : null}
          {entry.replyDraft ? <div className="thread-chat-draft">
            <pre>{entry.replyDraft}</pre>
            <button type="button" className="btn btn-sm" onClick={() => onUseReply(entry.replyDraft!)}>Use as Reply</button>
          </div> : null}
          <AnswerActions
            text={chatAnswerText(entry)}
            onSaveAsNote={onSaveAsNote ? () => onSaveAsNote(chatAnswerText(entry), lastQuestionBefore(entries, index)) : undefined}
          />
          {entry.addedSuggestions > 0 ? <button type="button" className="btn-link context-link-button" onClick={onShowSuggestions}>
            Added {entry.addedSuggestions === 1 ? "1 suggestion" : `${entry.addedSuggestions} suggestions`} to review
          </button> : null}
          {entry.handledSuggestions && !entry.addedSuggestions && !entry.calendarEvents?.length
            ? <small>Suggestions reviewed</small> : null}
          {onOpenCalendarEvent ? entry.calendarEvents?.map((event) => (
            <button type="button" className="btn-link context-link-button" key={`${event.accountId}:${event.id}`} onClick={() => onOpenCalendarEvent(event)}>
              View {event.title} in schedule
            </button>
          )) : null}
          {entry.hiddenSuggestions > 0 ? <HiddenSuggestionsNotice count={entry.hiddenSuggestions} /> : null}
          {entry.extraSuggestions ? <small>{extraSuggestionsText(entry.extraSuggestions)}</small> : null}
          {entry.evidence?.length ? <div className="thread-chat-sources" aria-label="Evidence">
            {entry.evidence.map((source, index) => {
              const sourceThread = source.threadId ?? threadId;
              const subject = entry.searched.find((item) => item.threadId === sourceThread)?.subject;
              return <details key={`${source.messageId}:${index}`}>
                <summary>{source.claim}</summary>
                <blockquote>{source.excerpt}</blockquote>
                {sourceThread ? <button type="button" className="btn-link" onClick={() => onOpenMessage ? onOpenMessage(sourceThread, source.messageId) : onOpenThread(sourceThread)}>
                  {source.filename ? `Show message with ${source.filename}` : subject ? `Show message in ${subject}` : "Show source message"}
                </button> : null}
              </details>;
            })}
          </div> : null}
          {!entry.evidence?.length && entry.sources.length > 0 ? <nav className="thread-chat-sources" aria-label="Sources">
            {entry.sources.map((source) => <button type="button" className="btn-link" key={source.threadId} onClick={() => onOpenThread(source.threadId)}>{source.subject || "(no subject)"}</button>)}
          </nav> : null}
          {entry.attachments.filter((attachment) => attachment.truncated).map((attachment) => <small key={attachmentKey(attachment)}>
            {attachment.filename} is long, so only its first part was shared.
          </small>)}
          {entry.searched.length === 0 && searchedOtherMail(entries[index - 1])
            ? <small>No other matching conversations were found in this device’s mail cache.</small> : null}
          {entry.searched.length > 0 ? <details className="thread-chat-searched">
            <summary>Shared passages from {entry.searched.length === 1 ? "1 other conversation" : `${entry.searched.length} other conversations`}</summary>
            {entry.searched.map((source) => <button type="button" className="btn-link" key={source.threadId} onClick={() => onOpenThread(source.threadId)}>{source.subject || "(no subject)"}</button>)}
          </details> : null}
        </div>
      ))}
      {pending ? <p className="context-status" role="status">Thinking…</p> : null}
      <AiCancelButton owner={threadId} command="ai_thread_chat" />
    </div> : pending ? <p className="context-status" role="status">Thinking…</p> : null}
    {error ? <div className="action-analysis-error" role="alert">
      <p>{error}</p>
      <div className="action-analysis-error-actions"><button type="button" className="btn btn-sm" onClick={onRetry}><RotateCcw size={ICON_SIZE.sm} /> Try Again</button></div>
    </div> : null}
    {!available ? <>
      <p className="context-status">Set up an AI provider and API key in AI settings to ask questions.</p>
      <button type="button" className="btn-link context-link-button" onClick={onOpenSettings}>AI Settings</button>
    </> : open ? (
      <form
        className="thread-chat-form"
        data-shortcut-scope="modal"
        onSubmit={(event) => { event.preventDefault(); ask(draft); }}
        onBlur={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget as Node | null) && !draft.trim()) setOpen(false);
        }}
      >
        <textarea
          ref={input}
          aria-label="Ask About This Conversation"
          aria-describedby="thread-chat-hint"
          aria-autocomplete={attachments.length > 0 ? "list" : undefined}
          aria-expanded={attachments.length > 0 ? menuOpen : undefined}
          aria-controls={menuOpen ? menuId : undefined}
          aria-activedescendant={menuOpen && active >= 0 ? `${menuId}-${active}` : undefined}
          rows={2}
          maxLength={2000}
          value={draft}
          placeholder={attachments.length > 0 ? "Ask about this conversation… Type @ to add an attachment" : "Ask about this conversation…"}
          onChange={(event) => {
            updateDraft(event.target.value);
            trackMention(event.target.value, event.target.selectionStart);
          }}
          onSelect={(event) => trackMention(event.currentTarget.value, event.currentTarget.selectionStart)}
          onKeyDown={onKeyDown}
        />
        <p id="thread-chat-hint" className="sr-only">
          Enter to ask, Shift+Enter for a new line, Escape to return to shortcuts.
          {attachments.length > 0 ? " Type @ to share an attachment with AI." : null}
        </p>
        {menuOpen ? <ul className="thread-chat-mentions" id={menuId} role="listbox" aria-label="Attachments">
          {atLimit ? <li className="thread-chat-mentions-note" role="presentation">You can share up to {MAX_CHAT_ATTACHMENTS} attachments in one chat.</li> : null}
          {atLimit ? null : matches.map((option, index) => <li
            key={attachmentKey(option)}
            id={`${menuId}-${index}`}
            role="option"
            aria-selected={index === active}
            onMouseDown={(event) => event.preventDefault()}
            onMouseEnter={() => setHighlighted(index)}
            onClick={() => choose(option)}
          >
            <AttachmentIcon filename={option.filename} size="xs" />
            <span>{option.filename}</span>
            <small>{option.sender}</small>
          </li>)}
        </ul> : null}
        {sharedAttachments.length + selected.length > 0 ? <ul className="thread-chat-attachments" aria-label="Attachments shared with AI">
          {sharedAttachments.map((attachment) => <li key={attachmentKey(attachment)} title="Shared earlier in this chat">
            <AttachmentIcon filename={attachment.filename} size="xs" /><span>{attachment.filename}</span>
          </li>)}
          {selected.map((attachment) => <li key={attachmentKey(attachment)}>
            <AttachmentIcon filename={attachment.filename} size="xs" /><span>{attachment.filename}</span>
            <button
              type="button"
                className="btn-icon btn-icon-sm"
              aria-label={`Don’t share ${attachment.filename}`}
              onClick={() => setSelected((current) => current.filter((candidate) => attachmentKey(candidate) !== attachmentKey(attachment)))}
            ><X size={ICON_SIZE.sm} aria-hidden="true" /></button>
          </li>)}
        </ul> : null}
        {!draft.trim() && entries.length === 0 ? <div className="thread-chat-quick" aria-label="Suggested questions" role="group">
          {QUICK_QUESTIONS.map((question) => <button key={question} type="button" className="btn btn-sm btn-wrap" disabled={pending} onClick={() => ask(question)}>{question}</button>)}
        </div> : null}
        <div className="thread-chat-controls">
          <label title="Also search your other mail for this question only">
            <input type="checkbox" checked={searchMailbox} onChange={(event) => setSearchMailbox(event.target.checked)} />
            Search other mail
          </label>
          {searchMailbox ? <label>
            <span>Mail search scope</span>
            <select value={searchCurrentAccountOnly ? "current" : "all"} onChange={(event) => setSearchCurrentAccountOnly(event.target.value === "current")}>
              <option value="current">This account</option>
              <option value="all">All accounts</option>
            </select>
          </label> : null}
          <button type="submit" className="btn btn-sm btn-primary" disabled={pending || !draft.trim()}><Sparkles size={ICON_SIZE.sm} /> Ask</button>
        </div>
      </form>
    ) : (
      <button type="button" className="thread-chat-prompt" onClick={activate} aria-keyshortcuts="q">
        <MessageSquareText size={ICON_SIZE.sm} aria-hidden="true" />
        <span>{draft.trim() ? draft : "Ask about this conversation…"}</span>
        <kbd aria-hidden="true">q</kbd>
      </button>
    )}
  </section>;
}
