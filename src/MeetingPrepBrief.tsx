import { Calendar, CheckSquare, ChevronDown, ChevronRight, Handshake, Mail, NotebookText, Plus, Sparkles, X } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type FormEvent } from "react";
import { Modal } from "./AppChrome";
import { AttachmentIcon } from "./AttachmentIcon";
import { AutoGrowingTextarea } from "./FollowThroughSummarySection";
import { readAiRequestConfig } from "./aiSettings";
import { formatEventTime } from "./calendarTime";
import { mailClient } from "./data/client";
import type {
  MeetingAgendaSave,
  MeetingCommitment,
  MeetingContext,
  MeetingEvidenceCitation,
  MeetingFollowUpItem,
  MeetingNoteSource,
  MeetingPrepBrief,
  MeetingPrepSelection,
  MeetingPrepSourceItem,
  MeetingSourcePreview,
  ScheduleEvent,
} from "./domain";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { useMeetingNoteDateFormat } from "./meetingNoteDateFormat";
import { meetingDate } from "./meetingNoteEntry";
import { defaultMeetingEntry } from "./meetingPrep";
import { addMeetingToDailyNote, saveMeetingAgenda } from "./noteCapture";
import type { NoteReference } from "./noteEntities";
import { meetingNoteTitle } from "./noteMeetings";
import { submitOnModEnter } from "./submitOnModEnter";

export const MAX_AGENDA_ITEMS = 30;
export const MAX_AGENDA_ITEM_CHARS = 500;

export type EditableAgendaItem = {
  id: string;
  section: "agenda" | "followUp";
  text: string;
  checked: boolean;
  owner?: MeetingFollowUpItem["owner"];
  citations: MeetingEvidenceCitation[];
  suggested: boolean;
};

export type MeetingAgendaDraft = {
  brief: MeetingPrepBrief | null;
  selection: MeetingPrepSelection | null;
  generatedRevision: string | null;
  items: EditableAgendaItem[];
  destinationNoteId: string | null;
  newNoteMode: "newLinkedNote" | "dailyNote";
  operationId: string;
};

const SOURCE_KIND_LABELS: Record<MeetingPrepSourceItem["kind"], string> = {
  event: "Invitation",
  note: "Notes",
  conversation: "Conversations",
  promise: "Open promises",
  commitment: "Open commitments",
  file: "Files",
};

const SOURCE_KIND_ORDER: readonly MeetingPrepSourceItem["kind"][] = [
  "event",
  "note",
  "conversation",
  "promise",
  "commitment",
  "file",
];

const OWNER_LABELS: Record<string, string> = {
  you: "You",
  attendee: "Attendee",
  unclear: "Unclear",
};

const dayLabel = (date: string) =>
  new Date(`${date}T00:00:00`).toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" });

const destinationLabel = (source: Pick<MeetingNoteSource, "dailyDate" | "title">) =>
  source.dailyDate ? `Daily note, ${dayLabel(source.dailyDate)}` : source.title;

function dedupeMeetingDestinations(context: MeetingContext): MeetingNoteSource[] {
  const seen = new Set<string>();
  return context.thisMeeting.items.filter((source) => !seen.has(source.noteId) && Boolean(seen.add(source.noteId)));
}

function briefToEditableItems(brief: MeetingPrepBrief): EditableAgendaItem[] {
  const agenda = brief.agendaItems.map((item) => ({
    id: crypto.randomUUID(),
    section: "agenda" as const,
    text: item.detail ? `${item.topic} — ${item.detail}` : item.topic,
    checked: true,
    citations: item.citations,
    suggested: true,
  }));
  const followUps = brief.followUps.map((item) => ({
    id: crypto.randomUUID(),
    section: "followUp" as const,
    text: item.text,
    checked: true,
    owner: item.owner,
    citations: item.citations,
    suggested: true,
  }));
  return [...agenda, ...followUps];
}

function formatSavedLine(item: EditableAgendaItem): string {
  const trimmed = item.text.trim();
  if (item.section === "followUp" && !/^follow-up:/i.test(trimmed)) {
    return `Follow-up: ${trimmed}`;
  }
  return trimmed;
}

