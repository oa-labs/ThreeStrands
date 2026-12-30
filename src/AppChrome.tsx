import { Check, ListFilter, Search, X } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import {
  commandMatchesFilter,
  commands,
  type Command,
  type CommandContext,
} from "./commands";
import { MESSAGE_FILTER_OPTIONS, type MessageFilterKind } from "./messageFilters";
import { shortcutDisplaySteps, shortcutGroups } from "./shortcutCatalog";
import { registerModal, useTopModal } from "./modalStack";
import { RecordingStopReminder } from "./RecordingStopReminder";
import { useEscapeDismiss } from "./useEscapeDismiss";
import { ICON_SIZE } from "./iconSizes";
import { SEARCH_INPUT_ATTRIBUTES } from "./searchInputAttributes";
import { formatShortcut } from "./shortcutLabels";
import type { NoteSearchHit } from "./domain";
import { logBackgroundFailure } from "./errors";
import { NoteMatchSnippet, noteLabel } from "./NoteMatchSnippet";
import { useWorkspaceCommandVersion } from "./workspaceCommands";

/** Most notes the palette lists under its commands. */
export const PALETTE_NOTE_LIMIT = 5;
const PALETTE_NOTE_DELAY_MS = 150;

export function FiltersButton({
  activeFilters,
  onToggleFilter,
}: {
  activeFilters: Set<MessageFilterKind>;
  onToggleFilter(kind: MessageFilterKind): void;
}) {
  const [open, setOpen] = useState(false);
  const anchorRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!open) return;
    const handlePointerDown = (event: MouseEvent) => {
      if (anchorRef.current?.contains(event.target as Node)) return;
      setOpen(false);
    };
    document.addEventListener("mousedown", handlePointerDown);
    return () => document.removeEventListener("mousedown", handlePointerDown);
  }, [open]);

  return (
    <div className="filters-anchor" ref={anchorRef}>
      <HoverTooltip label="Filters" placement="bottom">
        <button
          ref={triggerRef}
          type="button"
          className={`btn-icon filters-trigger ${activeFilters.size > 0 ? "active" : ""}`}
          aria-label={activeFilters.size > 0 ? `Filters, ${activeFilters.size} active` : "Filters"}
          aria-haspopup="menu"
          aria-expanded={open}
          onClick={() => setOpen((current) => !current)}
        >
          <ListFilter size={ICON_SIZE.lg} />
          {activeFilters.size > 0 ? <span className="filters-badge" aria-hidden="true">{activeFilters.size}</span> : null}
        </button>
      </HoverTooltip>
      {open ? <FiltersMenu activeFilters={activeFilters} onToggleFilter={onToggleFilter} onClose={() => {
        setOpen(false);
        triggerRef.current?.focus();
      }} /> : null}
    </div>
  );
}

function FiltersMenu({
  activeFilters,
  onToggleFilter,
  onClose,
}: {
  activeFilters: Set<MessageFilterKind>;
  onToggleFilter(kind: MessageFilterKind): void;
  onClose(): void;
}) {
  useEscapeDismiss(onClose);
  return (
    <div className="filters-menu" role="menu" aria-label="Filters">
      <div className="filters-menu-title">Filters</div>
      {MESSAGE_FILTER_OPTIONS.map((option) => {
        const isActive = activeFilters.has(option.kind);
        return (
          <button
            key={option.kind}
            type="button"
            role="menuitemcheckbox"
            aria-checked={isActive}
            className={`filters-menu-item ${isActive ? "active" : ""}`}
            onClick={() => onToggleFilter(option.kind)}
          >
            <span className="filters-menu-item-label">
              <span className="filters-menu-item-check" aria-hidden="true">{isActive ? <Check size={ICON_SIZE.xs} /> : null}</span>
              {option.label}
            </span>
            {option.shortcutKey ? <span className="filters-menu-item-keys"><kbd>shift</kbd><kbd>{option.shortcutKey}</kbd></span> : null}
          </button>
        );
      })}
    </div>
  );
}

export function HoverTooltip({
  children,
  label,
  title,
  placement = "right",
  shortcut,
  hint,
  hintId,
}: {
  children: ReactNode;
  label?: string;
  title?: string;
  placement?: "right" | "bottom" | "bottom-start";
  shortcut?: string;
  /** A secondary line under the label; give `hintId` so a control can reference it with aria-describedby. */
  hint?: string;
  hintId?: string;
}) {
  const tooltipLabel = label ?? title;
  if (!tooltipLabel) throw new Error("HoverTooltip requires a label or title");
  return (
    <span className={`tooltip-anchor tooltip-${placement}`} title={title}>
      {children}
      <span className="hover-tooltip" role="tooltip"><strong>{tooltipLabel}</strong>{shortcut ? <kbd>{formatShortcut(shortcut)}</kbd> : null}{hint ? <span className="hover-tooltip-hint" id={hintId}>{hint}</span> : null}</span>
    </span>
  );
}

