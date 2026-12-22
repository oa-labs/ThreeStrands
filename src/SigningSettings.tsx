import { useEffect, useId, useState } from "react";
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
 * picker to pin one of them.
 */
function SigningIdentityRow({ account, address }: { account: string; address: string }) {
  const { identities, preference, loading, error: loadError, setPreference } = useSigningInfo(account, address);
  const [saveError, setSaveError] = useState("");
  const [saving, setSaving] = useState(false);
  const toggleId = useId();
  const pickerId = useId();

  const candidates = identities?.candidates ?? [];
  const pinned = preference?.certificateFingerprint
    ? candidates.find((candidate) => candidate.fingerprint === preference.certificateFingerprint)
    : undefined;
  const shown = pinned ?? automaticCandidate(candidates);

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
              disabled={saving}
              onChange={(event) => {
                void save(event.target.checked, preference.certificateFingerprint);
              }}
            />
          </label>
          {saveError ? <p className="form-error" role="alert">{saveError}</p> : null}
        </>
      )}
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