function createEmptyDraft(context: MeetingContext): MeetingAgendaDraft {
  const destinations = dedupeMeetingDestinations(context);
  const defaultDest = destinations.find((source) => source.kind === "excerpt")?.noteId ?? destinations[0]?.noteId ?? null;
  return {
    brief: null,
    selection: null,
    generatedRevision: null,
    items: [],
    destinationNoteId: defaultDest,
    newNoteMode: "newLinkedNote",
    operationId: crypto.randomUUID(),
  };
}

function selectionFromPreview(preview: MeetingSourcePreview): MeetingPrepSelection {
  const noteIds = preview.sources
    .filter((item) => item.kind === "note" && item.selected && !item.excludedByNoteSetting)
    .map((item) => item.id);
  const threadIds = preview.sources
    .filter((item) => item.kind === "conversation" && item.selected)
    .map((item) => item.id);
  const has = (kind: MeetingPrepSourceItem["kind"]) =>
    preview.sources.some((item) => item.kind === kind && item.selected);
  return {
    noteIds,
    threadIds,
    includeInviteDescription: has("event"),
    includeCommitments: has("commitment"),
    includePromises: has("promise"),
    includeFiles: has("file"),
  };
}

function toggleSourceInSelection(
  preview: MeetingSourcePreview,
  item: MeetingPrepSourceItem,
  checked: boolean,
): MeetingPrepSelection {
  const current = selectionFromPreview(preview);
  if (item.kind === "note") {
    const next = new Set(current.noteIds ?? []);
    if (checked) next.add(item.id);
    else next.delete(item.id);
    return { ...current, noteIds: [...next] };
  }
  if (item.kind === "conversation") {
    const next = new Set(current.threadIds ?? []);
    if (checked) next.add(item.id);
    else next.delete(item.id);
    return { ...current, threadIds: [...next] };
  }
  if (item.kind === "event") return { ...current, includeInviteDescription: checked };
  if (item.kind === "commitment") return { ...current, includeCommitments: checked };
  if (item.kind === "promise") return { ...current, includePromises: checked };
  return { ...current, includeFiles: checked };
}

function sourceIcon(kind: string, title: string) {
  if (kind === "note") return <NotebookText size={ICON_SIZE.xs} aria-hidden="true" />;
  if (kind === "conversation") return <Mail size={ICON_SIZE.xs} aria-hidden="true" />;
  if (kind === "promise") return <Handshake size={ICON_SIZE.xs} aria-hidden="true" />;
  if (kind === "commitment") return <CheckSquare size={ICON_SIZE.xs} aria-hidden="true" />;
  if (kind === "file") return <AttachmentIcon filename={title} mimeType="" size="sm" />;
  return <Calendar size={ICON_SIZE.xs} aria-hidden="true" />;
}

/**
 * Unified two-column dialog for reviewing local AI sources, generating a
 * source-cited meeting agenda, editing/adding topics, and saving selected
 * items directly to a chosen note (with Undo).
 */
