import { useState } from "react";

export function SettingsCopyDetails({ label, value, copyName = label }: {
  label: string;
  value: string;
  copyName?: string;
}) {
  const [feedback, setFeedback] = useState("");

  async function copy() {
    try {
      await navigator.clipboard.writeText(value);
      setFeedback(`${copyName} copied.`);
    } catch {
      setFeedback("Couldn’t copy to the clipboard.");
    }
  }

  return (
    <details className="oauth-client-row-meta settings-copy-details">
      <summary>{label}</summary>
      <div className="settings-copy-details-row">
        <code>{value}</code>
        <button type="button" className="btn btn-sm" onClick={() => { void copy(); }}>Copy {copyName}</button>
      </div>
      <div aria-live="polite">{feedback}</div>
    </details>
  );
}
