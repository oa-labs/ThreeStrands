import { Plus } from "lucide-react";
import { useState } from "react";
import type { Snippet } from "./domain";
import { SNIPPET_DELETE_CONFIRM, snippetBodyPreview } from "./snippets";
import { InlineConfirm } from "./InlineConfirm";
import { useEscapeDismiss } from "./useEscapeDismiss";
import { SnippetEditor } from "./SnippetPicker";
import { useSettingsOperation } from "./settingsOperations";
import { ICON_SIZE } from "./iconSizes";
import { formatShortcut } from "./shortcutLabels";

export function SnippetsSettings({
  snippets,
  onCreate,
  onUpdate,
  onDelete,
}: {
  snippets: Snippet[];
  onCreate(name: string, body: string): Promise<Snippet>;
  onUpdate(id: string, name: string, body: string): Promise<Snippet>;
  onDelete(id: string): Promise<void>;
}) {
  const [editorTarget, setEditorTarget] = useState<Snippet | "new" | null>(null);
  const [confirmingId, setConfirmingId] = useState<string | null>(null);
  const { pending: busyId, error, setError, runFor } = useSettingsOperation();
  const cancelDelete = () => { if (busyId === null) setConfirmingId(null); };
  // Registered above the settings dialog's own entry, so Escape cancels the confirmation first.
  useEscapeDismiss(cancelDelete, confirmingId !== null);

  const orderedSnippets = [...snippets].sort((a, b) =>
    a.name.localeCompare(b.name, undefined, { sensitivity: "base" }),
  );

  return (
    <section className="settings-section accounts-manager" aria-label="Snippets">
      <div className="accounts-manager-header">
        <div>
          <h3>Saved Snippets</h3>
          <p className="settings-hint">
            Canned text you can insert into a reply with <kbd>{formatShortcut("Mod+;")}</kbd>. Use{" "}
            <code>{"{first_name}"}</code> to insert the recipient's first name.
          </p>
        </div>
        <button type="button" className="btn btn-primary" onClick={() => setEditorTarget("new")}>
          <Plus size={ICON_SIZE.md} /> Add Snippet
        </button>
      </div>
      {orderedSnippets.length === 0 ? (
        <div className="accounts-empty">
          <strong>No snippets yet</strong>
          <p>Add one above, or create one from the snippet picker (<kbd>{formatShortcut("Mod+;")}</kbd>) while composing.</p>
        </div>
      ) : (
        <ul className="accounts-list">
          {orderedSnippets.map((snippet) => (
            <li className="account-card" key={snippet.id}>
              <div className="account-card-row">
                <div className="account-card-identity">
                  <strong>{snippet.name}</strong>
                  <span className="account-card-email">{snippetBodyPreview(snippet.body)}</span>
                </div>
              </div>
              {confirmingId === snippet.id ? (
                <InlineConfirm
                  ariaLabel={`Confirm Delete ${snippet.name}`}
                  title={SNIPPET_DELETE_CONFIRM.title}
                  cancelLabel={SNIPPET_DELETE_CONFIRM.cancelLabel}
                  onCancel={cancelDelete}
                  disabled={busyId !== null}
                  focusCancel
                  actions={[{
                    label: SNIPPET_DELETE_CONFIRM.confirmLabel,
                    className: "btn-danger",
                    onClick: () => runFor(snippet.id, async () => {
                      try { await onDelete(snippet.id); } finally { setConfirmingId(null); }
                    }),
                  }]}
                >
                  {SNIPPET_DELETE_CONFIRM.detail(snippet.name)}
                </InlineConfirm>
              ) : (
              <div className="account-card-controls">
                <span className="accounts-list-actions">
                  <button type="button" className="btn btn-sm" onClick={() => setEditorTarget(snippet)}>
                    Edit
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm btn-danger"
                    disabled={busyId !== null}
                    onClick={() => { setError(null); setConfirmingId(snippet.id); }}
                  >
                    Delete
                  </button>
                </span>
              </div>
              )}
            </li>
          ))}
        </ul>
      )}
      {error ? <p className="form-error" role="alert">{error}</p> : null}
      {editorTarget ? (
        <SnippetEditor
          target={editorTarget}
          initialName={editorTarget === "new" ? "" : editorTarget.name}
          backLabel="Cancel"
          onClose={() => setEditorTarget(null)}
          onBack={() => setEditorTarget(null)}
          onCreate={async (name, body) => { await onCreate(name, body); setEditorTarget(null); }}
          onUpdate={async (id, name, body) => { await onUpdate(id, name, body); setEditorTarget(null); }}
        />
      ) : null}
    </section>
  );
}