export function ActionButton({
  children,
  label,
  onClick,
  shortcut,
  disabled = false,
  expanded,
}: {
  children: ReactNode;
  label: string;
  onClick(): void;
  shortcut?: string;
  disabled?: boolean;
  /** For a button that shows and hides a panel: whether the panel is showing. */
  expanded?: boolean;
}) {
  return <button className="btn-icon action-button" aria-label={shortcut ? `${label} (${formatShortcut(shortcut)})` : label} aria-expanded={expanded} disabled={disabled} onClick={onClick}>{children}<span>{label}</span>{shortcut ? <kbd>{formatShortcut(shortcut)}</kbd> : null}</button>;
}

export function CommandPalette({
  context,
  execute,
  extraCommands = [],
  onClose,
  searchNotes,
  onOpenNote,
}: {
  context: CommandContext;
  execute(command: Command): void;
  extraCommands?: Command[];
  onClose(): void;
  /** Lists notes matching the typed text below the commands. */
  searchNotes?(query: string, limit: number): Promise<NoteSearchHit[]>;
  onOpenNote?(noteId: string): void;
}) {
  const [filter, setFilter] = useState("");
  const [noteHits, setNoteHits] = useState<NoteSearchHit[]>([]);
  const inputRef = useRef<HTMLInputElement>(null);
  useEffect(() => inputRef.current?.focus(), []);
  useEffect(() => {
    const query = filter.trim();
    if (!query || !searchNotes || !onOpenNote) { setNoteHits([]); return; }
    let active = true;
    const timer = window.setTimeout(() => {
      void searchNotes(query, PALETTE_NOTE_LIMIT).then(
        (found) => { if (active) setNoteHits(found.slice(0, PALETTE_NOTE_LIMIT)); },
        (reason) => { if (active) setNoteHits([]); logBackgroundFailure("Searching notes from the palette")(reason); },
      );
    }, PALETTE_NOTE_DELAY_MS);
    return () => { active = false; window.clearTimeout(timer); };
  }, [filter, searchNotes, onOpenNote]);
  // Commands that can run now come first, so a shortcut that is off (plain
  // keys while composing, say) never sits above the one that works.
  useWorkspaceCommandVersion();
  const matching = [...commands, ...extraCommands].filter((command) => commandMatchesFilter(command, filter));
  const visible = [...matching.filter((command) => command.enabled(context)), ...matching.filter((command) => !command.enabled(context))];
  return (
    <Modal title="Command Palette" onClose={onClose} shortcutScope="palette" initialFocusRef={inputRef}>
      <label className="palette-search">
        <Search size={ICON_SIZE.lg} />
        <input ref={inputRef} {...SEARCH_INPUT_ATTRIBUTES} value={filter} onChange={(event) => setFilter(event.target.value)} placeholder="Type a command or search notes" aria-label="Filter Commands" />
      </label>
      <div className="command-list">
        {visible.map((command) => (
          <button key={command.id} className="command-item" disabled={!command.enabled(context)} onClick={() => { execute(command); onClose(); }}>
            <span><small>{command.group}</small>{command.title}</span>
            <span>{command.keys.map((key) => <ShortcutKeys key={key} shortcut={key} />)}</span>
          </button>
        ))}
        {noteHits.length && onOpenNote ? (
          <section className="command-section" aria-label="Notes">
            {noteHits.map((hit) => (
              <button key={hit.id} className="command-item command-note" onClick={() => { onOpenNote(hit.id); onClose(); }}>
                <span><small>Note</small>{noteLabel(hit)}<small className="command-note-snippet"><NoteMatchSnippet text={hit.matchSnippet} /></small></span>
              </button>
            ))}
          </section>
        ) : null}
      </div>
    </Modal>
  );
}

export function ShortcutHelp({ extraCommands = [], onClose }: { extraCommands?: Command[]; onClose(): void }) {
  return (
    <Modal title="Keyboard Shortcuts" className="shortcut-help-modal" onClose={onClose}>
      <p className="shortcut-help-intro">Use ThreeStrands without leaving the keyboard.</p>
      <div className="shortcut-help-groups">
        {shortcutGroups(extraCommands).map(({ group, entries }) => (
          <section key={group} aria-labelledby={`shortcut-group-${group.toLowerCase()}`}>
            <h3 id={`shortcut-group-${group.toLowerCase()}`}>{group}</h3>
            <dl>{entries.map((entry) => <div key={entry.id}><dt>{entry.title}</dt><dd>{entry.keys.map((key) => <ShortcutKeys key={key} shortcut={key} />)}</dd></div>)}</dl>
          </section>
        ))}
      </div>
    </Modal>
  );
}

