import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { SenderFeedback, TrustSection } from "./SenderSections";
import { mailClient } from "./data/client";
import type { Message, MessageTrust, SenderDeliveryPattern, SenderFamiliarity, SmimeVerdict } from "./domain";
import type { TrustReport } from "./senderSignals";

vi.mock("./data/client", () => ({ mailClient: { confirmSenderDelivery: vi.fn(), forgetSenderDelivery: vi.fn(), messageTrust: vi.fn(), checkMessageTrust: vi.fn(), senderFamiliarity: vi.fn() } }));

const pattern = (id: string, linkOrigins: string[]): SenderDeliveryPattern => ({
  id, senderEmail: "requests@signing.example", replyTo: null, linkOrigins, authenticated: true,
  sourceMessageId: `m-${id}`, confirmedAt: "2026-10-26T12:00:00Z",
});

type Feedback = NonNullable<TrustReport["feedback"]>;
const feedback = (overrides: Partial<Feedback>): Feedback => ({
  requester: "requests@signing.example", replyTo: null, linkOrigins: ["https://a.example"],
  patterns: [], matching: null, authenticated: true, covered: false, relevant: true, ...overrides,
});

describe("SenderFeedback", () => {
  afterEach(() => { cleanup(); vi.clearAllMocks(); });

  it("offers trust, not forgetting, when the message is not covered", () => {
    render(<SenderFeedback messageId="m" feedback={feedback({ patterns: [pattern("p1", ["https://b.example"])] })} />);
    const button = screen.getByRole("button", { name: "Trust This Address for This Account" });
    expect(button).toBeEnabled();
    expect(screen.queryByRole("button", { name: "Forget Confirmation" })).not.toBeInTheDocument();
    expect(button).toHaveAccessibleDescription(expect.stringContaining("a year"));
    const scope = screen.getByText(/Trust will apply to this sending address/);
    expect(button.compareDocumentPosition(scope) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("offers no trust button when earlier confirmations cover the message, and lets each be forgotten", async () => {
    const first = pattern("p1", ["https://a.example"]);
    const second = pattern("p2", ["https://b.example"]);
    vi.mocked(mailClient.forgetSenderDelivery).mockResolvedValue(undefined);
    const { container } = render(<SenderFeedback messageId="m" feedback={feedback({ covered: true, patterns: [first, second] })} />);
    expect(screen.queryByRole("button", { name: "Trust This Address for This Account" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Forget Confirmation" })).not.toBeInTheDocument();
    expect(container.querySelector(".context-sender-feedback > .context-sender-actions")).toBeNull();
    expect(screen.getByText("Remembered Senders")).toBeInTheDocument();
    const forgetButtons = screen.getAllByRole("button", { name: /Forget Confirmation for/ });
    const secondForget = forgetButtons[1];
    if (!secondForget) throw new Error("expected a second Forget Confirmation button");
    fireEvent.click(secondForget);
    await waitFor(() => expect(mailClient.forgetSenderDelivery).toHaveBeenCalledWith("p2"));
  });
});

describe("TrustSection S/MIME row", () => {
  const message: Message = {
    id: "m1", threadId: "t1", sender: "Ada Lovelace <ada@example.com>", recipients: ["me@example.com"],
    sentAt: "2026-09-01T10:00:00Z", bodyHtml: "<p>Hello</p>", bodyText: "Hello", unread: false, attachments: [],
  };
  const familiarity: SenderFamiliarity = {
    sentCount: 0, firstSentAt: null, receivedBefore: true, firstReceivedAt: "2026-01-01T00:00:00Z",
    contactName: null, nameMatches: [], knownDomains: [],
  };
  const smime = (overrides: Partial<SmimeVerdict>): SmimeVerdict => ({
    kind: "detachedSigned", status: "trusted",
    certificate: {
      subject: "CN=Ada Lovelace,O=Example Inc", issuer: "CN=Example CA,O=Example Inc,C=US",
      sanEmails: ["ada@example.com"], notBefore: "2025-01-01T00:00:00Z", notAfter: "2027-06-15T00:00:00Z",
      sha256Fingerprint: "0123456789abcdef".repeat(4),
    },
    digestAlgorithm: "SHA-256", signatureAlgorithm: "RSASSA-PKCS1-v1_5",
    signingTime: "2026-08-01T00:00:00Z", verifiedAt: "2026-09-01T00:00:00Z", ...overrides,
  });
  const reads = (verdict: SmimeVerdict) => {
    const trust: MessageTrust = {
      fromDomain: "example.com",
      authentication: { spf: null, dkim: "pass", dmarc: "pass", dkimDomains: ["example.com"], spfDomains: [], dkimAligned: true },
      replyTo: null, smime: verdict,
    };
    vi.mocked(mailClient.messageTrust).mockResolvedValue(trust);
    vi.mocked(mailClient.senderFamiliarity).mockResolvedValue(familiarity);
  };

  afterEach(() => { cleanup(); vi.clearAllMocks(); });

  it("offers View certificate on the S/MIME row, opening the dialog with the certificate fields", async () => {
    reads(smime({}));
    render(<TrustSection message={message} subject="Hello" bulk />);
    const section = await screen.findByRole("region", { name: "Sender checks" });
    expect(within(section).getByText("S/MIME verified")).toBeVisible();
    expect(within(section).getByText("Signed by ada@example.com, issued by Example CA")).toBeVisible();

    fireEvent.click(within(section).getByRole("button", { name: "View certificate" }));
    const dialog = await screen.findByRole("dialog", { name: "Signing Certificate" });
    expect(within(dialog).getByText("CN=Ada Lovelace,O=Example Inc")).toBeVisible();
    expect(within(dialog).getByText("ada@example.com")).toBeVisible();
    expect(within(dialog).getByText(/0123 4567 89AB CDEF/)).toBeVisible();
  });

  it("offers no View certificate when the verdict has no certificate to show", async () => {
    reads(smime({ status: "notChecked", certificate: null }));
    render(<TrustSection message={message} subject="Hello" bulk />);
    const section = await screen.findByRole("region", { name: "Sender checks" });
    expect(within(section).getByText("S/MIME not checked")).toBeVisible();
    expect(within(section).queryByRole("button", { name: "View certificate" })).not.toBeInTheDocument();
  });
});

describe("TrustSection check button", () => {
  const message: Message = {
    id: "m1", threadId: "t1", sender: "Ada Lovelace <ada@example.com>", recipients: ["me@example.com"],
    sentAt: "2026-09-01T10:00:00Z", bodyHtml: "<p>Hello</p>", bodyText: "Hello", unread: false, attachments: [],
  };
  const familiarity: SenderFamiliarity = {
    sentCount: 0, firstSentAt: null, receivedBefore: true, firstReceivedAt: "2026-01-01T00:00:00Z",
    contactName: null, nameMatches: [], knownDomains: [],
  };
  const trustWith = (authentication: MessageTrust["authentication"]): MessageTrust => ({
    fromDomain: "example.com", authentication, replyTo: null, smime: null,
  });

  afterEach(() => { cleanup(); vi.clearAllMocks(); });

  it("offers an explicit check when no DKIM verdict was computed automatically", async () => {
    vi.mocked(mailClient.messageTrust).mockResolvedValue(trustWith(null));
    vi.mocked(mailClient.senderFamiliarity).mockResolvedValue(familiarity);
    vi.mocked(mailClient.checkMessageTrust).mockResolvedValue(trustWith(null));
    render(<TrustSection message={message} subject="Hello" bulk />);
    const section = await screen.findByRole("region", { name: "Sender checks" });
    expect(within(section).getByText("ThreeStrands has not checked this sender yet")).toBeVisible();

    fireEvent.click(within(section).getByRole("button", { name: "Check Sender Signatures" }));
    await waitFor(() => expect(mailClient.checkMessageTrust).toHaveBeenCalledWith("m1"));
    // The refreshed read replaces the report.
    await waitFor(() => expect(mailClient.messageTrust).toHaveBeenCalledTimes(2));
  });

  it("offers the check on quiet mail that is not bulk without showing one-off confirmation", async () => {
    vi.mocked(mailClient.messageTrust).mockResolvedValue(trustWith(null));
    vi.mocked(mailClient.senderFamiliarity).mockResolvedValue({ ...familiarity, sentCount: 3, firstSentAt: "2026-01-01T00:00:00Z", deliveryPatterns: [] });
    render(<TrustSection message={message} subject="Hello" bulk={false} />);
    const section = await screen.findByRole("region", { name: "Sender checks" });
    expect(within(section).getByRole("button", { name: "Check Sender Signatures" })).toBeVisible();
    expect(within(section).queryByRole("button", { name: "Confirm This Email" })).not.toBeInTheDocument();
    expect(within(section).queryByText(/Confirmation applies to this email only/)).not.toBeInTheDocument();
  });

  it("hides one-off confirmation on ordinary unchecked bulk mail with no warnings or prior patterns", async () => {
    vi.mocked(mailClient.messageTrust).mockResolvedValue(trustWith(null));
    vi.mocked(mailClient.senderFamiliarity).mockResolvedValue({ ...familiarity, receivedBefore: false, firstReceivedAt: null, deliveryPatterns: [] });
    render(<TrustSection message={message} subject="Hello" bulk />);
    const section = await screen.findByRole("region", { name: "Sender checks" });
    expect(within(section).getByRole("button", { name: "Check Sender Signatures" })).toBeVisible();
    expect(within(section).queryByRole("button", { name: "Confirm This Email" })).not.toBeInTheDocument();
    expect(within(section).queryByText(/Confirmation applies to this email only/)).not.toBeInTheDocument();
  });

  it("offers the check on a certificate result that was not stored", async () => {
    vi.mocked(mailClient.messageTrust).mockResolvedValue({
      ...trustWith({ spf: null, dkim: "pass", dmarc: "pass", dkimDomains: ["example.com"], spfDomains: [], dkimAligned: true }),
      smime: {
        kind: "detachedSigned", status: "trustUnavailable", certificate: null, digestAlgorithm: null,
        signatureAlgorithm: null, signingTime: null, verifiedAt: "2026-09-01T00:00:00Z", provisional: true,
      },
    });
    vi.mocked(mailClient.senderFamiliarity).mockResolvedValue(familiarity);
    render(<TrustSection message={message} subject="Hello" bulk />);
    const section = await screen.findByRole("region", { name: "Sender checks" });
    expect(within(section).getByRole("button", { name: "Check Sender Signatures" })).toBeVisible();
  });

  it("offers no check button once a verdict is on show", async () => {
    vi.mocked(mailClient.messageTrust).mockResolvedValue(trustWith({
      spf: null, dkim: "pass", dmarc: "pass", dkimDomains: ["example.com"], spfDomains: [], dkimAligned: true,
    }));
    vi.mocked(mailClient.senderFamiliarity).mockResolvedValue(familiarity);
    render(<TrustSection message={message} subject="Hello" bulk />);
    const section = await screen.findByRole("region", { name: "Sender checks" });
    expect(within(section).getByText("Sender verified")).toBeVisible();
    expect(within(section).queryByRole("button", { name: "Check Sender Signatures" })).not.toBeInTheDocument();
  });

  it("shows an alert instead of failing silently when the check cannot run", async () => {
    vi.mocked(mailClient.messageTrust).mockResolvedValue(trustWith(null));
    vi.mocked(mailClient.senderFamiliarity).mockResolvedValue(familiarity);
    vi.mocked(mailClient.checkMessageTrust).mockRejectedValue(new Error("provider unavailable"));
    render(<TrustSection message={message} subject="Hello" bulk />);
    const section = await screen.findByRole("region", { name: "Sender checks" });
    fireEvent.click(await within(section).findByRole("button", { name: "Check Sender Signatures" }));
    expect(await within(section).findByRole("alert")).toHaveTextContent("provider unavailable");
  });
});
