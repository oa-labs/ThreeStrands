import { useEffect, useId, useRef, useState } from "react";
import { Modal } from "./AppChrome";
import { InlineConfirm } from "./InlineConfirm";
import { mailClient } from "./data/client";
import type { SigningCandidate, SigningIdentities, SigningPreference } from "./domain";
import { formatFullDate } from "./dateFormatting";
import { errorMessage } from "./errors";

/**
 * The one place the encrypted-reply wording lives, so the developer can
 * change it without hunting through the Gmail and IMAP settings.
 */
export const SIGNING_ENCRYPTED_REPLY_NOTE =
  "People who receive signed mail may reply with encrypted mail, which ThreeStrands can't open yet.";

/** Dispatched (detail: the account email) when a signing preference is saved. */
export const SIGNING_PREFERENCES_CHANGED_EVENT = "threestrands:signing-preferences-changed";

export function signingWarning(route: SigningPreference["signingRoute"]) {
  if (route === "protonBridge") return "Signing is unavailable because Proton Mail Bridge can invalidate S/MIME signatures.";
  if (route === "possibleBridge") return "If you use Proton Mail Bridge, it may invalidate S/MIME signatures.";
  return "";
}

export type SigningInfo = {
  identities: SigningIdentities | null;
  preference: SigningPreference | null;
  loading: boolean;
  error: string;
};

/**
 * Loads the signing candidates and the saved preference for one sending
 * address. A failed load leaves both empty (so callers treat it as "no
 * signing certificate") and reports the reason in `error`.
 */
export function useSigningInfo(account: string, address: string): SigningInfo & {
  setPreference(preference: SigningPreference): void;
} {
  const [state, setState] = useState<SigningInfo>({
    identities: null,
    preference: null,
    loading: true,
    error: "",
  });

  useEffect(() => {
    let active = true;
    setState((current) => ({ ...current, loading: true, error: "" }));
    const fetchInfo = () => {
      void Promise.all([
        mailClient.signingIdentities(address),
        mailClient.getSigningPreferences(account, address),
      ]).then(([identities, preference]) => {
        if (active) setState({ identities, preference, loading: false, error: "" });
      }).catch((reason: unknown) => {
        if (active) setState({ identities: null, preference: null, loading: false, error: errorMessage(reason) });
      });
    };
    fetchInfo();
    const onChanged = (event: Event) => {
      if (event instanceof CustomEvent && event.detail === account) fetchInfo();
    };
    window.addEventListener(SIGNING_PREFERENCES_CHANGED_EVENT, onChanged);
    return () => {
      active = false;
      window.removeEventListener(SIGNING_PREFERENCES_CHANGED_EVENT, onChanged);
    };
  }, [account, address]);

  return {
    ...state,
    setPreference: (preference) => setState((current) => ({ ...current, preference })),
  };
}

/** The date a certificate expires, in the shared full-date form. */
export function certificateExpiry(candidate: SigningCandidate): string {
  const expires = new Date(candidate.notAfter);
  return Number.isNaN(expires.getTime()) ? candidate.notAfter : formatFullDate(expires);
}

function candidateOptionLabel(candidate: SigningCandidate): string {
  return `${candidate.subject} · Expires ${certificateExpiry(candidate)}`;
}

/** The candidate signing would pick without a pin: the one expiring last. */
function automaticCandidate(candidates: SigningCandidate[]): SigningCandidate | undefined {
  return [...candidates].sort((a, b) => Date.parse(b.notAfter) - Date.parse(a.notAfter))[0];
}

/**
 * One sending address's signing row: the certificate found in the OS store
 * (subject, issuer, expiry) or the plain no-certificate state, the
 * sign-by-default switch, and — only when several certificates match — a
 * picker to pin one of them. When the store is managed by ThreeStrands
 * itself (the Linux PKCS#12 store), the row also offers importing a
 * certificate file and removing the certificate it shows.
 */
