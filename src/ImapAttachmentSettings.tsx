import { useEffect, useId, useState } from "react";
import { mailClient } from "./data/client";
import type { ImapAttachmentDownloadMode } from "./domain";
import { useSettingsOperation } from "./settingsOperations";
import { errorMessage } from "./errors";

const OPTIONS: ReadonlyArray<{
  value: ImapAttachmentDownloadMode;
  label: string;
  description: string;
}> = [
  {
    value: "automatic",
    label: "Automatic (Recommended)",
    description: "Download messages up to 2 MB in full; download larger attachments when you open them.",
  },
  {
    value: "all",
    label: "All",
    description: "Download attachments automatically so they are available offline.",
  },
  {
    value: "on_demand",
    label: "On Demand",
    description: "Download message text only, and fetch attachments when you open them.",
  },
];

/**
 * The inline "Download Attachments" panel for ONE IMAP account (rendered only
 * when `account.provider === "imap"`). Mirrors `ImapSendingSettings`.
 */
export function ImapAttachmentSettings({ account }: { account: string }) {
  const { busy, error, runFor } = useSettingsOperation();
  const [mode, setMode] = useState<ImapAttachmentDownloadMode | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const headingId = useId();
  const introId = useId();

  useEffect(() => {
    let active = true;
    setMode(null);
    setLoadError(null);
    setSaved(false);
    void mailClient.getImapAttachmentDownloadMode(account).then((next) => {
      if (!active) return;
      setMode(next);
    }).catch((reason: unknown) => {
      if (active) setLoadError(errorMessage(reason));
    });
    return () => { active = false; };
  }, [account]);

  if (loadError || mode === null) {
    return (
      <section className="settings-subsection" aria-labelledby={headingId}>
        <h4 id={headingId}>Download Attachments</h4>
        {loadError
          ? <p className="form-error" role="alert">{loadError}</p>
          : <p role="status">Loading…</p>}
      </section>
    );
  }

  const updateMode = (next: ImapAttachmentDownloadMode) =>
    runFor("attachmentMode", async () => {
      setSaved(false);
      await mailClient.setImapAttachmentDownloadMode(account, next);
      setMode(next);
      setSaved(true);
    });

  return (
    <div className="settings-subsection">
      <fieldset className="imap-sent-copy" aria-describedby={introId}>
        <legend>Download Attachments</legend>
        <p id={introId} className="settings-hint">
          Choose when ThreeStrands downloads attachments for this account.
        </p>
        {OPTIONS.map((option) => (
          <AttachmentOption
            key={option.value}
            name={`attachment-mode-${account}`}
            checked={mode === option.value}
            disabled={busy}
            label={option.label}
            description={option.description}
            onSelect={() => updateMode(option.value)}
          />
        ))}
        {saved && <p className="settings-hint" role="status">Attachment settings saved.</p>}
        {error && <p className="form-error" role="alert">{error}</p>}
      </fieldset>
    </div>
  );
}

function AttachmentOption({
  name,
  checked,
  disabled,
  label,
  description,
  onSelect,
}: {
  name: string;
  checked: boolean;
  disabled: boolean;
  label: string;
  description: string;
  onSelect(): void;
}) {
  const id = useId();
  return (
    <div className="imap-sent-copy-option">
      <input
        id={id}
        type="radio"
        name={name}
        checked={checked}
        disabled={disabled}
        aria-describedby={`${id}-description`}
        onChange={onSelect}
      />
      <label htmlFor={id}>{label}</label>
      <p id={`${id}-description`} className="settings-hint">{description}</p>
    </div>
  );
}