export function MeetingPrepAgendaDialog({
  event,
  reference,
  context,
  mailScope,
  ownAddresses,
  initialDraft,
  onDraftChange,
  onClose,
  onOpenNote,
  onOpenThread,
  onOpenTask,
  onAgendaSaved,
}: {
  event: ScheduleEvent;
  reference: NoteReference;
  context: MeetingContext;
  mailScope: string[] | null;
  ownAddresses: readonly string[];
  initialDraft: MeetingAgendaDraft | null;
  onDraftChange(draft: MeetingAgendaDraft): void;
  onClose(): void;
  onOpenNote(noteId: string, href?: string): void;
  onOpenThread(threadId: string): void;
  onOpenTask(commitment: MeetingCommitment): void;
  onAgendaSaved?(saved: MeetingAgendaSave & { undo(): Promise<void> }): void;
}) {
  const [draft, setDraft] = useState<MeetingAgendaDraft>(() => initialDraft ?? createEmptyDraft(context));
  const draftRef = useRef(draft);
  const [preview, setPreview] = useState<MeetingSourcePreview | null>(null);
  const [loading, setLoading] = useState(true);
  const [generating, setGenerating] = useState(false);
  const [saving, setSaving] = useState(false);
  const [aiError, setAiError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [sourcesOpen, setSourcesOpen] = useState(() => !initialDraft?.brief?.recentContext.length);
  const [focusNew, setFocusNew] = useState(false);
  const generateButtonRef = useRef<HTMLButtonElement>(null);
  const lastItemRef = useRef<HTMLTextAreaElement>(null);
  const placementId = useId();
  const sourcesBodyId = useId();

  useEffect(() => {
    draftRef.current = draft;
  }, [draft]);

  const updateDraft = (updater: (current: MeetingAgendaDraft) => MeetingAgendaDraft) => {
    const next = updater(draftRef.current);
    draftRef.current = next;
    setDraft(next);
    onDraftChange(next);
  };

  useEffect(() => {
    if (focusNew) {
      lastItemRef.current?.focus();
      setFocusNew(false);
    }
  }, [focusNew]);

  useEffect(() => {
    let active = true;
    setLoading(true);
    setAiError(null);
    void mailClient
      .meetingSourcePreview(reference, mailScope, draft.selection)
      .then((next) => {
        if (!active) return;
        setPreview(next);
        setLoading(false);
      })
      .catch((reason) => {
        if (!active) return;
        setAiError(errorMessage(reason));
        setLoading(false);
      });
    return () => { active = false; };
  }, [reference, mailScope, draft.selection]);

  const destinations = useMemo(() => dedupeMeetingDestinations(context), [context]);
  const defaultDestinationId = destinations.find((candidate) => candidate.kind === "excerpt")?.noteId ?? destinations[0]?.noteId ?? null;
  const effectiveDestinationId = draft.destinationNoteId && destinations.some((d) => d.noteId === draft.destinationNoteId)
    ? draft.destinationNoteId
    : defaultDestinationId;
  const destination = destinations.find((candidate) => candidate.noteId === effectiveDestinationId) ?? null;

  const eventDay = meetingDate(event);
  const dateFormat = useMeetingNoteDateFormat();
  const linkedNoteTitle = meetingNoteTitle(event.title, eventDay, dateFormat);
  const placement = destination
    ? (destination.kind === "excerpt"
      ? `Adds under this meeting's line in ${destinationLabel(destination)}.`
      : `Appends an Agenda section to “${destination.title}”.`)
    : (draft.newNoteMode === "newLinkedNote"
      ? `Creates “${linkedNoteTitle}” and links it under Meetings in the daily note for ${dayLabel(eventDay)}.`
      : `Adds this meeting and its agenda under Meetings in the daily note for ${dayLabel(eventDay)}.`);

  const selectedCount = useMemo(
    () => preview?.sources.filter((item) => item.selected && !item.excludedByNoteSetting).length ?? 0,
    [preview],
  );

  const grouped = useMemo(() => {
    if (!preview) return [];
    return SOURCE_KIND_ORDER
      .map((kind) => ({
        kind,
        label: SOURCE_KIND_LABELS[kind],
        items: preview.sources.filter((item) => item.kind === kind),
      }))
      .filter((group) => group.items.length > 0);
  }, [preview]);

  const sourcesChangedSinceGeneration = Boolean(
    draft.brief
    && preview
    && draft.generatedRevision
    && preview.payloadRevision !== draft.generatedRevision,
  );

  const overBudget = Boolean(preview?.overBudget);
  const canGenerate = Boolean(preview && !loading && !generating && !saving && !overBudget && selectedCount > 0);

  const selectedLines = useMemo(
    () => draft.items
      .filter((item) => item.checked && item.text.trim().length > 0)
      .map(formatSavedLine),
    [draft.items],
  );
  const canSave = selectedLines.length > 0 && !saving && !generating;

  const handleToggleSource = (item: MeetingPrepSourceItem, checked: boolean) => {
    if (!preview || item.excludedByNoteSetting || generating || saving) return;
    const nextSelection = toggleSourceInSelection(preview, item, checked);
    updateDraft((current) => ({ ...current, selection: nextSelection }));
  };

  const handleGenerate = async () => {
    if (!preview || generating || loading || saving || preview.overBudget || selectedCount === 0) return;
    setGenerating(true);
    setAiError(null);
    try {
      const config = readAiRequestConfig("preparing a meeting agenda", "meetingPrep");
      const effectiveSelection = selectionFromPreview(preview);
      const brief = await mailClient.prepareMeetingBrief(
        reference,
        mailScope,
        effectiveSelection,
        preview.payloadRevision,
        config.provider,
        config.model,
        config.endpoint,
        config.reasoning,
      );
      const generatedItems = briefToEditableItems(brief);
      updateDraft((current) => ({
        ...current,
        brief,
        selection: effectiveSelection,
        generatedRevision: preview.payloadRevision,
        items: [...current.items.filter((item) => !item.suggested), ...generatedItems],
      }));
      if (brief.recentContext.length > 0) {
        setSourcesOpen(false);
      }
    } catch (reason) {
      setAiError(errorMessage(reason));
    } finally {
      setGenerating(false);
    }
  };

  const openCitation = (citation: MeetingEvidenceCitation) => {
    if (citation.kind === "note") {
      onClose();
      onOpenNote(citation.id);
      return;
    }
    if (citation.kind === "conversation" || citation.kind === "promise") {
      onClose();
      onOpenThread(citation.id);
      return;
    }
    if (citation.kind === "commitment") {
      const found = context.commitments.items.find((item) => item.id === citation.id);
      onClose();
      onOpenTask(found ?? {
        id: citation.id,
        title: citation.title,
        status: "open",
        noteId: null,
        threadId: null,
        accountId: null,
        origin: "meetingNote",
        candidate: false,
      });
      return;
    }
    if (citation.kind === "file") {
      const file = context.files?.items.find((item) => item.attachmentId === citation.id);
      if (file?.source === "mail" && file.threadId) {
        onClose();
        onOpenThread(file.threadId);
      } else if (file?.source === "note" && file.noteId) {
        onClose();
        onOpenNote(file.noteId);
      }
    }
  };

  const renderCitations = (citations: readonly MeetingEvidenceCitation[]) => {
    if (citations.length === 0) return null;
    return (
      <div className="meeting-prep-citations">
        {citations.map((citation) => {
          const interactive = citation.kind === "note"
            || citation.kind === "conversation"
            || citation.kind === "promise"
            || citation.kind === "commitment"
            || (citation.kind === "file" && Boolean(context.files?.items.find((item) => item.attachmentId === citation.id)));
          return interactive ? (
            <button
              key={citation.sourceId}
              type="button"
              className="meeting-prep-citation"
              onClick={() => openCitation(citation)}
            >
              {sourceIcon(citation.kind, citation.title)}
              <span>{citation.title}</span>
            </button>
          ) : (
            <span key={citation.sourceId} className="meeting-prep-citation is-static">
              {sourceIcon(citation.kind, citation.title)}
              <span>{citation.title}</span>
            </span>
          );
        })}
      </div>
    );
  };

  const handleSave = async (submitted: FormEvent) => {
    submitted.preventDefault();
    if (!canSave) return;
    setSaving(true);
    setSaveError(null);
    try {
      let saved: MeetingAgendaSave & { undo(): Promise<void> };
      if (destination) {
        saved = await saveMeetingAgenda(
          event,
          ownAddresses,
          { noteId: destination.noteId, dailyDate: destination.dailyDate, revision: destination.revision },
          draft.operationId,
          selectedLines,
        );
      } else if (draft.newNoteMode === "dailyNote") {
        saved = await saveMeetingAgenda(event, ownAddresses, null, draft.operationId, selectedLines);
      } else {
        const entry = { ...(await defaultMeetingEntry(event, ownAddresses)), linkNote: true, dateFormat };
        const created = await addMeetingToDailyNote(eventDay, entry);
        const target = created.meetingNote ?? created.note;
        try {
          saved = await saveMeetingAgenda(
            event,
            ownAddresses,
            { noteId: target.id, dailyDate: target.dailyDate, revision: target.updatedAt },
            draft.operationId,
            selectedLines,
            async (note) => {
              await created.undo({
                meetingNoteVersion: note.id === created.meetingNote?.id ? note.updatedAt : undefined,
                dailyNoteVersion: note.id === created.note.id && note.body === created.note.body ? note.updatedAt : undefined,
              });
            },
          );
        } catch (saveReason) {
          if (created.changed) {
            try {
              await created.undo();
            } catch (rollbackFailure) {
              throw new AggregateError(
                [saveReason, rollbackFailure],
                `Add to Note failed (${errorMessage(saveReason)}). Could not fully undo the meeting note setup. ${errorMessage(rollbackFailure)}`,
                { cause: rollbackFailure },
              );
            }
          }
          throw saveReason;
        }
      }
      onAgendaSaved?.(saved);
    } catch (reason) {
      setSaveError(errorMessage(reason));
      setSaving(false);
    }
  };

  const toggleItemChecked = (id: string, checked: boolean) => {
    updateDraft((current) => ({
      ...current,
      items: current.items.map((item) => (item.id === id ? { ...item, checked } : item)),
    }));
  };

  const updateItemText = (id: string, text: string) => {
    updateDraft((current) => ({
      ...current,
      items: current.items.map((item) => (item.id === id ? { ...item, text } : item)),
    }));
  };

  const removeItem = (id: string) => {
    updateDraft((current) => ({
      ...current,
      items: current.items.filter((item) => item.id !== id),
    }));
  };

  const addManualTopic = () => {
    if (draft.items.length >= MAX_AGENDA_ITEMS || saving) return;
    const item: EditableAgendaItem = {
      id: crypto.randomUUID(),
      section: "agenda",
      text: "",
      checked: true,
      citations: [],
      suggested: false,
    };
    updateDraft((current) => ({ ...current, items: [...current.items, item] }));
    setFocusNew(true);
  };

  const agendaGroups: ReadonlyArray<{ section: "agenda" | "followUp"; label: string }> = [
    { section: "agenda", label: "Discussion Topics" },
    { section: "followUp", label: "Follow-ups & Past Promises" },
  ];
  const hasSuggested = draft.items.some((item) => item.suggested);
  const recentContext = draft.brief?.recentContext ?? [];

  return (
    <Modal
      title="Prepare Meeting Agenda"
      className="follow-through-modal follow-through-review follow-through-review-wide meeting-agenda-modal"
      backdropClassName="follow-through-backdrop"
      initialFocusRef={generateButtonRef}
      onClose={onClose}
    >
      <form className="modal-form" onSubmit={(submitted) => void handleSave(submitted)} onKeyDown={submitOnModEnter}>
        <p className="modal-form-context">{event.title} · {formatEventTime(event)}</p>
        <p className="modal-form-hint">
          Choose which local sources to share with your AI provider on the left, then review, edit, and add agenda items to your note.
        </p>

        <div className="follow-through-columns">
          <div className="follow-through-context-column">
            {recentContext.length > 0 ? (
              <section className="meeting-agenda-context" aria-label="Recent context">
                <h3 className="eyebrow meeting-agenda-section-heading">Recent Context</h3>
                <ul className="meeting-agenda-context-list">
                  {recentContext.map((item, index) => (
                    <li key={`${index}:${item.summary}`} className="meeting-agenda-context-item">
                      <p className="meeting-agenda-context-summary">{item.summary}</p>
                      {renderCitations(item.citations)}
                    </li>
                  ))}
                </ul>
              </section>
            ) : null}

            <section className="meeting-agenda-sources" aria-label="Sources">
              <div className="meeting-agenda-sources-header">
                {draft.brief ? (
                  <button
                    type="button"
                    className="follow-through-evidence-toggle meeting-agenda-sources-toggle"
                    aria-expanded={sourcesOpen}
                    aria-controls={sourcesBodyId}
                    onClick={() => setSourcesOpen((open) => !open)}
                  >
                    {sourcesOpen ? <ChevronDown size={ICON_SIZE.xs} aria-hidden="true" /> : <ChevronRight size={ICON_SIZE.xs} aria-hidden="true" />}
                    <span>{preview ? `Sources (${selectedCount} selected)` : "Sources"}</span>
                  </button>
                ) : (
                  <h3 className="meeting-agenda-sources-heading">Sources</h3>
                )}
                <button
                  ref={generateButtonRef}
                  type="button"
                  className="btn btn-sm"
                  disabled={!canGenerate}
                  onClick={() => void handleGenerate()}
                >
                  <Sparkles size={ICON_SIZE.sm} aria-hidden="true" />
                  {generating ? "Generating…" : draft.brief ? "Regenerate" : "Generate Agenda"}
                </button>
              </div>

              {sourcesChangedSinceGeneration ? (
                <p className="modal-form-hint" role="status">Sources changed since this agenda was generated.</p>
              ) : null}

              {sourcesOpen ? (
                <div id={sourcesBodyId} className="meeting-agenda-sources-body">
                  <p className="modal-form-hint">Only the checked sources below are sent to your AI provider.</p>
                  {preview && preview.excludedNoteTitles.length > 0 ? (
                    <p className="modal-form-hint" role="note">
                      Excluded from AI ({preview.excludedNoteTitles.length}): {preview.excludedNoteTitles.join(", ")}
                    </p>
                  ) : null}
                  {loading && !preview ? <p className="context-status" role="status">Reviewing local sources…</p> : null}
                  {preview ? (
                    <>
                      {grouped.length === 0 ? (
                        <p className="context-status">No local notes, emails, promises, commitments, or files were found for this meeting yet.</p>
                      ) : (
                        <div className="meeting-prep-sources-list">
                          {grouped.map((group) => (
                            <fieldset key={group.kind} className="meeting-prep-source-group" disabled={generating || saving}>
                              <legend className="eyebrow">{group.label}</legend>
                              {group.items.map((item) => (
                                <label
                                  key={item.sourceId}
                                  className={`modal-form-check meeting-prep-source-item${item.excludedByNoteSetting ? " is-excluded" : ""}`}
                                >
                                  <input
                                    type="checkbox"
                                    checked={item.selected && !item.excludedByNoteSetting}
                                    disabled={item.excludedByNoteSetting || generating || saving}
                                    onChange={(change) => handleToggleSource(item, change.target.checked)}
                                  />
                                  <span className="meeting-prep-source-body">
                                    <span className="meeting-prep-source-title">{item.title}</span>
                                    <span className="meeting-prep-source-meta">
                                      {[
                                        item.excludedByNoteSetting ? "Excluded from AI" : null,
                                        item.detail,
                                        item.characters > 0 ? `${item.characters.toLocaleString()} chars` : null,
                                        item.truncated ? "trimmed" : null,
                                      ].filter(Boolean).join(" · ")}
                                    </span>
                                  </span>
                                </label>
                              ))}
                            </fieldset>
                          ))}
                        </div>
                      )}
                      <p className={`meeting-prep-budget${overBudget ? " is-over" : ""}`} role="status">
                        {selectedCount} {selectedCount === 1 ? "source" : "sources"} selected ·{" "}
                        {preview.totalSelectedCharacters.toLocaleString()} / {preview.budgetCharacters.toLocaleString()} characters
                        {overBudget ? " — uncheck some sources to fit within the budget." : ""}
                      </p>
                    </>
                  ) : null}
                </div>
              ) : null}

              {aiError ? <p className="form-error" role="alert">{aiError}</p> : null}
            </section>
          </div>

          <div className="follow-through-items-column">
            <fieldset className="follow-through-items meeting-agenda-items" disabled={saving}>
              <legend>Agenda</legend>
              {hasSuggested ? (
                <p className="modal-form-hint follow-through-suggested-hint">
                  Suggested from your selected sources — edit, uncheck, or remove any item before adding to your note.
                </p>
              ) : !draft.brief && draft.items.length === 0 ? (
                <p className="modal-form-hint">
                  Review the sources on the left and click Generate Agenda, or add your own topics below.
                </p>
              ) : draft.brief && draft.items.length === 0 && recentContext.length === 0 ? (
                <p className="context-status">No verified agenda items could be grounded in the selected sources.</p>
              ) : null}

              {agendaGroups.map(({ section, label }) => {
                const groupItems = draft.items
                  .map((item, index) => ({ item, index }))
                  .filter(({ item }) => item.section === section);
                if (groupItems.length === 0) return null;
                return (
                  <div key={section} className="follow-through-group">
                    <h3>{label}</h3>
                    <ul>
                      {groupItems.map(({ item, index }) => (
                        <li key={item.id} className={`meeting-agenda-item${item.checked ? "" : " is-unchecked"}`}>
                          <input
                            type="checkbox"
                            className="meeting-agenda-item-check"
                            aria-label={`Include item ${index + 1}`}
                            checked={item.checked}
                            onChange={(change) => toggleItemChecked(item.id, change.target.checked)}
                          />
                          <AutoGrowingTextarea
                            ref={index === draft.items.length - 1 ? lastItemRef : undefined}
                            className="follow-through-item-text"
                            rows={1}
                            aria-label={`Agenda item ${index + 1}`}
                            placeholder={item.section === "followUp" ? "What needs following up?" : "What do you want to discuss?"}
                            value={item.text}
                            maxLength={MAX_AGENDA_ITEM_CHARS}
                            onChange={(change) => updateItemText(item.id, change.target.value)}
                          />
                          <button
                            type="button"
                            className="btn-icon btn-icon-sm"
                            aria-label={`Remove item ${index + 1}`}
                            title="Remove"
                            onClick={() => removeItem(item.id)}
                          >
                            <X size={ICON_SIZE.sm} aria-hidden="true" />
                          </button>
                          {item.owner || item.citations.length > 0 ? (
                            <div className="meeting-agenda-item-meta">
                              {item.owner ? (
                                <span className="meeting-prep-owner-badge">{OWNER_LABELS[item.owner] ?? "Unclear"}</span>
                              ) : null}
                              {renderCitations(item.citations)}
                            </div>
                          ) : null}
                        </li>
                      ))}
                    </ul>
                  </div>
                );
              })}

              <div className="follow-through-add">
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={draft.items.length >= MAX_AGENDA_ITEMS || saving}
                  onClick={addManualTopic}
                >
                  <Plus size={ICON_SIZE.sm} aria-hidden="true" />
                  Add Topic
                </button>
              </div>

              {draft.brief && draft.brief.withheldCount > 0 ? (
                <p className="modal-form-hint" role="status">
                  {draft.brief.withheldCount === 1
                    ? "1 unverified suggestion was withheld."
                    : `${draft.brief.withheldCount} unverified suggestions were withheld.`}
                </p>
              ) : null}
            </fieldset>
          </div>
        </div>

        {saveError ? <p className="form-error" role="alert">{saveError}</p> : null}

        <div className="modal-form-actions follow-through-save-actions">
          <div className="follow-through-save-row">
            <label className="follow-through-save-to">Save To
              {destinations.length > 0 ? (
                <select
                  value={effectiveDestinationId ?? ""}
                  disabled={saving}
                  aria-describedby={placementId}
                  onChange={(change) => updateDraft((current) => ({ ...current, destinationNoteId: change.target.value }))}
                >
                  {destinations.map((item) => (
                    <option key={item.noteId} value={item.noteId}>{destinationLabel(item)}</option>
                  ))}
                </select>
              ) : (
                <select
                  value={draft.newNoteMode}
                  disabled={saving}
                  aria-describedby={placementId}
                  onChange={(change) => updateDraft((current) => ({
                    ...current,
                    newNoteMode: change.target.value as "newLinkedNote" | "dailyNote",
                  }))}
                >
                  <option value="newLinkedNote">New meeting note</option>
                  <option value="dailyNote">Daily note, {dayLabel(eventDay)}</option>
                </select>
              )}
            </label>
            <button type="button" className="btn" onClick={onClose} disabled={saving}>Cancel</button>
            <button type="submit" className="btn btn-primary" disabled={!canSave}>
              {saving ? "Adding…" : "Add to Note"}
            </button>
          </div>
          <p className="modal-form-hint follow-through-save-hint">
            <span id={placementId}>{placement}</span>
          </p>
        </div>
      </form>
    </Modal>
  );
}
