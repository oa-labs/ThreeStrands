import { useId, useState, type Dispatch, type SetStateAction } from "react";
import { mailClient } from "./data/client";
import type { RecordingSettings, VocabularySuggestion } from "./domain";
import { errorMessage } from "./errors";
import { InlineConfirm } from "./InlineConfirm";
import {
  CUSTOM_VOCAB_MAX_TERM_CHARS,
  CUSTOM_VOCAB_MAX_TERMS,
  mergeCustomVocab,
  parseCustomVocabInput,
  type CustomVocabMergeResult,
} from "./recordingPolicy";

function formatVocabFeedback(result: CustomVocabMergeResult): string | null {
  if (result.added > 0) {
    const base = `Added ${result.added} ${result.added === 1 ? "term" : "terms"}`;
    const skipped: string[] = [];
    if (result.duplicates > 0) skipped.push(`${result.duplicates} ${result.duplicates === 1 ? "duplicate" : "duplicates"}`);
    if (result.tooLong > 0) skipped.push(`${result.tooLong} over ${CUSTOM_VOCAB_MAX_TERM_CHARS} characters`);
    if (result.truncated > 0) skipped.push(`${result.truncated} over the ${CUSTOM_VOCAB_MAX_TERMS}-term limit`);
    return skipped.length > 0 ? `${base}; skipped ${skipped.join(", ")}.` : `${base}.`;
  }
  if (result.truncated > 0) return `Vocabulary limit of ${CUSTOM_VOCAB_MAX_TERMS} terms reached.`;
  if (result.tooLong > 0) return `Terms must be ${CUSTOM_VOCAB_MAX_TERM_CHARS} characters or fewer.`;
  if (result.duplicates > 0) {
    return result.duplicates === 1 ? "Already in your vocabulary." : "Those terms are already in your vocabulary.";
  }
  return null;
}

