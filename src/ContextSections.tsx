import { readLocalStorage, writeLocalStorage } from "./useLocalStorageState";
import { FileStarButton } from "./FileStarButton";
import { useEffect, useId, useMemo, useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent, type ReactNode, type RefObject } from "react";
import { Bot, CalendarCheck, ChevronDown, ChevronRight, Mail, MessageSquareText } from "lucide-react";
import { mailClient } from "./data/client";
import type { Account, ContactFiles, ContactTimelineItem, Message, ThreadDetail } from "./domain";
import { parseAddress } from "./emailAddress";
import { errorMessage } from "./errors";
import { CONTACT_FILE_LIMIT, CONTEXT_SECTION_ROWS, formatHistoryDate, THREAD_OUTLINE_MIN_MESSAGES } from "./contactContext";
import { formatAttachmentSize, splitAttachmentName } from "./threadPresentation";
import { decodeHtmlEntities } from "./SafeMessage";
import { ICON_SIZE } from "./iconSizes";
import { AttachmentIcon } from "./AttachmentIcon";
import { messagePreview } from "./messagePreview";
import { threadTextIndex } from "./threadTextIndex";
import { attachmentMeetingTitle } from "./invitationTitle";

/** Per-device, per-section collapse choices. Transient layout, so not exported with settings. */
const COLLAPSED_KEY = "threestrands.contextPanel.collapsedSections";

function readCollapsed(): Set<string> {
  return readLocalStorage(COLLAPSED_KEY, (raw) => {
    const saved: unknown = JSON.parse(raw ?? "[]");
    return new Set(Array.isArray(saved) ? saved.filter((item): item is string => typeof item === "string") : []);
  }, new Set<string>());
}

function saveCollapsed(id: string, collapsed: boolean) {
  const next = readCollapsed();
  if (collapsed) next.add(id);
  else next.delete(id);
  writeLocalStorage(COLLAPSED_KEY, JSON.stringify([...next]));
}

/**
 * A section's collapsed state, remembered per device under `id`, and a
 * toggle that flips and saves it. A section that starts collapsed remembers
 * being opened instead, under its own key, so the two kinds never mix.
 */
export function useRememberedCollapse(id: string, defaultCollapsed = false): [boolean, () => void] {
  const key = defaultCollapsed ? `opened:${id}` : id;
  const [collapsed, setCollapsed] = useState(() => readCollapsed().has(key) !== defaultCollapsed);
  const toggle = () => {
    setCollapsed(!collapsed);
    saveCollapsed(key, !collapsed !== defaultCollapsed);
  };
  return [collapsed, toggle];
}

/**
 * The one heading layout every context panel section shares: an uppercase
 * label (optionally a collapse toggle) on the left, then the item count and
 * any section actions on the right.
 */
export function ContextSectionHeader({ title, titleId, count, icon, toggle, actions }: {
  title: ReactNode;
  /** Id on the label, for a section labelled by its heading. */
  titleId?: string;
  count?: number;
  /** Decorative glyph for a heading without a collapse toggle. */
  icon?: ReactNode;
  /** Makes the label a collapse toggle for the element with id `controls`. */
  toggle?: { collapsed: boolean; controls: string; onToggle(): void };
  actions?: ReactNode;
}) {
  // The chevron or decorative icon sits in the rows' glyph column, so every
  // section label starts at the same edge as its rows' text.
  return (
    <header className="context-section-header">
      <h3>
        {toggle ? (
          <button type="button" className="context-section-toggle" aria-expanded={!toggle.collapsed} aria-controls={toggle.controls} onClick={toggle.onToggle}>
            <span className="context-row-glyph" aria-hidden="true">{toggle.collapsed ? <ChevronRight size={ICON_SIZE.xs} /> : <ChevronDown size={ICON_SIZE.xs} />}</span>
            <span id={titleId}>{title}</span>
          </button>
        ) : <><span className="context-row-glyph" aria-hidden="true">{icon}</span><span id={titleId}>{title}</span></>}
      </h3>
      {(count !== undefined && count > 0) || actions ? (
        <div className="context-section-header-actions">
          {count !== undefined && count > 0 ? <span className="context-count">{count}</span> : null}
          {actions}
        </div>
      ) : null}
    </header>
  );
}

