import { ChevronDown, ChevronRight, Plus, X } from "lucide-react";
import { useId, useState, type RefObject } from "react";
import { ICON_SIZE } from "./iconSizes";
import type { FollowThroughItem } from "./domain";
import { MAX_FOLLOW_THROUGH_ITEMS, type ReviewItem } from "./meetingFollowThrough";
import { formatElapsed } from "./recordingPolicy";
import { AutoGrowingTextarea } from "./FollowThroughSummarySection";

type Kind = FollowThroughItem["kind"];

const KIND_LABEL: Record<Exclude<Kind, "link">, string> = {
  decision: "Decision",
  task: "Task",
  checklist: "Checklist",
  action: "Not Tracked",
  waiting: "Waiting On",
  question: "Open Question",
};
/** Shown in an empty item, which keeps its field look (see styles.css) so a new one is easy to find. */
const KIND_PLACEHOLDER: Record<Exclude<Kind, "link">, string> = {
  decision: "What was decided?",
  task: "What needs doing?",
  checklist: "What needs doing?",
  action: "What needs doing?",
  waiting: "What are you waiting on?",
  question: "What's still open?",
};
const ITEM_GROUPS: ReadonlyArray<{ kind: Kind; label: string }> = [
  { kind: "decision", label: "Decisions" },
  { kind: "task", label: "Tasks" },
  { kind: "checklist", label: "Checklist Items" },
  { kind: "action", label: "Untracked Actions" },
  { kind: "waiting", label: "Waiting On" },
  { kind: "question", label: "Open Questions" },
  { kind: "link", label: "Linked Tasks" },
];