function SigningIdentityRow({ account, address }: { account: string; address: string }) {
  const { identities, preference, loading, error: loadError, setPreference } = useSigningInfo(account, address);
  const [saveError, setSaveError] = useState("");
  const [saving, setSaving] = useState(false);
  const [picking, setPicking] = useState(false);
  const [pickError, setPickError] = useState("");
  const [pendingFile, setPendingFile] = useState<{ token: string; fileName: string } | null>(null);
  const [importPassword, setImportPassword] = useState("");
  const [importError, setImportError] = useState("");
  const [importBusy, setImportBusy] = useState(false);
  const [importedAddresses, setImportedAddresses] = useState<string[]>([]);
  const [confirmingRemove, setConfirmingRemove] = useState(false);
  const [removeBusy, setRemoveBusy] = useState(false);
  const [removeError, setRemoveError] = useState("");
  const toggleId = useId();
  const warning = signingWarning(preference?.signingRoute);
  const pickerId = useId();
  const passwordId = useId();
  const passwordInput = useRef<HTMLInputElement>(null);

  const candidates = identities?.candidates ?? [];
  const pinned = preference?.certificateFingerprint
    ? candidates.find((candidate) => candidate.fingerprint === preference.certificateFingerprint)
    : undefined;
  const shown = pinned ?? automaticCandidate(candidates);
  const managesIdentities = identities?.managesIdentities ?? false;

  const save = async (signByDefault: boolean, certificateFingerprint: string | null) => {
    setSaving(true);
    setSaveError("");
    try {
      const saved = await mailClient.setSigningPreferences(account, address, signByDefault, certificateFingerprint);
      setPreference(saved);
      window.dispatchEvent(new CustomEvent(SIGNING_PREFERENCES_CHANGED_EVENT, { detail: account }));
    } catch (reason) {
      setSaveError(errorMessage(reason));
    } finally {
      setSaving(false);
    }
  };

  // Closing the import dialog always drops the password and the
  // native pick token with it, so neither outlives the dialog.
  const closeImport = () => {
    setPendingFile(null);
    setImportPassword("");
    setImportError("");
    setImportBusy(false);
  };

  const startImport = async () => {
    setPicking(true);
    setPickError("");
    try {
      const picked = await mailClient.chooseSigningIdentityFile();
      if (picked) {
        setPendingFile(picked);
        setImportPassword("");
        setImportError("");
      }
    } catch (reason) {
      setPickError(errorMessage(reason));
    } finally {
      setPicking(false);
    }
  };

  const submitImport = async () => {
    if (!pendingFile || importBusy) return;
    setImportBusy(true);
    setImportError("");
    try {
      const imported = await mailClient.importSigningIdentity(pendingFile.token, importPassword);
      closeImport();
      setImportedAddresses(imported.addresses);
      setConfirmingRemove(false);
      setRemoveError("");
      // The imported certificate may serve several addresses, so
      // every row of this account reloads its candidates.
      window.dispatchEvent(new CustomEvent(SIGNING_PREFERENCES_CHANGED_EVENT, { detail: account }));
    } catch (reason) {
      // Stay in the dialog with the entered password kept, so the
      // user can fix it and try again (the pick is still held).
      setImportError(errorMessage(reason));
      setImportBusy(false);
    }
  };

  const removeCertificate = async () => {
    if (!shown || removeBusy) return;
    setRemoveBusy(true);
    setRemoveError("");
    try {
      await mailClient.removeSigningIdentity(shown.fingerprint);
      setConfirmingRemove(false);
      setImportedAddresses([]);
      // Removal clears any pin on the fingerprint, so preferences
      // reload along with the candidates in every row.
      window.dispatchEvent(new CustomEvent(SIGNING_PREFERENCES_CHANGED_EVENT, { detail: account }));
    } catch (reason) {
      setRemoveError(errorMessage(reason));
    } finally {
      setRemoveBusy(false);
    }
  };

  return (
    <div className="signing-identity-row">
      <p className="signing-identity-address">Signing for {address}</p>
      {loading ? (
        <p className="settings-hint" role="status">Checking for a signing certificate…</p>
      ) : loadError || !preference ? (
        <p className="form-error" role="alert">{loadError || "Could not load signing settings."}</p>
      ) : (
        <>
          {shown ? (
            <div className="signing-certificate">
              <span>{shown.subject}</span>
              <span className="sending-identity-detail">Issued by {shown.issuer} · Expires {certificateExpiry(shown)}</span>
            </div>
          ) : (
            <p className="settings-hint">No signing certificate for this address.</p>
          )}
          {candidates.length > 1 ? (
            <label className="settings-field signing-certificate-picker" htmlFor={pickerId}>
              <span>Signing Certificate</span>
              <select
                id={pickerId}
                aria-label={`Signing Certificate for ${address}`}
                value={pinned?.fingerprint ?? ""}
                disabled={saving}
                onChange={(event) => {
                  void save(preference.signByDefault, event.target.value || null);
                }}
              >
                <option value="">Automatic (certificate expiring last)</option>
                {candidates.map((candidate) => (
                  <option key={candidate.fingerprint} value={candidate.fingerprint}>
                    {candidateOptionLabel(candidate)}
                  </option>
                ))}
              </select>
            </label>
          ) : null}
          <label className="settings-switch signing-default-toggle" htmlFor={toggleId}>
            <span>Sign by Default</span>
            <input
              id={toggleId}
              type="checkbox"
              aria-label={`Sign by Default for ${address}`}
              checked={preference.signByDefault}
              aria-describedby={warning ? toggleId + "-warning" : undefined}
              disabled={saving || preference.signingRoute === "protonBridge"}
              onChange={(event) => {
                void save(event.target.checked, preference.certificateFingerprint);
              }}
            />
          </label>
          {warning && <p id={toggleId + "-warning"} className="settings-hint">{warning}</p>}
          {managesIdentities ? (
            <div className="signing-actions">
              <button type="button" className="btn" disabled={picking || saving} onClick={() => void startImport()}>
                Import Certificate…
              </button>
              {shown && !confirmingRemove ? (
                <button type="button" className="btn" disabled={saving} onClick={() => {
                  setRemoveError("");
                  setConfirmingRemove(true);
                }}>
                  Remove Certificate
                </button>
              ) : null}
            </div>
          ) : null}
          {managesIdentities && confirmingRemove && shown ? (
            <InlineConfirm
              ariaLabel="Remove Certificate Confirmation"
              title="Remove this certificate from ThreeStrands? Mail you sign later needs it imported again."
              focusCancel
              cancelLabel="Cancel"
              onCancel={() => {
                setConfirmingRemove(false);
                setRemoveError("");
              }}
              disabled={removeBusy}
              actions={[{ label: "Remove Certificate", className: "btn-danger", onClick: () => void removeCertificate() }]}
            >
              {removeError ? <p className="form-error" role="alert">{removeError}</p> : null}
            </InlineConfirm>
          ) : null}
          {pickError ? <p className="form-error" role="alert">{pickError}</p> : null}
          {saveError ? <p className="form-error" role="alert">{saveError}</p> : null}
          {importedAddresses.length > 0 ? (
            <p className="settings-hint" role="status">
              Imported a certificate for {importedAddresses.join(", ")}.
            </p>
          ) : null}
        </>
      )}
      {pendingFile ? (
        <Modal
          title="Import Signing Certificate"
          initialFocusRef={passwordInput}
          onClose={closeImport}
          dismissible={!importBusy}
        >
          <form
            className="signing-import-dialog"
            onSubmit={(event) => {
              event.preventDefault();
              void submitImport();
            }}
          >
            <p>Import the signing certificate from {pendingFile.fileName}.</p>
            <label className="settings-field" htmlFor={passwordId}>
              <span>Password</span>
              <input
                id={passwordId}
                ref={passwordInput}
                type="password"
                autoComplete="off"
                value={importPassword}
                disabled={importBusy}
                onChange={(event) => setImportPassword(event.target.value)}
              />
            </label>
            {importError ? <p className="form-error" role="alert">{importError}</p> : null}
            <div className="signing-import-actions">
              <button type="button" className="btn" disabled={importBusy} onClick={closeImport}>Cancel</button>
              <button type="submit" className="btn btn-primary" disabled={importBusy}>Import</button>
            </div>
          </form>
        </Modal>
      ) : null}
    </div>
  );
}

/**
 * The signing section of an account's sending settings: the
 * encrypted-reply note once, then one row per sending address.
 */
export function SigningSettingsList({ account, addresses }: { account: string; addresses: string[] }) {
  const seen = new Set<string>();
  const unique = addresses.filter((address) => {
    const key = address.trim().toLowerCase();
    if (!key || seen.has(key)) return false;
    seen.add(key);
    return true;
  });
  if (unique.length === 0) return null;
  return (
    <div className="signing-settings">
      <h4>Signing</h4>
      <p className="settings-hint">{SIGNING_ENCRYPTED_REPLY_NOTE}</p>
      {unique.map((address) => (
        <SigningIdentityRow key={address.toLowerCase()} account={account} address={address} />
      ))}
    </div>
  );
}
