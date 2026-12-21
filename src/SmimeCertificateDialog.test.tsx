import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { formatDateTime, formatFullDate } from "./dateFormatting";
import type { SmimeVerdict } from "./domain";
import { SmimeCertificateDialog } from "./SmimeCertificateDialog";

const verdict: SmimeVerdict = {
  kind: "detachedSigned",
  status: "trusted",
  certificate: {
    subject: "CN=Ada Lovelace,O=Example Inc",
    issuer: "CN=Example CA,O=Example Inc,C=US",
    sanEmails: ["ada@example.com", "ada@launch.example"],
    notBefore: "2025-01-01T00:00:00Z",
    notAfter: "2027-06-15T00:00:00Z",
    sha256Fingerprint: "0123456789abcdef".repeat(4),
  },
  digestAlgorithm: "SHA-256",
  signatureAlgorithm: "RSASSA-PKCS1-v1_5",
  signingTime: "2026-11-20T09:30:00Z",
  verifiedAt: "2026-11-24T12:00:00Z",
};

describe("SmimeCertificateDialog", () => {
  afterEach(() => { cleanup(); vi.clearAllMocks(); });

  it("shows the certificate, its algorithms, and the claimed and checking times apart", () => {
    const onClose = vi.fn();
    render(<SmimeCertificateDialog verdict={verdict} onClose={onClose} />);
    const dialog = screen.getByRole("dialog", { name: "Signing Certificate" });
    expect(within(dialog).getByText("ThreeStrands verified this signature.")).toBeVisible();
    expect(within(dialog).getByText("CN=Ada Lovelace,O=Example Inc")).toBeVisible();
    expect(within(dialog).getByText("ada@example.com, ada@launch.example")).toBeVisible();
    expect(within(dialog).getByText("CN=Example CA,O=Example Inc,C=US")).toBeVisible();
    expect(within(dialog).getByText(formatFullDate(new Date("2025-01-01T00:00:00Z")))).toBeVisible();
    expect(within(dialog).getByText(formatFullDate(new Date("2027-06-15T00:00:00Z")))).toBeVisible();
    expect(within(dialog).getByText("0123 4567 89AB CDEF 0123 4567 89AB CDEF 0123 4567 89AB CDEF 0123 4567 89AB CDEF"))
      .toHaveClass("smime-certificate-fingerprint");
    expect(within(dialog).getByText("SHA-256")).toBeVisible();
    expect(within(dialog).getByText("RSASSA-PKCS1-v1_5")).toBeVisible();
    // The signing time is the sender's claim; the checking time is ThreeStrands' own.
    expect(within(dialog).getByText("Signing time, claimed by the sender")).toBeVisible();
    expect(within(dialog).getByText(formatDateTime(new Date("2026-11-20T09:30:00Z")))).toBeVisible();
    expect(within(dialog).getByText("Checked by ThreeStrands")).toBeVisible();
    expect(within(dialog).getByText(formatDateTime(new Date("2026-11-24T12:00:00Z")))).toBeVisible();
    // Read-only: no editable controls beyond dismissal.
    expect(within(dialog).queryByRole("textbox")).not.toBeInTheDocument();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("closes with Escape", () => {
    const onClose = vi.fn();
    render(<SmimeCertificateDialog verdict={verdict} onClose={onClose} />);
    expect(screen.getByRole("dialog", { name: "Signing Certificate" })).toBeVisible();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
  });

  it("says in words when the certificate has expired", () => {
    const onClose = vi.fn();
    render(<SmimeCertificateDialog verdict={{ ...verdict, status: "expired" }} onClose={onClose} />);
    expect(screen.getByText("The signing certificate has expired.")).toBeVisible();
  });
});