/**
 * Gives a line its full text as a tooltip only while the text is cut off,
 * across or below, so
 * hovering never repeats what is already visible. Checked on each hover,
 * since the panel's width changes.
 */
function revealIfTruncated(line: HTMLElement | null) {
  if (!line) return;
  // Cut off at the side, or below the last line of a title clamped to a few lines.
  const cut = [line, ...line.querySelectorAll<HTMLElement>("*")].some((node) => node.scrollWidth > node.clientWidth || node.scrollHeight > node.clientHeight + 1);
  const text = line.textContent?.trim() ?? "";
  if (cut && text) line.title = text;
  else line.removeAttribute("title");
}

/**
 * The one row layout every context panel list shares. A glyph column lines up
 * with the section headers' chevrons; the text column holds the title with the
 * row's date at the end of that line, then an optional detail line; trailing
 * actions sit after the text. Rows without a glyph keep the column, so all
 * row text in the panel starts at one edge. A title or detail line that is cut
 * off shows its full text on hover. A small icon `action` sits at the end of
 * the detail line, under the date, so dates keep the panel's right edge.
 */
export function ContextRow({ as: Element = "div", icon, control, title, date, dateClassName, detail, onActivate, pressed, disabled, onPointerDown, actions, trailing, wrapTitle, className, rowKey, current, tabIndex, allowTabShortcut, rowRef }: {
  as?: "div" | "article";
  /** A decorative glyph, drawn inside the row's button. */
  icon?: ReactNode;
  /** A control of its own in the glyph column, such as a checkbox. */
  control?: ReactNode;
  title: ReactNode;
  /** The row's date, always at the end of the title line. */
  date?: ReactNode;
  /** A state on the date, such as overdue. */
  dateClassName?: string;
  /** The second line: a snippet, size, address, or source. */
  detail?: ReactNode;
  /** Makes the glyph and text one button. */
  onActivate?(): void;
  /** A selectable candidate row uses the main button as a toggle. */
  pressed?: boolean;
  disabled?: boolean;
  /** Starts a drag from the row, such as a task dragged onto the calendar. */
  onPointerDown?(event: ReactPointerEvent<HTMLElement>): void;
  /** Up to two small icon buttons (.btn-icon-sm) in a row under the date, outside the row's own button. */
  actions?: ReactNode[];
  /** Wider controls after the text, such as a labelled button; these do push the date in. */
  trailing?: ReactNode;
  /** Lets a long title wrap, for titles the user wrote, such as tasks. */
  wrapTitle?: boolean;
  className?: string;
  /** Names what the row stands for, so a command can act on the row in focus. */
  rowKey?: string;
  /** Marks the row as the active keyboard selection. */
  current?: boolean;
  tabIndex?: number;
  /** Keeps workspace Tab switching active while the row itself holds focus. */
  allowTabShortcut?: boolean;
  rowRef?(node: HTMLElement | null): void;
}) {
  const titleRef = useRef<HTMLElement>(null);
  const detailRef = useRef<HTMLElement>(null);
  const revealTruncated = () => { revealIfTruncated(titleRef.current); revealIfTruncated(detailRef.current); };
  const classes = ["context-row", onActivate ? "context-row-interactive" : "", control ? "context-row-has-control" : "", wrapTitle ? "context-row-wrap" : "", actions?.length ? "context-row-has-action" : "", className ?? ""].filter(Boolean).join(" ");
  const body = <>
    {control ? null : <span className="context-row-glyph context-row-icon" aria-hidden="true">{icon}</span>}
    <span className="context-row-text">
      <span className="context-row-line">
        <strong className="context-row-title" ref={titleRef}>{title}</strong>
        {date ? <small className={dateClassName ? `context-row-date ${dateClassName}` : "context-row-date"}>{date}</small> : null}
      </span>
      {detail ? <small className="context-row-detail" ref={detailRef}>{detail}</small> : null}
    </span>
  </>;
  return (
    <Element ref={rowRef as never} className={classes} data-row-key={rowKey} aria-current={current ? "true" : undefined} tabIndex={tabIndex} data-mailbox-tab-shortcut={allowTabShortcut ? "" : undefined} style={actions?.length ? { "--context-row-action-count": actions.length } as CSSProperties : undefined} onMouseEnter={revealTruncated} onPointerDown={onPointerDown}>
      {control ? <span className="context-row-glyph context-row-control">{control}</span> : null}
      {onActivate
        ? <button type="button" className="context-row-main" aria-pressed={pressed} disabled={disabled} onClick={onActivate}>{body}</button>
        : <div className="context-row-main">{body}</div>}
      {actions?.length ? <span className="context-row-action">{actions}</span> : null}
      {trailing ? <span className="context-row-trailing">{trailing}</span> : null}
    </Element>
  );
}