function ShortcutKeys({ shortcut }: { shortcut: string }) {
  return <span className="shortcut-keys">{shortcutDisplaySteps(shortcut).map((step, index) => <span key={index}>{index > 0 ? <small>then</small> : null}<kbd>{step}</kbd></span>)}</span>;
}

export function Modal({
  backdropClassName,
  beforeHeading,
  className,
  children,
  dismissible = true,
  initialFocusRef,
  onClose,
  shortcutScope = "modal",
  title,
}: {
  backdropClassName?: string;
  beforeHeading?: ReactNode;
  className?: string;
  children: ReactNode;
  /** When false, Escape, a backdrop click, and the header close button do
   * nothing — the dialog's own content must offer the only way out. Escape
   * is still claimed so it cannot fall through to a modal underneath. */
  dismissible?: boolean;
  initialFocusRef?: RefObject<HTMLElement | null>;
  onClose(): void;
  shortcutScope?: "modal" | "palette";
  title: string;
}) {
  const modalId = useId();
  const topModal = useTopModal();
  const backdropRef = useRef<HTMLDivElement>(null);
  const dialogRef = useRef<HTMLDivElement>(null);
  const previousFocusRef = useRef<HTMLElement | null>(document.activeElement instanceof HTMLElement ? document.activeElement : null);
  const dismiss = dismissible ? onClose : () => {};
  useEscapeDismiss(dismiss);
  useLayoutEffect(() => {
    if (backdropRef.current) return registerModal(backdropRef.current, modalId);
    return undefined;
  }, [modalId]);

  useEffect(() => {
    const backdrop = backdropRef.current;
    const previousFocus = previousFocusRef.current;
    // Never hide a modal stacked above this one: when two modals mount in
    // the same commit, the later backdrop already exists when this runs.
    const stackedAbove = (element: Element) =>
      element.classList.contains("modal-backdrop")
      && Boolean(backdrop && backdrop.compareDocumentPosition(element) & Node.DOCUMENT_POSITION_FOLLOWING);
    const background = [...document.body.children].filter((element) => element !== backdrop && !stackedAbove(element));
    const previousBackgroundState = background.map((element) => ({
      element,
      ariaHidden: element.getAttribute("aria-hidden"),
      inert: (element as HTMLElement).inert,
    }));
    for (const element of background) {
      element.setAttribute("aria-hidden", "true");
      (element as HTMLElement).inert = true;
    }

    const currentFocus = document.activeElement instanceof HTMLElement && dialogRef.current?.contains(document.activeElement)
      ? document.activeElement
      : null;
    const focusTarget = initialFocusRef?.current
      ?? currentFocus
      ?? dialogRef.current?.querySelector<HTMLElement>("[autofocus], [data-autofocus], input:not([disabled]), textarea:not([disabled]), select:not([disabled]), button:not([disabled], [data-recording-reminder-action]), [href], [tabindex]:not([tabindex='-1'])")
      ?? dialogRef.current;
    focusTarget?.focus();

    return () => {
      for (const { element, ariaHidden, inert } of previousBackgroundState) {
        if (ariaHidden === null) element.removeAttribute("aria-hidden");
        else element.setAttribute("aria-hidden", ariaHidden);
        (element as HTMLElement).inert = inert;
      }
      previousFocus?.focus({ preventScroll: true });
    };
  }, [initialFocusRef]);

  const trapFocus = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "Tab") return;
    const focusable = [...(dialogRef.current?.querySelectorAll<HTMLElement>(
      "button:not([disabled]), [href], input:not([disabled]), textarea:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex='-1'])",
    ) ?? [])].filter((element) => !element.hidden && element.getAttribute("aria-hidden") !== "true");
    if (focusable.length === 0) {
      event.preventDefault();
      dialogRef.current?.focus();
      return;
    }
    const first = focusable[0];
    const last = focusable.at(-1);
    if (!first || !last) return;
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };

  return createPortal(
    <div ref={backdropRef} className={`modal-backdrop${backdropClassName ? ` ${backdropClassName}` : ""}`} role="presentation" onMouseDown={dismiss}>
      <div
        ref={dialogRef}
        className={`modal${className ? ` ${className}` : ""}`}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        data-shortcut-scope={shortcutScope}
        tabIndex={-1}
        onKeyDown={trapFocus}
        onMouseDown={(event) => event.stopPropagation()}
      >
        {beforeHeading}
        <header>
          <h2>{title}</h2>
          {dismissible ? <button className="btn-icon" aria-label="Close" onClick={onClose}><X size={ICON_SIZE.lg} /></button> : null}
          {topModal === modalId ? <RecordingStopReminder /> : null}
        </header>
        {children}
      </div>
    </div>,
    document.body,
  );
}
