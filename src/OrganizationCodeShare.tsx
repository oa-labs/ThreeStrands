import { useState, type ReactNode } from "react";
import { QrCodeSvg } from "./QrCodeSvg";

export function OrganizationCodeShare({ code, label, hint, onDone, children }: {
  code: string;
  label: string;
  hint: string;
  onDone(): void;
  children?: ReactNode;
}) {
  const [display, setDisplay] = useState({ code, revealed: false, copied: false });
  if (display.code !== code) setDisplay({ code, revealed: false, copied: false });
  const { revealed, copied } = display;

  return (
    <div className="oauth-org-code-panel" role="group" aria-label={`Organization join code for ${label}`}>
      <QrCodeSvg value={code} label={`QR code for ${label}`} />
      <div className="sync-join-code-row">
        <input
          type={revealed ? "text" : "password"}
          className="sync-join-code"
          readOnly
          aria-label="Organization Join Code"
          value={code}
          onFocus={(event) => event.target.select()}
        />
        <button type="button" className="btn btn-sm" onClick={() => setDisplay({ ...display, revealed: !revealed })}>
          {revealed ? "Hide" : "Show"}
        </button>
      </div>
      {children}
      <p className="settings-hint">{hint}</p>
      <div className="oauth-client-picker-actions">
        <button type="button" className="btn btn-sm btn-primary" onClick={() => {
          const showCopyResult = (success: boolean) => {
            setDisplay((current) => current.code === code ? { ...current, copied: success } : current);
          };
          void navigator.clipboard?.writeText(code).then(() => showCopyResult(true), () => showCopyResult(false));
        }}>{copied ? "Copied" : "Copy"}</button>
        <button type="button" className="btn btn-sm" onClick={onDone}>Done</button>
      </div>
    </div>
  );
}