/**
 * A context panel section whose heading collapses it (remembered per device)
 * and whose rows stop at a few with "Show more" (only when two or more would be hidden), so stacked sections stay
 * scannable instead of pushing everything else down.
 */
export function ContextSection({ sectionRef, busy, status, id, title, label, count, actions, note, rows, limit = CONTEXT_SECTION_ROWS, disclosureNoun, footer, closing, className, defaultCollapsed = false }: {
  sectionRef?: RefObject<HTMLElement | null>;
  busy?: boolean;
  status?: ReactNode;
  /** Stable key for the remembered collapse state. */
  id: string;
  title: ReactNode;
  /** An accessible region name, when it should differ from the visible title. */
  label?: string;
  count?: number;
  /** Buttons at the end of the heading, such as Add. */
  actions?: ReactNode;
  /** A line under the heading, such as a date range. */
  note?: ReactNode;
  rows: ReactNode[];
  /** How many rows show before "Show more". */
  limit?: number;
  /** Names the rows in a full-width disclosure footer. */
  disclosureNoun?: string;
  /** Shown under the rows once they are all visible, such as "Load older". */
  footer?: ReactNode;
  /** Always shown last, under the rows and any "Show more", such as a section's decisions. */
  closing?: ReactNode;
  className?: string;
  /** Starts collapsed until the user opens it, for secondary lists. */
  defaultCollapsed?: boolean;
}) {
  const [collapsed, toggle] = useRememberedCollapse(id, defaultCollapsed);
  const [expanded, setExpanded] = useState(false);
  const bodyId = useId();
  const headingId = useId();
  // A single extra row shows rather than hiding behind a link the same height as it.
  const hidden = rows.length - limit > 1 ? rows.length - limit : 0;
  return (
    <section ref={sectionRef} aria-busy={busy} className={`context-section context-collapsible${className ? ` ${className}` : ""}`} aria-label={label} aria-labelledby={label ? undefined : headingId}>
      <ContextSectionHeader title={title} titleId={headingId} count={count} actions={actions} toggle={{ collapsed, controls: bodyId, onToggle: toggle }} />
      {status}
      <div id={bodyId} hidden={collapsed}>
        {note ? <p className="context-section-note">{note}</p> : null}
        {expanded || hidden <= 0 ? rows : rows.slice(0, limit)}
        {hidden > 0 ? (
          <button
            type="button"
            className={disclosureNoun ? "context-section-disclosure" : "btn-link context-link-button"}
            aria-expanded={expanded}
            onClick={() => setExpanded(!expanded)}
          >
            {disclosureNoun ? (
              <span className="context-row-glyph" aria-hidden="true">
                {expanded ? <ChevronDown size={ICON_SIZE.xs} /> : <ChevronRight size={ICON_SIZE.xs} />}
              </span>
            ) : null}
            <span>{expanded ? "Show fewer" : `Show ${hidden} more`}{disclosureNoun ? ` ${disclosureNoun}` : null}</span>
          </button>
        ) : null}
        {footer && (expanded || hidden <= 0) ? footer : null}
        {closing}
      </div>
    </section>
  );
}