export function FollowThroughItemsColumn({
  items,
  otherActions,
  hasSuggested,
  saving,
  expandedEvidence,
  sideBySide,
  panelSource,
  sourcePanelId,
  sourceToggleId,
  onToggleEvidence,
  waitingAccountId,
  lastText,
  movedKind,
  movedItemId,
  firstRef,
  onItemTextChange,
  onRemoveItem,
  onConvertKind,
  onItemFollowUpChange,
  onAddItem,
  onIncludeOtherAction,
}: {
  items: ReviewItem[];
  otherActions: ReviewItem[];
  hasSuggested: boolean;
  saving: boolean;
  expandedEvidence: ReadonlySet<string>;
  sideBySide: boolean;
  panelSource: { id: string } | null;
  sourcePanelId: string;
  sourceToggleId(id: string): string;
  onToggleEvidence(id: string): void;
  waitingAccountId: string | null;
  lastText: RefObject<HTMLTextAreaElement | null>;
  movedKind: RefObject<HTMLSelectElement | null>;
  movedItemId: string | null;
  firstRef: RefObject<HTMLButtonElement | null>;
  onItemTextChange(id: string, text: string): void;
  onRemoveItem(id: string): void;
  onConvertKind(item: ReviewItem, kind: Exclude<Kind, "link">): void;
  onItemFollowUpChange(id: string, followUp: string): void;
  onAddItem(item: FollowThroughItem): void;
  onIncludeOtherAction(other: ReviewItem, target: "task" | "action" | "waiting"): void;
}) {
  const groupsId = useId();
  const [showOtherActions, setShowOtherActions] = useState(false);
  return <>
    <fieldset className="follow-through-items" disabled={saving}>
      <legend>Decisions and Actions</legend>
      {hasSuggested ? <p className="modal-form-hint follow-through-suggested-hint">Suggested from the transcript — edit or remove any item before saving.</p> : null}
      {items.length === 0 ? <p className="modal-form-hint">Nothing added yet.</p> : null}
      {ITEM_GROUPS.map(({ kind, label }) => {
        const groupItems = items
          .map((item, index) => ({ item, index }))
          .filter(({ item }) => item.kind === kind);
        if (groupItems.length === 0) return null;
        const headingId = `${groupsId}-${kind}`;
        return <div key={kind} className="follow-through-group">
          <h3 id={headingId}>{label}</h3>
          <ul role="list" aria-labelledby={headingId}>
            {groupItems.map(({ item, index }) => {
              const evidence = item.evidence ?? [];
              const firstEvidence = evidence[0];
              const evidenceOpen = expandedEvidence.has(item.id);
              const sourceShown = panelSource?.id === item.id;
              const evidenceShown = sideBySide ? sourceShown : evidenceOpen;
              return <li key={item.id} className={`follow-through-item${sourceShown ? " follow-through-item-sourced" : ""}`}>
                {item.kind === "link"
                  ? <span className="follow-through-linked">{item.title}</span>
                  : <AutoGrowingTextarea
                    ref={index === items.length - 1 ? lastText : undefined}
                    className="follow-through-item-text"
                    rows={1}
                    aria-label={`Item ${index + 1}`}
                    placeholder={KIND_PLACEHOLDER[item.kind]}
                    value={item.text}
                    maxLength={2000}
                    onChange={(change) => onItemTextChange(item.id, change.target.value)}
                  />}
                <button type="button" className="btn-icon btn-icon-sm" aria-label={`Remove Item ${index + 1}`} title="Remove" onClick={() => onRemoveItem(item.id)}><X size={ICON_SIZE.sm} aria-hidden="true" /></button>
                {item.kind !== "link" || item.suggested || firstEvidence ? <div className="follow-through-item-meta">
                  {firstEvidence ? <button
                    type="button"
                    id={sourceToggleId(item.id)}
                    className="follow-through-evidence-toggle"
                    aria-expanded={evidenceShown}
                    aria-controls={sourceShown ? sourcePanelId : undefined}
                    onClick={() => onToggleEvidence(item.id)}
                  >
                    Source · {formatElapsed(firstEvidence.startMs)} ({evidence.length} {evidence.length === 1 ? "line" : "lines"})
                    {evidenceShown ? <ChevronDown size={ICON_SIZE.xs} aria-hidden="true" /> : <ChevronRight size={ICON_SIZE.xs} aria-hidden="true" />}
                  </button> : null}
                  {/* The column hint and the Source toggle already say an item came from the transcript; the tag only names an owner. */}
                  {item.suggested && item.owner === "you" ? <span className="follow-through-owner-tag">Yours</span> : null}
                  {item.kind !== "link" ? <select
                    ref={item.id === movedItemId ? movedKind : undefined}
                    className="follow-through-item-kind"
                    aria-label={`Kind of Item ${index + 1}`}
                    value={item.kind}
                    onChange={(change) => onConvertKind(item, change.target.value as Exclude<Kind, "link">)}
                  >
                    {(Object.keys(KIND_LABEL) as Exclude<Kind, "link">[]).map((kind) => <option key={kind} value={kind} disabled={kind === "waiting" && !waitingAccountId && item.kind !== "waiting"}>{KIND_LABEL[kind]}</option>)}
                  </select> : null}
                  {item.kind === "waiting" ? <label>Follow up
                    <input
                      type="date"
                      className="follow-through-item-follow-up"
                      aria-label={`Follow-up date for Item ${index + 1}`}
                      value={item.followUp}
                      onChange={(change) => onItemFollowUpChange(item.id, change.target.value)}
                    />
                  </label> : null}
                </div> : null}
                {firstEvidence && evidenceOpen && !sideBySide ? <div className="follow-through-evidence">
                  {evidence.map((ev, evIndex) => (
                    <span key={`${ev.segmentId}:${evIndex}`}>[{formatElapsed(ev.startMs)}] {ev.speakerLabel}: “{ev.text}”</span>
                  ))}
                </div> : null}
              </li>;
            })}
          </ul>
        </div>;
      })}
      <div className="follow-through-add">
        <button ref={firstRef} type="button" className="btn btn-sm" disabled={items.length >= MAX_FOLLOW_THROUGH_ITEMS} onClick={() => onAddItem({ kind: "decision", text: "" })}><Plus size={ICON_SIZE.sm} aria-hidden="true" />Add Decision</button>
        <button type="button" className="btn btn-sm" disabled={items.length >= MAX_FOLLOW_THROUGH_ITEMS} onClick={() => onAddItem({ kind: "task", text: "" })}><Plus size={ICON_SIZE.sm} aria-hidden="true" />Add Action</button>
        <button type="button" className="btn btn-sm" disabled={items.length >= MAX_FOLLOW_THROUGH_ITEMS} onClick={() => onAddItem({ kind: "question", text: "" })}><Plus size={ICON_SIZE.sm} aria-hidden="true" />Add Question</button>
      </div>
    </fieldset>

    {otherActions.length > 0 ? <div className="follow-through-others">
      <button
        type="button"
        className="follow-through-evidence-toggle follow-through-others-toggle"
        aria-expanded={showOtherActions}
        onClick={() => setShowOtherActions((open) => !open)}
      >
        {showOtherActions ? <ChevronDown size={ICON_SIZE.xs} aria-hidden="true" /> : <ChevronRight size={ICON_SIZE.xs} aria-hidden="true" />}
        Others&apos; Actions ({otherActions.length})
      </button>
      {showOtherActions ? <>
        <p className="modal-form-hint follow-through-suggested-hint">Not included in the saved note unless you add them.</p>
        {!waitingAccountId ? <p className="modal-form-hint">No mail or calendar account is connected on this device, so an action can’t be saved as Waiting On.</p> : null}
        <div className="follow-through-others-list">
          {otherActions.map((other) => {
            const evidenceCount = other.evidence?.length ?? 0;
            const evidenceOpen = evidenceCount > 0 && expandedEvidence.has(other.id);
            const sourceShown = panelSource?.id === other.id;
            const evidenceShown = sideBySide ? sourceShown : evidenceOpen;
            const atLimit = items.length >= MAX_FOLLOW_THROUGH_ITEMS;
            return <div key={other.id} className={`follow-through-other-card${sourceShown ? " follow-through-item-sourced" : ""}`}>
              <div className="follow-through-other-row">
                <span className="follow-through-other-text">{other.kind === "link" ? other.title : other.text}</span>
                <div className="follow-through-other-actions">
                  <button type="button" className="btn btn-sm" disabled={saving || atLimit} onClick={() => onIncludeOtherAction(other, "task")}>My Task</button>
                  <button type="button" className="btn btn-sm" disabled={saving || atLimit} onClick={() => onIncludeOtherAction(other, "action")}>Include</button>
                  <button type="button" className="btn btn-sm" disabled={saving || atLimit || !waitingAccountId} title={!waitingAccountId ? "Waiting On needs a mail or calendar account" : undefined} onClick={() => onIncludeOtherAction(other, "waiting")}>Waiting On</button>
                </div>
              </div>
              <div className="follow-through-item-meta">
                {evidenceCount > 0 ? <button
                  type="button"
                  id={sourceToggleId(other.id)}
                  className="follow-through-evidence-toggle"
                  aria-expanded={evidenceShown}
                  aria-controls={sourceShown ? sourcePanelId : undefined}
                  onClick={() => onToggleEvidence(other.id)}
                >
                  {evidenceShown ? <ChevronDown size={ICON_SIZE.xs} aria-hidden="true" /> : <ChevronRight size={ICON_SIZE.xs} aria-hidden="true" />}
                  Source · {formatElapsed(other.evidence![0]!.startMs)} ({evidenceCount} {evidenceCount === 1 ? "line" : "lines"})
                </button> : null}
                <span className="follow-through-owner-tag">{other.assignee ? `Other · ${other.assignee}` : other.owner === "unclear" ? "Unassigned" : "Other"}</span>
              </div>
              {evidenceOpen && !sideBySide ? <div className="follow-through-evidence">
                {other.evidence!.map((ev, evIndex) => (
                  <span key={`${ev.segmentId}:${evIndex}`}>[{formatElapsed(ev.startMs)}] {ev.speakerLabel}: “{ev.text}”</span>
                ))}
              </div> : null}
            </div>;
          })}
        </div>
      </> : null}
    </div> : null}
  </>;
}
