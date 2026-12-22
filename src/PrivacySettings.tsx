import { useEffect, useState } from "react";
import { getRetentionDays, setRetentionDays, RETENTION_OPTIONS } from "./retentionSettings";
import {
  getSignatureVerification,
  setSignatureVerification,
  SIGNATURE_VERIFICATION_OPTIONS,
  type SignatureVerification,
} from "./signatureVerificationSettings";

export function PrivacySettings({
  loadRemoteImages,
  onLoadRemoteImagesChange,
}: {
  loadRemoteImages: boolean;
  onLoadRemoteImagesChange(value: boolean): void;
}) {
  const [retentionDays, setRetentionDaysState] = useState<number | null>(null);
  const [signatureVerification, setSignatureVerificationState] =
    useState<SignatureVerification>("known");

  useEffect(() => {
    void getRetentionDays().then(setRetentionDaysState);
  }, []);

  useEffect(() => {
    void getSignatureVerification().then(setSignatureVerificationState);
  }, []);

  return (
    <section className="settings-section wide-label-settings" aria-label="Privacy">
      <h3>Local Storage</h3>
      <label className="settings-field settings-field-row">
        <span>Keep Mail on This Device For</span>
        <select
          value={retentionDays === null ? "forever" : String(retentionDays)}
          onChange={(event) => {
            const next = event.target.value === "forever" ? null : Number(event.target.value);
            setRetentionDaysState(next);
            void setRetentionDays(next);
          }}
        >
          {RETENTION_OPTIONS.map((option) => (
            <option key={option.label} value={option.value === null ? "forever" : String(option.value)}>
              {option.label}
            </option>
          ))}
        </select>
      </label>
      <span className="settings-hint settings-field-detail">
        Conversations whose newest message is older than this are removed from
        ThreeStrands's local cache, including Trash. Starred conversations are
        kept unless they are in Trash. Mail stays on the server.
      </span>

      <h3>Message Images</h3>
      <label className="settings-switch">
        <span>Load Remote Images Automatically</span>
        <input
          type="checkbox"
          checked={loadRemoteImages}
          onChange={(event) => onLoadRemoteImagesChange(event.target.checked)}
        />
      </label>
      <span className="settings-hint">
        When disabled, images stay blocked until you choose Load images in a message.
      </span>

      <h3>Sender Signatures</h3>
      <label className="settings-field settings-field-row">
        <span>Verify Sender Signatures</span>
        <select
          value={signatureVerification}
          onChange={(event) => {
            const next = event.target.value as SignatureVerification;
            setSignatureVerificationState(next);
            void setSignatureVerification(next);
          }}
        >
          {SIGNATURE_VERIFICATION_OPTIONS.map((option) => (
            <option key={option.value} value={option.value}>
              {option.label}
            </option>
          ))}
        </select>
      </label>
      <span className="settings-hint settings-field-detail">
        Checking a sender&apos;s signature looks up domain names through your DNS
        resolver, never message content, so a sender could learn you opened
        their message. With People You Know, ThreeStrands checks only senders
        you&apos;ve written to or saved as a contact, and only signatures from
        their own domain. You can check any message yourself from its Sender
        checks. This choice stays on this device.
      </span>

    </section>
  );
}