/** The glyph on every row that is an email, sized like the Files rows' icons. */
const emailIcon = <Mail size={ICON_SIZE.sm} />;

/** Attachments the selected person sent, newest first. */
export function ContactFilesSection({ contactId, onShowMessage }: {
  contactId: string;
  onShowMessage(threadId: string, messageId: string): void;
}) {
  const [files, setFiles] = useState<ContactFiles | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let active = true;
    setFiles(null);
    mailClient.contactFiles(contactId, CONTACT_FILE_LIMIT)
      .then((loaded) => { if (active) { setFiles(loaded); setError(null); } })
      .catch((reason: unknown) => { if (active) setError(errorMessage(reason)); });
    return () => { active = false; };
  }, [contactId]);
  if (error) return <p className="contacts-error" role="alert">{error}</p>;
  if (!files || files.files.length === 0) return null;
  const open = (messageId: string, attachmentId: string) => {
    mailClient.openAttachment(messageId, attachmentId).catch((reason: unknown) => setError(errorMessage(reason)));
  };
  const rows = files.files.map((file) => {
    const { base, extension } = splitAttachmentName(file.attachment.filename);
    const meeting = attachmentMeetingTitle(file);
    return (
      <ContextRow
        key={`${file.messageId}:${file.attachment.id}`}
        className="context-file"
        icon={<AttachmentIcon filename={file.attachment.filename} mimeType={file.attachment.mimeType} size="sm" />}
        title={meeting ?? <><span className="context-file-base">{base}</span>{extension}</>}
        date={formatHistoryDate(file.sentAt)}
        detail={formatAttachmentSize(file.attachment.size)}
        onActivate={() => open(file.messageId, file.attachment.id)}
        actions={[
          <button key="show" type="button" className="btn-icon btn-icon-sm" aria-label={`Show the email with ${file.attachment.filename}`} title="Show email" onClick={() => onShowMessage(file.threadId, file.messageId)}>
            <MessageSquareText size={ICON_SIZE.sm} />
          </button>,
          <FileStarButton key="star" messageId={file.messageId} attachmentId={file.attachment.id} filename={file.attachment.filename} />,
        ]}
      />
    );
  });
  return (
    <ContextSection
      id="files"
      className="context-files"
      title="Files"
      count={files.total}
      note={files.total > files.files.length ? `Newest ${files.files.length} of ${files.total}` : undefined}
      rows={rows}
    />
  );
}

/**
 * An outline of a long conversation, newest first, so the reader can jump to
 * a message without scrolling the whole thread.
 */
export function ThreadOutlineSection({ detail, accounts, onShowMessage }: {
  detail: ThreadDetail;
  accounts: Account[];
  onShowMessage(threadId: string, messageId: string): void;
}) {
  const own = useMemo(() => new Set(accounts.map((account) => account.email.toLocaleLowerCase())), [accounts]);
  const isMine = (message: Message) => own.has(parseAddress(message.sender).email.toLocaleLowerCase());
  const messages = detail.messages;
  // Each preview drops text quoted from the messages before it.
  const previews = useMemo(() => {
    if (messages.length < THREAD_OUTLINE_MIN_MESSAGES) return new Map<string, string>();
    const index = threadTextIndex(messages);
    return new Map(messages.map((message, position) => [
      message.id,
      message.bodyPending ? message.readerPreview ?? "" : messagePreview(message, index.before(position)),
    ]));
  }, [messages]);
  if (messages.length < THREAD_OUTLINE_MIN_MESSAGES) return null;
  const shown = messages.slice().reverse();
  const rows = shown.map((message) => {
    const sender = parseAddress(message.sender);
    const preview = previews.get(message.id);
    return (
      <ContextRow
        key={message.id}
        icon={emailIcon}
        title={isMine(message) ? "You" : sender.name || sender.email}
        date={formatHistoryDate(message.sentAt)}
        detail={preview || undefined}
        onActivate={() => onShowMessage(detail.thread.id, message.id)}
      />
    );
  });
  return (
    <ContextSection
      id="thread"
      className="context-outline"
      title="This thread"
      count={messages.length}
      rows={rows}
    />
  );
}

