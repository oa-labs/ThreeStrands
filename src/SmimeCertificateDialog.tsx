import { Modal } from "./AppChrome";
import { formatDateTime, formatFullDate } from "./dateFormatting";
import type { SmimeStatus, SmimeVerdict } from "./domain";

/** What ThreeStrands concluded about a message's S/MIME signature, in words. */
const STATUS_TEXT: Record<SmimeStatus, string> = {
  trusted: "ThreeStrands verified this signature.",
  expired: "The signing certificate has expired.",
  untrustedIssuer: "ThreeStrands doesn't trust who issued the signing certificate.",
  revoked: "The signing certificate has been revoked.",
  trustUnavailable: "ThreeStrands couldn't check the certificate right now.",
  emailMismatch: "The certificate isn't for the sender's address.",
  wrongUsage: "This certificate wasn't issued for signing email.",
  invalidSignature: "The S/MIME signature on this message didn't verify.",
  weakAlgorithm: "The signature uses an algorithm ThreeStrands considers too weak.",
  malformed: "ThreeStrands couldn't read this S/MIME signature.",
  certificateMissing: "The signature doesn't include a signing certificate.",
  unsupportedEncrypted: "This message is encrypted with S/MIME and can't be opened yet.",
  notChecked: "ThreeStrands has not checked this S/MIME signature yet.",
};

/** A date as certificate validity reads, falling back to the stored value when it cannot be read. */
function certificateDate(iso: string | null): string {
  if (!iso) return "—";
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : formatFullDate(date);
}

/** A timestamp as metadata reads, falling back to the stored value when it cannot be read. */
function checkedAt(iso: string | null): string {
  if (!iso) return "—";
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : formatDateTime(date);
}

/** Lower-case hex grouped for reading, in blocks of four characters. */
function groupedFingerprint(hex: string): string {
  return hex.toUpperCase().replace(/(.{4})(?=.)/g, "$1 ");
}

/**
 * The signing certificate behind an S/MIME verdict, read-only: who it names,
 * who issued it, when it is valid, its fingerprint and algorithms, the
 * signing time exactly as the sender claimed it, and when ThreeStrands
 * checked. The claiming and checking times are shown apart because only the
 * checking time is ThreeStrands' own.
 */
export function SmimeCertificateDialog({ verdict, onClose }: { verdict: SmimeVerdict; onClose(): void }) {
  const cert = verdict.certificate;
  const fields: [string, string][] = [
    ["Subject", cert?.subject ?? "—"],
    ["Email addresses", cert && cert.sanEmails.length > 0 ? cert.sanEmails.join(", ") : "—"],
    ["Issuer", cert?.issuer ?? "—"],
    ["Valid from", certificateDate(cert?.notBefore ?? null)],
    ["Valid until", certificateDate(cert?.notAfter ?? null)],
    ["Digest algorithm", verdict.digestAlgorithm ?? "—"],
    ["Signature algorithm", verdict.signatureAlgorithm ?? "—"],
    ["Signing time, claimed by the sender", checkedAt(verdict.signingTime)],
    ["Checked by ThreeStrands", checkedAt(verdict.verifiedAt)],
  ];
  return (
    <Modal title="Signing Certificate" className="smime-certificate-modal" onClose={onClose}>
      <div className="smime-certificate">
        <p className="smime-certificate-status">{STATUS_TEXT[verdict.status]}</p>
        <dl className="smime-certificate-fields">
          {fields.map(([label, value]) => (
            <div key={label}><dt>{label}</dt><dd>{value}</dd></div>
          ))}
          <div>
            <dt>SHA-256 fingerprint</dt>
            <dd className="smime-certificate-fingerprint">{cert ? groupedFingerprint(cert.sha256Fingerprint) : "—"}</dd>
          </div>
        </dl>
      </div>
    </Modal>
  );
}