/** The Custom Vocabulary section of Settings → Meeting Recording → Transcription & Vocabulary. */
export function CustomVocabularySection({ speechAnalyzerAvailable, settings, setError, change }: {
  speechAnalyzerAvailable: boolean;
  settings: RecordingSettings | null;
  setError: Dispatch<SetStateAction<string | null>>;
  change(update: Partial<RecordingSettings>): Promise<void>;
}) {
  const [loadingSuggestions, setLoadingSuggestions] = useState(false);
  const [savingVocab, setSavingVocab] = useState(false);
  const [newVocabTerm, setNewVocabTerm] = useState("");
  const [vocabFeedback, setVocabFeedback] = useState<string | null>(null);
  const [confirmingClearVocab, setConfirmingClearVocab] = useState(false);
  const [suggestions, setSuggestions] = useState<VocabularySuggestion[] | null>(null);
  const [selectedSuggestions, setSelectedSuggestions] = useState<string[]>([]);
  const ids = { vocab: useId() };

  const vocabCount = settings?.customVocabulary.length ?? 0;
  const atVocabLimit = vocabCount >= CUSTOM_VOCAB_MAX_TERMS;

  const addCustomVocab = async (termsToAdd: string[]): Promise<CustomVocabMergeResult | null> => {
    if (!settings) return null;
    const result = mergeCustomVocab(settings.customVocabulary, termsToAdd);
    setVocabFeedback(formatVocabFeedback(result));
    if (result.added === 0) return result;
    setSavingVocab(true);
    try {
      await change({ customVocabulary: result.next });
    } finally {
      setSavingVocab(false);
    }
    return result;
  };

  const submitNewVocab = async () => {
    if (!newVocabTerm.trim()) return;
    const result = await addCustomVocab(parseCustomVocabInput(newVocabTerm));
    if (result && result.added > 0) setNewVocabTerm("");
  };

  const removeCustomVocab = async (term: string) => {
    if (!settings) return;
    setVocabFeedback(null);
    setSavingVocab(true);
    try {
      await change({ customVocabulary: settings.customVocabulary.filter((item) => item !== term) });
    } finally {
      setSavingVocab(false);
    }
  };

  const clearCustomVocab = async () => {
    if (!settings) return;
    setVocabFeedback(null);
    setConfirmingClearVocab(false);
    setSavingVocab(true);
    try {
      await change({ customVocabulary: [] });
    } finally {
      setSavingVocab(false);
    }
  };

  const loadVocabSuggestions = async () => {
    setLoadingSuggestions(true);
    setError(null);
    setVocabFeedback(null);
    try {
      const found = await mailClient.suggestRecordingVocabulary();
      setSuggestions(found);
      setSelectedSuggestions([]);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setLoadingSuggestions(false);
    }
  };

  return (
    <>
      <div className="settings-section-heading-row">
        <h3>Custom Vocabulary</h3>
        {vocabCount > 0 ? (
          <div className="settings-section-heading-actions">
            <span className="settings-hint recording-vocab-count">{`${vocabCount} / ${CUSTOM_VOCAB_MAX_TERMS}`}</span>
            {vocabCount >= 2 ? (
              <button
                type="button"
                className="btn-link"
                disabled={savingVocab}
                onClick={() => setConfirmingClearVocab(true)}
              >Clear All</button>
            ) : null}
          </div>
        ) : null}
      </div>
      <div className="settings-item">
        <div className="recording-vocab-add">
          <input
            type="text"
            aria-label="Custom Vocabulary term"
            placeholder="Add product, acronym, or name (comma-separated)"
            value={newVocabTerm}
            maxLength={CUSTOM_VOCAB_MAX_TERM_CHARS * 4}
            disabled={!settings || savingVocab || atVocabLimit}
            aria-describedby={ids.vocab}
            onChange={(event) => {
              setNewVocabTerm(event.target.value);
              if (vocabFeedback) setVocabFeedback(null);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter" && newVocabTerm.trim()) {
                event.preventDefault();
                void submitNewVocab();
              }
            }}
          />
          <button
            type="button"
            className="btn"
            disabled={!settings || savingVocab || atVocabLimit || !newVocabTerm.trim()}
            onClick={() => void submitNewVocab()}
          >Add</button>
        </div>
        <div className="recording-vocab-toolbar">
          <button
            type="button"
            className="btn btn-sm"
            disabled={!settings || loadingSuggestions || atVocabLimit}
            onClick={() => void loadVocabSuggestions()}
          >{loadingSuggestions ? "Scanning Sent Mail…" : "Suggest from Sent Mail"}</button>
          {vocabFeedback ? <span className="settings-hint" role="status">{vocabFeedback}</span> : null}
        </div>
        <p className="settings-hint" id={ids.vocab}>
          {speechAnalyzerAvailable
            ? "Terms you approve here help Apple On-Device, Whisper, and Cloud Transcription spell names, acronyms, and project vocabulary accurately."
            : "Terms you approve here help Whisper and Cloud Transcription spell names, acronyms, and project vocabulary accurately."}
        </p>
      </div>
      {confirmingClearVocab ? (
        <InlineConfirm
          ariaLabel="Confirm Clear Custom Vocabulary"
          title="Clear all custom vocabulary?"
          cancelLabel="Cancel"
          onCancel={() => setConfirmingClearVocab(false)}
          disabled={savingVocab}
          focusCancel
          actions={[{ label: "Clear All", className: "btn-danger", onClick: () => void clearCustomVocab() }]}
        >
          {`All ${vocabCount} saved vocabulary terms will be removed.`}
        </InlineConfirm>
      ) : null}
      {settings && settings.customVocabulary.length > 0 ? (
        <ul className="recording-vocab-list" aria-label="Custom Vocabulary list">
          {settings.customVocabulary.map((term) => (
            <li key={term} className="recording-vocab-chip">
              <span>{term}</span>
              <button
                type="button"
                className="btn-link"
                aria-label={`Remove ${term}`}
                disabled={savingVocab}
                onClick={() => void removeCustomVocab(term)}
              >×</button>
            </li>
          ))}
        </ul>
      ) : null}
      {suggestions ? (
        <div className="recording-vocab-suggestions" role="region" aria-label="Sent Mail Vocabulary Suggestions">
          {suggestions.length === 0 ? (
            <>
              <p className="settings-hint">No recurring vocabulary terms were found in recent Sent mail.</p>
              <div className="transcription-model-actions">
                <button type="button" className="btn" onClick={() => setSuggestions(null)}>Close</button>
              </div>
            </>
          ) : (
            <>
              <p className="settings-hint">Select recurring terms from your Sent mail to add:</p>
              <div className="recording-vocab-suggestion-list">
                {suggestions.map((item) => {
                  const checked = selectedSuggestions.includes(item.term);
                  return (
                    <label key={item.term} className="recording-vocab-suggestion">
                      <input
                        type="checkbox"
                        checked={checked}
                        onChange={(event) => {
                          if (event.target.checked) setSelectedSuggestions((cur) => [...cur, item.term]);
                          else setSelectedSuggestions((cur) => cur.filter((value) => value !== item.term));
                        }}
                      />
                      <span>{item.term}</span>
                      <span className="settings-hint">{item.threadCount} threads</span>
                    </label>
                  );
                })}
              </div>
              <div className="transcription-model-actions">
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={savingVocab || selectedSuggestions.length === 0}
                  onClick={() => {
                    const chosen = [...selectedSuggestions];
                    setSuggestions(null);
                    setSelectedSuggestions([]);
                    void addCustomVocab(chosen);
                  }}
                >{selectedSuggestions.length > 0 ? `Add Selected (${selectedSuggestions.length})` : "Add Selected"}</button>
                {selectedSuggestions.length < suggestions.length ? (
                  <button
                    type="button"
                    className="btn"
                    onClick={() => setSelectedSuggestions(suggestions.map((item) => item.term))}
                  >Select All</button>
                ) : null}
                {selectedSuggestions.length > 0 ? (
                  <button
                    type="button"
                    className="btn"
                    onClick={() => setSelectedSuggestions([])}
                  >Clear</button>
                ) : null}
                <button
                  type="button"
                  className="btn"
                  onClick={() => { setSuggestions(null); setSelectedSuggestions([]); }}
                >Cancel</button>
              </div>
            </>
          )}
        </div>
      ) : null}
    </>
  );
}