/** A conversation Recent emails lists. */
export type RecentEmailItem = Pick<ContactTimelineItem, "threadId" | "subject" | "snippet" | "sentAt">;

// The subject prefixes mail clients write on an invitation answer or an
// out-of-office reply. Matched conservatively: anything else is plain email.
const INVITATION_RESPONSE_SUBJECT = /^(accepted|declined|tentative|tentatively accepted)(\s*\([^)]*\))?\s*:/i;
const AUTOMATIC_REPLY_SUBJECT = /^(automatic reply|auto-?reply|autoreply|out of office( reply)?)\s*:/i;

// Reply and forward markers a mail client puts before a subject, repeated or numbered ("Re[2]:").
const REPLY_PREFIX = /^(?:(?:re|fw|fwd)(?:\s*\[\d+\])?\s*:\s*)+/i;

/**
 * A subject without its leading reply and forward markers, which take the
 * first characters of a narrow row and say nothing about the conversation.
 * A subject that is only markers stays as it is.
 */
export function withoutReplyPrefix(subject: string): string {
  const stripped = subject.trim().replace(REPLY_PREFIX, "");
  return stripped || subject.trim();
}

/** What kind of email a Recent emails row is, read from its subject. */
export function recentEmailKind(subject: string): "email" | "response" | "automatic" {
  const text = subject.trim();
  if (INVITATION_RESPONSE_SUBJECT.test(text)) return "response";
  if (AUTOMATIC_REPLY_SUBJECT.test(text)) return "automatic";
  return "email";
}

const recentEmailIcons = {
  email: emailIcon,
  response: <CalendarCheck size={ICON_SIZE.sm} />,
  automatic: <Bot size={ICON_SIZE.sm} />,
};

/**
 * Other conversations with the selected person, newest first, except that
 * automatic replies follow what the person wrote and read muted. Invitation
 * answers and automatic replies get their own glyphs. Subjects drop their
 * reply and forward markers. The panel's person header says whom the emails
 * are with. For a bulk sender, the panel adds sender actions to the header.
 */
export function RecentEmailsSection({ items, onOpenThread, limit, onLoadOlder, actions, note, closing, showMoreInFooter }: {
  items: RecentEmailItem[];
  onOpenThread(id: string): void;
  limit?: number;
  /** Fetches the next page; offered once every loaded row is showing. */
  onLoadOlder?(): void;
  actions?: ReactNode;
  note?: ReactNode;
  closing?: ReactNode;
  showMoreInFooter?: boolean;
}) {
  const kinds = items.map((item) => ({ item, kind: recentEmailKind(item.subject) }));
  const ranked = [...kinds.filter(({ kind }) => kind !== "automatic"), ...kinds.filter(({ kind }) => kind === "automatic")];
  return (
    <ContextSection
      id="recent"
      className="context-history"
      title="Recent emails"
      count={items.length}
      limit={limit}
      footer={onLoadOlder ? <button type="button" className="btn-link context-link-button" onClick={onLoadOlder}>Load older emails</button> : undefined}
      actions={actions}
      note={note}
      closing={closing}
      disclosureNoun={showMoreInFooter ? "emails" : undefined}
      rows={ranked.map(({ item, kind }) => {
        // The section is about one person, so the row shows what was said rather than their address.
        const snippet = decodeHtmlEntities(item.snippet).replace(/\s+/g, " ").trim();
        return (
          <ContextRow
            key={item.threadId}
            icon={recentEmailIcons[kind]}
            className={kind === "automatic" ? "context-row-automatic" : undefined}
            title={withoutReplyPrefix(item.subject) || "(no subject)"}
            date={formatHistoryDate(item.sentAt)}
            detail={snippet || undefined}
            onActivate={() => onOpenThread(item.threadId)}
          />
        );
      })}
    />
  );
}

