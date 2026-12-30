import { describe, expect, it } from "vitest";
import type { Message, MessageAttachment, MessageTrust, SenderDeliveryPattern, SenderFamiliarity, SenderRule, SmimeCertificate, SmimeStatus, SmimeVerdict, SplitInbox, ThreadDetail } from "./domain";
import { formatFullDate } from "./dateFormatting";
import { buildThreadTextIndex } from "./quotedHistory";
import { analyzeLinks, bulkMessage, latestInbound, matchingRule, matchingSplit, siteOf, trustHeadline, trustReport, DELIVERY_TRUST_DAYS, NEW_SENDER_DAYS, TRUST_ATTACHMENT_LIMIT, TRUST_MISMATCH_LIMIT, TRUST_SUBJECT_WORD_LIMIT, type LinkAnalysis, type TrustInput } from "./senderSignals";

const own = new Set(["you@example.com"]);
function at<T>(items: readonly T[], index: number): T {
  const item = items[index];
  if (item === undefined) throw new Error(`expected item at index ${index}`);
  return item;
}
const redirectWrappers = [
  { name: "Google", wrap: (target: string) => `https://www.google.com/url?q=${encodeURIComponent(target)}&sa=D&source=calendar` },
  { name: "Safe Links", wrap: (target: string) => `https://nam01.safelinks.protection.outlook.com/?url=${encodeURIComponent(target)}&data=example&sdata=signature&reserved=0` },
];

function message(id: string, sender: string, extra: Partial<Message> = {}): Message {
  return { id, threadId: "t", sender, recipients: [], sentAt: "2026-10-01T00:00:00Z", bodyHtml: "", bodyText: "", unread: false, attachments: [], ...extra };
}

function detail(messages: Message[], labels: string[] = ["INBOX"]): ThreadDetail {
  return { thread: { id: "t", labels } as ThreadDetail["thread"], messages };
}

describe("bulk mail detection", () => {
  const listed = message("n", "News <news@launch.example>", { unsubscribe: { methods: ["web"], listId: null } });

  it("counts a List-Unsubscribe option or the Updates and Promotions categories", () => {
    expect(bulkMessage(detail([listed]), own)?.id).toBe("n");
    const plain = message("p", "news@launch.example");
    expect(bulkMessage(detail([plain], ["INBOX", "CATEGORY_UPDATES"]), own)?.id).toBe("p");
    expect(bulkMessage(detail([plain], ["INBOX", "CATEGORY_PROMOTIONS"]), own)?.id).toBe("p");
    expect(bulkMessage(detail([plain], ["INBOX", "CATEGORY_SOCIAL", "CATEGORY_PERSONAL"]), own)).toBeNull();
    expect(bulkMessage(detail([message("e", "news@launch.example", { unsubscribe: { methods: [], listId: "x" } })]), own)).toBeNull();
  });

  it("looks at the newest message from someone else, past the user's own reply", () => {
    const reply = message("r", "You <you@example.com>");
    expect(latestInbound(detail([listed, reply]), own)?.id).toBe("n");
    expect(bulkMessage(detail([listed, reply]), own)?.id).toBe("n");
    expect(latestInbound(detail([reply]), own)).toBeNull();
    expect(bulkMessage(detail([reply], ["CATEGORY_UPDATES"]), own)).toBeNull();
  });
});

describe("matching split", () => {
  const split = (matchKind: SplitInbox["matchKind"], matchValue: string, accountId = "you@example.com"): SplitInbox =>
    ({ id: `${matchKind}:${matchValue}:${accountId}`, name: matchValue, matchKind, matchValue, sortOrder: 0, createdAt: "", accountId });

  it("finds an address or domain rule in the same account only", () => {
    expect(matchingSplit([split("pattern", "news@")], "you@example.com", "News@Launch.example")?.matchValue).toBe("news@");
    expect(matchingSplit([split("domain", "launch.example")], "you@example.com", "news@launch.example")?.matchValue).toBe("launch.example");
    expect(matchingSplit([split("domain", "launch.example", "work@example.org")], "you@example.com", "news@launch.example")).toBeNull();
    expect(matchingSplit([split("domain", "example")], "you@example.com", "news@launch.example")).toBeNull();
    expect(matchingSplit([split("label", "CATEGORY_UPDATES")], "you@example.com", "news@launch.example")).toBeNull();
  });
});

describe("matching mute rule", () => {
  const rule = (matchKind: SenderRule["matchKind"], matchValue: string, accountId = "you@example.com"): SenderRule =>
    ({ id: `${matchKind}:${matchValue}:${accountId}`, accountId, matchKind, matchValue, action: "mute", createdAt: "2026-10-14T00:00:00Z" });

  it("matches the exact address or exact domain in the same account only", () => {
    expect(matchingRule([rule("address", "news@launch.example")], "You@Example.com", "News@Launch.example")?.matchKind).toBe("address");
    expect(matchingRule([rule("domain", "launch.example")], "you@example.com", "billing@launch.example")?.matchKind).toBe("domain");
    expect(matchingRule([rule("domain", "launch.example")], "you@example.com", "news@mail.launch.example")).toBeNull();
    expect(matchingRule([rule("address", "news@launch.example")], "you@example.com", "breaking-news@launch.example")).toBeNull();
    expect(matchingRule([rule("address", "news@launch.example", "work@example.org")], "you@example.com", "news@launch.example")).toBeNull();
  });

  it("ignores a block, which is not a mute to undo", () => {
    const block: SenderRule = { ...rule("address", "prize@lottery.example"), action: "block" };
    expect(matchingRule([block], "you@example.com", "prize@lottery.example")).toBeNull();
  });
});

describe("link analysis", () => {
  it("groups hosts into sites, keeping country domains that register one level down", () => {
    expect(siteOf("WWW.Example.com.")).toBe("example.com");
    expect(siteOf("click.mail.example.com")).toBe("example.com");
    expect(siteOf("shop.example.co.uk")).toBe("example.co.uk");
    expect(siteOf("news.example.de")).toBe("example.de");
    expect(siteOf("192.0.2.10")).toBe("192.0.2.10");
  });

  it("reads a table-laid-out newsletter: sites by frequency, tracking pixels, and matching link text", () => {
    const newsletter = `
      <table role="presentation"><tr><td>
        <a href="https://click.launch.example/r/1">Read the post</a>
        <a href="https://www.launch.example/pricing">launch.example/pricing</a>
        <a href="https://click.launch.example/r/2"><img src="https://cdn.launch.example/hero.png" width="600" height="300"></a>
        <a href="https://social.example/launch">Follow us</a>
        <a href="mailto:hello@launch.example">hello@launch.example</a>
        <a href="javascript:void(0)">launch.example</a>
      </td></tr></table>
      <img src="https://open.tracker.example/o.gif" width="1" height="1" alt="">
      <img src="https://open.tracker.example/b.gif" style="display:none">
      <img src="cid:logo" width="1" height="1">`;
    expect(analyzeLinks(newsletter)).toMatchObject({ sites: ["launch.example", "social.example"], mismatches: [], trackingImages: 2 });
  });

  it("flags plain-paragraph link text that names one site while the link opens another", () => {
    const notice = `
      <div><p>Your account needs attention. Sign in at
        <a href="http://203.0.113.9/login">https://www.bank.example/login</a> or
        <a href="https://bank-example.test/verify">bank.example</a> today.</p>
        <p><a href="https://bank-example.test/again">BANK.EXAMPLE</a></p>
        <p><a href="https://help.bank.example">help.bank.example</a></p></div>`;
    const links = analyzeLinks(notice);
    expect(links.mismatches).toMatchObject([
      { shown: "bank.example", opens: "203.0.113.9", link: { href: "http://203.0.113.9/login", text: "https://www.bank.example/login" } },
      { shown: "bank.example", opens: "bank-example.test" },
    ]);
    expect(links.trackingImages).toBe(0);
  });

  it.each(redirectWrappers)("compares $name destinations without changing the actual link", ({ wrap }) => {
    // Both paragraph invites and table layouts must follow the same rule.
    for (const target of [
      "https://us02web.zoom.us/j/123456789?pwd=example.1",
      "https://meet.google.com/abc-defg-hij",
      "https://teams.microsoft.com/l/meetup-join/example?context=%7B%22Tid%22%3A%22example%22%7D",
      "https://partner.example/doc?one=1&two=two%20words",
    ]) {
      const href = wrap(target);
      const escapedHref = href.replaceAll("&", "&amp;");
      const escapedText = target.replaceAll("&", "&amp;");
      for (const html of [
        `<p><a href="${escapedHref}">${escapedText}</a></p>`,
        `<table><tr><td><a href="${escapedHref}">${escapedText}</a></td></tr></table>`,
      ]) {
        const analysis = analyzeLinks(html);
        expect(analysis.mismatches).toEqual([]);
        expect(analysis.sites).toEqual([siteOf(new URL(target).hostname)]);
        expect(analysis.links).toMatchObject([{ link: { href, text: target }, host: new URL(target).hostname }]);
      }
      expect(analyzeLinks(`<a href="${escapedHref}">${escapedHref}</a>`).mismatches).toEqual([]);
    }
  });

  it.each(redirectWrappers)("still warns when $name wraps a different site", ({ wrap }) => {
    const href = wrap("https://unrelated.example/login");
    const analysis = analyzeLinks(`<a href="${href}">https://us02web.zoom.us/j/123456789</a>`);
    expect(analysis.mismatches).toEqual([{
      shown: "zoom.us", opens: "unrelated.example", link: { href, text: "https://us02web.zoom.us/j/123456789" },
    }]);
  });

  it("keeps warnings for look-alike endpoints, malformed destinations, and ambiguous parameters", () => {
    const target = encodeURIComponent("https://us02web.zoom.us/j/123456789");
    const wrappers = [
      `https://www.google.com.evil.example/url?q=${target}`,
      `https://evil.example/url?q=${target}`,
      `https://calendar.google.com/url?q=${target}`,
      `https://www.google.com/other?q=${target}`,
      `http://www.google.com/url?q=${target}`,
      `https://user@www.google.com/url?q=${target}`,
      `https://www.google.com:8443/url?q=${target}`,
      `https://www.google.com/url?q=${target}&q=https://evil.example`,
      `https://www.google.com/url?q=${target}&url=https://evil.example`,
      "https://www.google.com/url?q=%FF",
      "https://www.google.com/url?q=%zz",
      "https://www.google.com/url?q=javascript%3Aalert(1)",
      "https://www.google.com/url?q=%2F%2Fus02web.zoom.us",
      `https://www.google.com/url?q=${encodeURIComponent(target)}`,
      "https://www.google.com/url?source=calendar",
      `https://nam01.safelinks.protection.outlook.com.evil.example/?url=${target}`,
      `https://evilsafelinks.protection.outlook.com/?url=${target}`,
      `https://nam01.safelinks.protection.outlook.com/other?url=${target}`,
      `https://nam01.safelinks.protection.outlook.com/?url=${target}&url=https://evil.example`,
      "https://nam01.safelinks.protection.outlook.com/?url=data%3Atext%2Fhtml%2Cexample",
      "https://nam01.safelinks.protection.outlook.com/?url=",
      "https://nam01.safelinks.protection.outlook.com/",
      // Nested redirects are deliberately not recursively trusted.
      at(redirectWrappers, 0).wrap(at(redirectWrappers, 1).wrap("https://us02web.zoom.us/j/123456789")),
    ];
    for (const href of wrappers) {
      expect(analyzeLinks(`<a href="${href}">us02web.zoom.us</a>`).mismatches, href).toHaveLength(1);
    }
  });

  it("reads links only from the part shown before folded quoted history", () => {
    // Someone else's mail system rewrote the links in the email being quoted:
    // the text still names the site, but the link opens a scanning service.
    const rewritten = '<a href="https://scan.relay.example/v2/url?u=https-3A__partner.example_">partner.example</a>';
    const replyAttribution = `
      <div dir="ltr"><p>Thanks, see you Tuesday.</p>
        <p><a href="https://agenda.example/tue">agenda.example/tue</a></p></div>
      <div><div dir="ltr">On Tue, Oct 13, 2026 at 9:14 AM Jane Doe &lt;jane@example.com&gt; wrote:<br></div>
        <blockquote style="margin:0 0 0 .8ex;border-left:1px solid #ccc;padding-left:1ex">
          <p>Details are at ${rewritten}.</p>
          <img src="https://open.tracker.example/q.gif" width="1" height="1" alt="">
        </blockquote></div>`;
    const headerCluster = `
      <table><tr><td><p>Approved — go ahead.</p></td></tr></table>
      <hr>
      <p><b>From:</b> Jane Doe &lt;jane@example.com&gt;<br><b>Sent:</b> Tuesday, October 13, 2026 9:14 AM<br>
        <b>To:</b> Bob Lee &lt;bob@example.com&gt;<br><b>Subject:</b> Order</p>
      <table><tr><td><p>Track the order at ${rewritten}.</p></td></tr></table>`;
    for (const body of [replyAttribution, headerCluster]) {
      const links = analyzeLinks(body);
      expect(links.mismatches).toEqual([]);
      expect(links.sites).not.toContain("relay.example");
    }
    expect(analyzeLinks(replyAttribution)).toMatchObject({ sites: ["agenda.example"], mismatches: [], trackingImages: 1 });

    // The same link in the reply's own words still warns, quoted history or not.
    const ownWords = `<p>Sign in at ${rewritten} today.</p>${replyAttribution}`;
    expect(analyzeLinks(ownWords).mismatches).toMatchObject([{ shown: "partner.example", opens: "relay.example" }]);
    expect(analyzeLinks(`<p>Sign in at ${rewritten} today.</p>`).mismatches).toMatchObject([{ shown: "partner.example", opens: "relay.example" }]);
  });

  it("folds with the conversation text before the message, as the reader does", () => {
    // A signature the thread already showed folds along with the quote below it.
    const signature = 'Jane Doe<br>Partnerships, Example Co<br><a href="https://scan.relay.example/r?u=partner.example">partner.example</a>';
    const body = `Fixed now.<br><br>${signature}<br><br>On Mon, A. Sender wrote:<blockquote>Is the feed fixed?</blockquote>`;
    const prior = buildThreadTextIndex(["Can you check the feed?\n\nJane Doe\nPartnerships, Example Co\npartner.example"]).before(1);
    expect(analyzeLinks(body, prior).mismatches).toEqual([]);
    expect(analyzeLinks(body).mismatches).toMatchObject([{ shown: "partner.example", opens: "relay.example" }]);
  });

  it("reads nothing from an empty body and never treats an email address as link text", () => {
    expect(analyzeLinks("  ")).toEqual({ sites: [], mismatches: [], links: [], trackingImages: 0 });
    expect(analyzeLinks('<a href="https://other.example">ops@bank.example</a>').mismatches).toEqual([]);
  });

  it("does not fetch or run anything while reading the body", () => {
    // A parsed document is inert: no script runs and no image request starts.
    (globalThis as { __ran?: boolean }).__ran = false;
    analyzeLinks('<img src="https://tracker.example/p.gif" onerror="globalThis.__ran=true"><script>globalThis.__ran=true</script>');
    expect((globalThis as { __ran?: boolean }).__ran).toBe(false);
  });
});

describe("trust findings", () => {
  const noLinks: LinkAnalysis = { sites: [], mismatches: [], links: [], trackingImages: 0 };
  const trust = (authentication: MessageTrust["authentication"], extra: Partial<MessageTrust> = {}): MessageTrust =>
    ({ fromDomain: "launch.example", authentication, replyTo: null, smime: null, ...extra });
  const verdicts = (dkim: string | null, dmarc: string | null, dkimAligned = false, dkimDomains: string[] = []) =>
    ({ spf: null, dkim, dmarc, dkimDomains, spfDomains: [], dkimAligned });
  const report = (value: MessageTrust | null, links = noLinks) =>
    trustReport({ trust: value, links, familiarity: null, sender: "Launch <news@launch.example>", subject: "Launch news", attachments: [], bulk: true, sentAt: "2026-11-24T12:00:00Z" });
  const first = (value: MessageTrust | null) => {
    const { rows, details } = report(value);
    return [...rows, ...details].find((finding) => finding.kind === "authentication");
  };

  it("calls a DMARC pass verified: ThreeStrands' own aligned DKIM check", () => {
    expect(first(trust(verdicts("pass", "pass", true, ["launch.example"])))).toMatchObject({ tone: "verified", title: "Sender verified", detail: "launch.example passed a DMARC-aligned DKIM check" });
    expect(first(trust(verdicts("pass", "pass")))).toMatchObject({ detail: "launch.example passed a DMARC-aligned DKIM check" });
  });

  it("verifies an aligned DKIM pass when no DMARC policy exists", () => {
    expect(first(trust(verdicts("pass", null, true, ["launch.example"])))).toMatchObject({
      tone: "verified", title: "Sender verified", detail: "launch.example passed DKIM for its own domain",
    });
  });

  it("takes alignment from dkimAligned, not from a signer-domain heuristic", () => {
    // A signer on a subdomain of From shares its organization, but the
    // verifier counts only From equal to or inside the signer domain:
    // an unaligned pass from such a signer is not verified.
    expect(first(trust(verdicts("pass", null, false, ["mail.launch.example"])))).toMatchObject({
      tone: "info", title: "Partly verified", detail: "Signed by mail.launch.example",
    });
    // And the flag alone decides: aligned passes verify whatever the
    // signer list looks like.
    expect(first(trust(verdicts("pass", null, true, ["other.example"])))).toMatchObject({ tone: "verified", title: "Sender verified" });
  });

  it("calls an unaligned pass partly verified and names its signers", () => {
    expect(first(trust(verdicts("pass", null, false, ["mailer.example", "news.mailer.example"])))).toMatchObject({
      tone: "info", title: "Partly verified", detail: "Signed by mailer.example and news.mailer.example",
    });
    expect(first(trust(verdicts("pass", null, false)))).toMatchObject({ tone: "info", title: "Partly verified", detail: "DKIM passed, but not for this sender" });
  });

  it("warns when the DKIM signature does not verify", () => {
    expect(first(trust(verdicts("fail", null)))).toMatchObject({
      tone: "warning", title: "Sender not verified", detail: "The DKIM signature on this message didn't verify",
    });
  });

  it("says what was not checked, without claiming any server reported it", () => {
    expect(first(trust(null))).toMatchObject({ tone: "info", title: "No sender checks", detail: "ThreeStrands has not checked this sender yet" });
    expect(first(trust(verdicts("neutral", null)))).toMatchObject({ tone: "info", title: "No sender checks", detail: "ThreeStrands couldn't verify a DKIM signature for this message" });
    expect(first(trust(verdicts("none", null)))).toMatchObject({ tone: "info", title: "No sender checks", detail: "This message has no DKIM signature" });
    expect(report(null)).toEqual({ summary: null, rows: [], details: [], unchecked: false });
  });

  it("marks only an unskipped, unverdicted message unchecked for the check button", () => {
    // No DKIM verdict: the setting may have skipped the check.
    expect(report(trust(null)).unchecked).toBe(true);
    // Any stored verdict — pass or neutral — counts as checked.
    expect(report(trust(verdicts("pass", "pass", true, ["launch.example"]))).unchecked).toBe(false);
    expect(report(trust(verdicts("neutral", null))).unchecked).toBe(false);
    // An unchecked S/MIME signature alone also offers the check.
    const smimeNotChecked = trust(verdicts("pass", "pass", true, ["launch.example"]), {
      smime: {
        kind: "detachedSigned", status: "notChecked", certificate: null,
        digestAlgorithm: null, signatureAlgorithm: null, signingTime: null, verifiedAt: null,
      },
    });
    expect(report(smimeNotChecked).unchecked).toBe(true);
    // No stored headers at all: nothing to check.
    expect(report(null).unchecked).toBe(false);
  });

  it("lists warnings as rows and folds the verdict, sites, and tracking into details", () => {
    const links: LinkAnalysis = {
      sites: ["launch.example", "social.example"],
      mismatches: Array.from({ length: TRUST_MISMATCH_LIMIT + 2 }, (_, index) => ({ shown: "bank.example", opens: `site${index}.example`, link: { href: `https://site${index}.example/`, text: "bank.example" } })),
      links: [],
      trackingImages: 1,
    };
    const { summary, rows, details } = report(trust(verdicts("pass", "pass", true, ["launch.example"]), { replyTo: "desk@elsewhere.example" }), links);
    expect(summary).toBe("careful");
    expect(rows.map((finding) => finding.kind)).toEqual(["replyTo", "mismatch", "mismatch", "mismatch"]);
    expect(rows[3]?.detail).toBe("Shows bank.example, opens site2.example (and 2 more)");
    expect(rows[1]?.link).toEqual({ href: "https://site0.example/", text: "bank.example" });
    expect(details.map((finding) => finding.kind)).toEqual(["authentication", "sites", "tracking"]);
    expect(details[1]).toMatchObject({ title: "Links open 2 sites", detail: "launch.example, social.example" });
    expect(details[2]?.title).toBe("1 tracking image");
  });

  it("makes the sender check the headline when nothing warns and there is no history", () => {
    const { summary, rows, details } = report(trust(verdicts("pass", "pass", true, ["launch.example"])), { ...noLinks, sites: ["launch.example"] });
    expect(summary).toBeNull();
    expect(rows.map((finding) => finding.title)).toEqual(["Sender verified"]);
    expect(details.map((finding) => finding.kind)).toEqual(["sites"]);
  });
});

describe("S/MIME findings", () => {
  const cert: SmimeCertificate = {
    subject: "CN=Launch News,O=Launch Example",
    issuer: "CN=Example CA,O=Example Inc,C=US",
    sanEmails: ["other@launch.example", "news@launch.example"],
    notBefore: "2025-01-01T00:00:00Z",
    notAfter: "2027-06-15T00:00:00Z",
    sha256Fingerprint: "ab".repeat(32),
  };
  const smime = (status: SmimeStatus, extra: Partial<SmimeVerdict> = {}): SmimeVerdict => ({
    kind: "detachedSigned", status, certificate: cert, digestAlgorithm: "SHA-256",
    signatureAlgorithm: "RSASSA-PKCS1-v1_5", signingTime: "2026-11-20T09:30:00Z", verifiedAt: "2026-11-24T12:00:00Z", ...extra,
  });
  const noLinks: LinkAnalysis = { sites: [], mismatches: [], links: [], trackingImages: 0 };
  const verifiedAuth: MessageTrust["authentication"] = { spf: null, dkim: "pass", dmarc: "pass", dkimDomains: ["launch.example"], spfDomains: [], dkimAligned: true };
  const reportFor = (verdict: SmimeVerdict | null, overrides: Partial<TrustInput> = {}) => trustReport({
    trust: { fromDomain: "launch.example", authentication: verifiedAuth, replyTo: null, smime: verdict },
    links: noLinks, familiarity: null, sender: "Launch <news@launch.example>", subject: "Launch news",
    attachments: [], bulk: true, sentAt: "2026-11-24T12:00:00Z", ...overrides,
  });
  const findingFor = (verdict: SmimeVerdict | null, overrides: Partial<TrustInput> = {}) => {
    const { rows, details } = reportFor(verdict, overrides);
    return [...rows, ...details].find((finding) => finding.kind === "smime");
  };

  it("verifies a trusted signature, naming the signer address that matches From and the issuer", () => {
    expect(findingFor(smime("trusted"))).toMatchObject({
      tone: "verified", title: "S/MIME verified", detail: "Signed by news@launch.example, issued by Example CA",
    });
    expect(findingFor(smime("trusted"))?.smime?.certificate).toBe(cert);
    expect(findingFor(smime("trusted"))?.strong).toBeUndefined();
  });

  it("names the first certificate address when none matches From, and falls back to the full issuer name", () => {
    const foreign = smime("trusted", { certificate: { ...cert, sanEmails: ["ada@elsewhere.example"], issuer: "O=Example Inc,C=US" } });
    expect(findingFor(foreign)).toMatchObject({ detail: "Signed by ada@elsewhere.example, issued by Example Inc" });
    const bare = smime("trusted", { certificate: { ...cert, sanEmails: [], issuer: "C=US" } });
    expect(findingFor(bare)).toMatchObject({ detail: "Signed, issued by C=US" });
  });

  it("shows each status in its own words beside the DKIM finding, strong only for an invalid signature", () => {
    const expiry = `The signing certificate expired on ${formatFullDate(new Date(cert.notAfter))}`;
    const rows: [SmimeStatus, Partial<SmimeVerdict>, { tone: string; title: string; detail?: string; strong?: boolean }][] = [
      ["expired", {}, { tone: "warning", title: "Expired certificate", detail: expiry }],
      ["untrustedIssuer", {}, { tone: "warning", title: "Untrusted certificate issuer", detail: "ThreeStrands doesn't trust Example CA, which issued the signing certificate" }],
      ["revoked", {}, { tone: "warning", title: "Certificate revoked", detail: "The signing certificate has been revoked" }],
      ["emailMismatch", { certificate: { ...cert, sanEmails: ["ada@elsewhere.example"] } }, { tone: "warning", title: "Certificate email doesn't match", detail: "The certificate is for ada@elsewhere.example, not news@launch.example" }],
      ["wrongUsage", {}, { tone: "warning", title: "Certificate not for signing email", detail: "This certificate wasn't issued for signing email" }],
      ["weakAlgorithm", {}, { tone: "warning", title: "Weak signing algorithm", detail: "The signature uses RSASSA-PKCS1-v1_5, which ThreeStrands considers too weak" }],
      ["certificateMissing", { certificate: null }, { tone: "warning", title: "No signing certificate", detail: "The signature doesn't include a signing certificate" }],
      ["malformed", { certificate: null }, { tone: "warning", title: "Couldn't read the signature", detail: "ThreeStrands couldn't read this S/MIME signature" }],
      ["invalidSignature", {}, { tone: "warning", title: "S/MIME signature invalid", detail: "The S/MIME signature on this message didn't verify", strong: true }],
      ["trustUnavailable", {}, { tone: "info", title: "Certificate not checked", detail: "ThreeStrands couldn't check the certificate right now" }],
      ["notChecked", { certificate: null }, { tone: "info", title: "S/MIME not checked", detail: "ThreeStrands has not checked this S/MIME signature yet" }],
      ["unsupportedEncrypted", { kind: "encrypted", certificate: null }, { tone: "info", title: "Encrypted message", detail: "This message is encrypted with S/MIME and can't be opened yet" }],
    ];
    for (const [status, extra, expected] of rows) {
      const finding = findingFor(smime(status, extra));
      expect(finding, status).toMatchObject(expected);
      expect(finding?.smime?.status).toBe(status);
      if (status !== "invalidSignature") expect(finding?.strong, status).toBeUndefined();
    }
    // The verdicts sit beside the DKIM finding rather than replacing it.
    const both = reportFor(smime("trusted"));
    expect([...both.rows, ...both.details].map((finding) => finding.kind)).toContain("authentication");
    expect([...both.rows, ...both.details].map((finding) => finding.kind)).toContain("smime");
    expect(findingFor(null)).toBeUndefined();
  });

  it("counts a trusted signature as a verified sender for the known summary, like a DMARC pass", () => {
    const acquainted: SenderFamiliarity = { sentCount: 2, firstSentAt: "2025-03-01T00:00:00Z", receivedBefore: true, firstReceivedAt: "2025-03-01T00:00:00Z", contactName: null, nameMatches: [], knownDomains: [] };
    const unchecked = { fromDomain: "launch.example", authentication: { spf: null, dkim: "none" as string | null, dmarc: null, dkimDomains: [] as string[], spfDomains: [] as string[], dkimAligned: false }, replyTo: null };
    const trusted = trustReport({ trust: { ...unchecked, smime: smime("trusted") }, links: noLinks, familiarity: acquainted, sender: "Launch <news@launch.example>", subject: "Launch news", attachments: [], bulk: false, sentAt: "2026-11-24T12:00:00Z" });
    expect(trusted.summary).toBe("known");
    const expired = trustReport({ trust: { ...unchecked, smime: smime("expired") }, links: noLinks, familiarity: acquainted, sender: "Launch <news@launch.example>", subject: "Launch news", attachments: [], bulk: false, sentAt: "2026-11-24T12:00:00Z" });
    expect(expired.summary).toBe("careful");
    const unsigned = trustReport({ trust: { ...unchecked, smime: null }, links: noLinks, familiarity: acquainted, sender: "Launch <news@launch.example>", subject: "Launch news", attachments: [], bulk: false, sentAt: "2026-11-24T12:00:00Z" });
    expect(unsigned.summary).toBeNull();
  });
});

describe("trust signals from the user's own history", () => {
  const verified: MessageTrust = { fromDomain: "partner.example", authentication: { spf: null, dkim: "pass", dmarc: "pass", dkimDomains: ["partner.example"], spfDomains: [], dkimAligned: true }, replyTo: null, smime: null };
  const stranger: SenderFamiliarity = { sentCount: 0, firstSentAt: null, receivedBefore: false, firstReceivedAt: null, contactName: null, nameMatches: [], knownDomains: ["partner.example", "studio.example", "example.co.uk"] };
  const input = (overrides: Partial<TrustInput> = {}): TrustInput => ({
    trust: verified,
    links: analyzeLinks(""),
    familiarity: stranger,
    sender: "Jane Rivera <jane@partner.example>",
    subject: "Studio schedule",
    attachments: [],
    bulk: false,
    sentAt: "2026-11-24T12:00:00Z",
    now: new Date("2026-11-24T12:00:00Z"),
    ...overrides,
  });
  const titles = (value: TrustInput) => trustReport(value).rows.map((finding) => finding.title);
  const warnings = (value: TrustInput) => trustReport(value).rows.filter((finding) => finding.tone === "warning");
  const attachment = (filename: string, extra: Partial<MessageAttachment> = {}): MessageAttachment => ({ id: filename, filename, mimeType: "application/octet-stream", size: 1, ...extra });

  const confirmedPattern: SenderDeliveryPattern = {
    id: "confirmed-pattern", senderEmail: "requests@signing.example", replyTo: "ana@customer.example",
    linkOrigins: ["https://help.signing.example", "https://secure.signing.example"], authenticated: true,
    sourceMessageId: "confirmed-request", confirmedAt: "2026-10-26T12:00:00Z",
  };
  const deliveryInput = (overrides: Partial<TrustInput> = {}): TrustInput => input({
    messageId: "future-request", sender: "Requests <requests@signing.example>",
    trust: { ...verified, fromDomain: "signing.example", replyTo: "ana@customer.example" },
    links: analyzeLinks('<p><a href="https://secure.signing.example/sign?token=private">Review</a></p><footer><a href="https://help.signing.example/faq">Help</a></footer>'),
    familiarity: { ...stranger, knownDomains: [], deliveryPatterns: [confirmedPattern] },
    ...overrides,
  });

  it("uses explicit feedback for the exact requester, sender, and web origins without calling the service a known contact", () => {
    const report = trustReport(deliveryInput());
    expect(report.summary).toBeNull();
    expect(report.rows).toMatchObject([{ kind: "delivery", tone: "info", title: "Matches a request you confirmed" }]);
    expect(report.details.find((finding) => finding.kind === "replyTo")).toMatchObject({ tone: "info" });
    expect(report.feedback?.linkOrigins).toEqual(confirmedPattern.linkOrigins);
    expect(JSON.stringify(report.feedback)).not.toContain("private");
    expect(trustReport(deliveryInput({ messageId: "confirmed-request" })).rows[0]?.title).toBe("You confirmed this email is legitimate");

    // A structurally different portal notification uses the same general rule.
    const portal = { ...confirmedPattern, senderEmail: "notices@portal.example", linkOrigins: ["https://portal.example"], replyTo: "lee@studio.example" };
    const value = deliveryInput({ sender: portal.senderEmail, trust: { ...verified, fromDomain: "portal.example", replyTo: portal.replyTo }, links: analyzeLinks('<table><tr><td><a href="https://portal.example/jobs/123">Open job</a></td></tr></table>'), familiarity: { ...stranger, knownDomains: [], deliveryPatterns: [portal] } });
    expect(warnings(value)).toEqual([]);
    expect(trustReport(value).rows[0]?.title).toBe("Matches a request you confirmed");
  });

  it("calls out a new sending address, scheme, port, subdomain, or link destination for a confirmed requester", () => {
    for (const value of [
      deliveryInput({ sender: "other@signing.example" }),
      deliveryInput({ sender: "requests@new-service.example", trust: { ...verified, fromDomain: "new-service.example", replyTo: confirmedPattern.replyTo } }),
      ...["http://secure.signing.example", "https://secure.signing.example:8443", "https://other.signing.example", "https://unfamiliar.example"].map((origin) => deliveryInput({ links: analyzeLinks(`<a href="${origin}/sign">Review</a><a href="https://help.signing.example/faq">Help</a>`) })),
    ]) {
      expect(warnings(value).map((finding) => finding.title)).toContain("Different delivery pattern");
      expect(trustReport(value).rows.some((finding) => finding.key === "delivery-confirmed")).toBe(false);
    }
  });

  describe("trust that grows with each confirmation", () => {
    const delivery = (urls: string[], patterns: SenderDeliveryPattern[], overrides: Partial<TrustInput> = {}) => deliveryInput({
      links: analyzeLinks(urls.map((url) => `<a href="${url}">Open</a>`).join("")),
      familiarity: { ...stranger, knownDomains: [], deliveryPatterns: patterns },
      ...overrides,
    });
    const changed = (value: TrustInput) => warnings(value).find((finding) => finding.key === "delivery-changed");
    const first: SenderDeliveryPattern = { ...confirmedPattern, id: "a", linkOrigins: ["https://a.example"] };
    const second: SenderDeliveryPattern = { ...confirmedPattern, id: "b", linkOrigins: ["https://b.example", "https://c.example"] };

    it("covers a subset of one confirmation and the union of several, without an exact match", () => {
      const subset = delivery(["https://secure.signing.example/x"], [confirmedPattern]);
      expect(changed(subset)).toBeUndefined();
      expect(trustReport(subset).feedback).toMatchObject({ covered: true, matching: null });
      expect(trustReport(subset).rows[0]?.key).toBe("delivery-confirmed");

      const union = delivery(["https://a.example/1", "https://c.example/2"], [first, second]);
      expect(changed(union)).toBeUndefined();
      expect(trustReport(union).feedback?.covered).toBe(true);
      expect(trustReport(delivery([], [first])).feedback?.covered).toBe(true);
    });

    it("names the one new site, and warns again once a confirmation is forgotten", () => {
      expect(changed(delivery(["https://a.example", "https://new.example"], [first, second]))?.detail)
        .toBe("Links to 1 site you haven't confirmed for ana@customer.example: new.example");
      expect(changed(delivery(["https://a.example", "https://c.example"], [first]))?.detail).toContain("c.example");
    });

    it("treats a trusted S/MIME signature as authenticated delivery, and nothing weaker", () => {
      const unsigned = { ...verified, fromDomain: "signing.example", replyTo: "ana@customer.example", authentication: null };
      const smime = (status: SmimeStatus): SmimeVerdict => ({
        kind: "detachedSigned", status, certificate: null, digestAlgorithm: null, signatureAlgorithm: null, signingTime: null, verifiedAt: null,
      });
      const check = (trust: MessageTrust) => trustReport(delivery(["https://secure.signing.example/x"], [confirmedPattern], { trust })).feedback;
      expect(check({ ...unsigned, smime: smime("trusted") })).toMatchObject({ authenticated: true, covered: true });
      expect(check({ ...unsigned, smime: smime("expired") })).toMatchObject({ authenticated: false, covered: false });
      expect(check({ ...unsigned, smime: null })).toMatchObject({ authenticated: false, covered: false });
    });

    it("lets only authenticated confirmations contribute to the union", () => {
      const value = delivery(["https://a.example", "https://b.example"], [first, { ...second, authenticated: false }]);
      expect(changed(value)?.detail).toContain("b.example");
      expect(trustReport(value).feedback?.covered).toBe(false);
    });

    it("expires confirmations a year after they were made, measured from now and not from the message's own date", () => {
      const now = new Date("2026-11-24T12:00:00Z");
      const aged = (days: number, extra = 0) => ({ ...confirmedPattern, confirmedAt: new Date(now.getTime() - days * 86_400_000 - extra).toISOString() });
      const check = (pattern: SenderDeliveryPattern, overrides: Partial<TrustInput> = {}) => delivery(["https://secure.signing.example", "https://help.signing.example"], [pattern], { now, ...overrides });
      for (const pattern of [aged(364), aged(DELIVERY_TRUST_DAYS)]) {
        expect(changed(check(pattern))).toBeUndefined();
        expect(trustReport(check(pattern)).feedback?.matching).not.toBeNull();
      }
      const expired = check(aged(DELIVERY_TRUST_DAYS, 1));
      expect(changed(expired)?.detail).toBe("You last confirmed ana@customer.example more than a year ago");
      expect(trustReport(expired).feedback).toMatchObject({ covered: false, matching: null });
      expect(trustReport(expired).rows.some((finding) => finding.key === "delivery-confirmed")).toBe(false);
      // A sender-chosen old Date header does not bring expired trust back.
      expect(changed(check(aged(400), { sentAt: "2025-01-01T00:00:00Z" }))).toBeDefined();
      // An expired row stops contributing to the union, and a fresh one still counts alone.
      const mixed = delivery(["https://a.example", "https://b.example"], [first, { ...aged(400), linkOrigins: ["https://b.example"] }], { now });
      expect(changed(mixed)?.detail).toContain("b.example");
      // The exact row that confirmed this message still answers the borrowed-name question.
      expect(trustReport(check(aged(400), { messageId: confirmedPattern.sourceMessageId })).rows.some((finding) => finding.key === "delivery-confirmed")).toBe(true);
    });

    it("shows non-default schemes and ports, and caps the list with a count of the rest", () => {
      const detail = changed(delivery(["http://a.example", "https://a.example:8443", "https://one.example", "https://two.example", "https://three.example"], [first]))?.detail;
      expect(detail).toBe("Links to 5 sites you haven't confirmed for ana@customer.example: http://a.example, a.example:8443, one.example (and 2 more)");
    });

    it("says the address differs for delegated mail, and does not warn on direct mail from a confirmed Reply-To requester", () => {
      expect(changed(delivery(["https://a.example"], [first], { sender: "other@signing.example" }))?.detail)
        .toBe("Sent from other@signing.example with replies to ana@customer.example, not an address you've confirmed for ana@customer.example");
      expect(changed(delivery(["https://a.example"], [first], {
        sender: "ana@customer.example",
        trust: { ...verified, fromDomain: "customer.example", replyTo: null },
      }))).toBeUndefined();
      expect(changed(delivery(["https://a.example"], [first], { trust: { ...verified, fromDomain: "signing.example", replyTo: null } }))).toBeUndefined();

      const direct: SenderDeliveryPattern = { ...first, senderEmail: "ana@customer.example", replyTo: null };
      const directMail = (urls: string[], patterns: SenderDeliveryPattern[], overrides: Partial<TrustInput> = {}) => delivery(urls, patterns, {
        sender: "ana@customer.example",
        trust: { ...verified, fromDomain: "customer.example", replyTo: null },
        ...overrides,
      });
      expect(changed(directMail(["https://new.example"], [direct]))?.detail)
        .toBe("Links to 1 site you haven't confirmed for ana@customer.example: new.example");
      const now = new Date("2026-11-24T12:00:00Z");
      const expiredDirect = { ...direct, confirmedAt: new Date(now.getTime() - (DELIVERY_TRUST_DAYS + 1) * 86_400_000).toISOString() };
      expect(changed(directMail(["https://a.example"], [expiredDirect], { now }))?.detail)
        .toBe("You last confirmed ana@customer.example more than a year ago");
    });
  });

  it("does not recognize another person at the same organization or an unconfirmed service", () => {
    const other = deliveryInput({ trust: { ...verified, fromDomain: "signing.example", replyTo: "bob@customer.example" } });
    expect(warnings(other).map((finding) => finding.title)).toContain("Replies go elsewhere");
    expect(trustReport(other).rows.some((finding) => finding.key === "delivery-confirmed")).toBe(false);
    for (const familiarity of [null, { ...stranger, receivedBefore: true, knownDomains: [], deliveryPatterns: [] }]) {
      expect(warnings(deliveryInput({ familiarity })).map((finding) => finding.title)).toContain("Replies go elsewhere");
    }
  });

  it("answers a borrowed name only for the confirmed message or the same authenticated delivery", () => {
    const borrowed = (overrides: Partial<TrustInput> = {}) => deliveryInput({
      sender: "Ana Ortiz <requests@signing.example>",
      familiarity: { ...stranger, knownDomains: [], nameMatches: ["ana@customer.example"], deliveryPatterns: [confirmedPattern] },
      ...overrides,
    });
    const named = (value: TrustInput) => warnings(value).some((finding) => finding.key === "impersonation");
    expect(named(borrowed())).toBe(false);
    expect(named(borrowed({ messageId: "confirmed-request", familiarity: { ...stranger, knownDomains: [], nameMatches: ["ana@customer.example"], deliveryPatterns: [{ ...confirmedPattern, authenticated: false }] } }))).toBe(false);

    // A structurally different delivery: no Reply-To, one link origin.
    const newsletter = { ...confirmedPattern, senderEmail: "hello@studio.example", replyTo: null, linkOrigins: ["https://studio.example"] };
    const plain = (overrides: Partial<TrustInput> = {}) => input({
      messageId: "later", sender: "Jane Rivera <hello@studio.example>",
      trust: { ...verified, fromDomain: "studio.example" },
      links: analyzeLinks('<table><tr><td><a href="https://studio.example/news">Read</a></td></tr></table>'),
      familiarity: { ...stranger, nameMatches: ["jane@partner.example"], deliveryPatterns: [newsletter] },
      ...overrides,
    });
    expect(named(plain())).toBe(false);
    expect(trustReport(plain()).summary).toBeNull();

    for (const value of [
      plain({ familiarity: { ...stranger, nameMatches: ["jane@partner.example"], deliveryPatterns: [] } }),
      plain({ familiarity: { ...stranger, nameMatches: ["jane@partner.example"], deliveryPatterns: [{ ...newsletter, authenticated: false }] } }),
      plain({ trust: { ...verified, fromDomain: "studio.example", authentication: { ...verified.authentication!, dmarc: "fail" } } }),
      plain({ sender: "Jane Rivera <hi@studio.example>" }),
      plain({ links: analyzeLinks('<a href="https://other.example/pay">Read</a>') }),
    ]) {
      expect(named(value)).toBe(true);
    }
  });

  it("requires DMARC on both the confirmed request and the current message and preserves every other warning", () => {
    for (const dmarc of ["fail", "none", null]) {
      const value = deliveryInput({ trust: { ...verified, fromDomain: "signing.example", replyTo: confirmedPattern.replyTo, authentication: { ...verified.authentication!, dmarc } } });
      expect(warnings(value).map((finding) => finding.title)).toContain("Replies go elsewhere");
      expect(trustReport(value).rows.some((finding) => finding.key === "delivery-confirmed")).toBe(false);
    }
    expect(warnings(deliveryInput({ familiarity: { ...stranger, knownDomains: [], deliveryPatterns: [{ ...confirmedPattern, authenticated: false }] } })).map((finding) => finding.title)).toContain("Replies go elsewhere");
    for (const value of [
      deliveryInput({ subject: "COMPLETE REVlEW" }),
      deliveryInput({ attachments: [attachment("installer.exe")] }),
      deliveryInput({ links: analyzeLinks('<a href="https://secure.signing.example/sign">bank.example</a><a href="https://help.signing.example/faq">Help</a>') }),
      deliveryInput({ sender: "ana@customer.example <requests@signing.example>" }),
    ]) {
      expect(trustReport(value).summary).toBe("careful");
      expect(warnings(value).length).toBeGreaterThan(0);
    }
  });

  it("never reuses a pattern when distinct link analysis reaches its limit", () => {
    for (const count of [499, 500, 501]) {
      const links = analyzeLinks(Array.from({ length: count }, (_, index) => `<a href="https://secure.signing.example/${index}">Review</a>`).join(""));
      const value = deliveryInput({ links, familiarity: { ...stranger, knownDomains: [], deliveryPatterns: [{ ...confirmedPattern, linkOrigins: ["https://secure.signing.example"] }] } });
      expect(trustReport(value).feedback !== undefined).toBe(count < 500);
      expect(warnings(value).some((finding) => finding.kind === "replyTo")).toBe(count >= 500);
    }
  });

  it("calls someone the user writes to a known sender, and says how often and since when", () => {
    const report = trustReport(input({ familiarity: { ...stranger, sentCount: 12, firstSentAt: "2024-03-05T10:00:00Z" } }));
    expect(report.summary).toBe("known");
    expect(report.rows).toMatchObject([{ tone: "verified", kind: "history", title: "You've written to Jane 12 times", detail: "Since Mar 2024" }]);
    expect(report.details.map((finding) => finding.kind)).toEqual(["authentication"]);
    expect(titles(input({ familiarity: { ...stranger, sentCount: 1, firstSentAt: "2024-03-05T10:00:00Z" } }))).toEqual(["You've written to Jane once"]);
    expect(titles(input({ familiarity: { ...stranger, contactName: "Jane R." } }))).toEqual(["Saved in your contacts"]);
  });

  it("needs a DMARC pass before calling anyone known", () => {
    const familiar = { ...stranger, sentCount: 3 };
    expect(trustReport(input({ familiarity: familiar, trust: { ...verified, authentication: null } })).summary).toBeNull();
    expect(trustReport(input({ familiarity: familiar, trust: null })).summary).toBeNull();
    const partly = { spf: null, dkim: "pass", dmarc: null, dkimDomains: ["mailer.example"], spfDomains: [], dkimAligned: false };
    expect(trustReport(input({ familiarity: familiar, trust: { ...verified, authentication: partly } })).summary).toBeNull();
  });

  it("calls someone the user writes to known when DKIM passes aligned but no DMARC policy exists", () => {
    const relayed = { spf: null, dkim: "pass", dmarc: null, dkimDomains: ["partner.example"], spfDomains: [], dkimAligned: true };
    const report = trustReport(input({ familiarity: { ...stranger, sentCount: 22 }, trust: { ...verified, authentication: relayed } }));
    expect(report.summary).toBe("known");
    expect(report.details[0]).toMatchObject({ tone: "verified", title: "Sender verified" });
  });

  it("notes a first email from any new sender, bulk included, and says nothing when the history cannot be read", () => {
    expect(trustReport(input()).rows).toMatchObject([{ tone: "info", title: "First email from this address", detail: "jane@partner.example" }]);
    expect(trustReport(input()).summary).toBeNull();
    expect(titles(input({ familiarity: { ...stranger, receivedBefore: true, firstReceivedAt: "2026-01-01T00:00:00Z" } }))).toEqual(["Sender verified"]);
    expect(titles(input({ familiarity: null }))).toEqual(["Sender verified"]);
  });

  it("notes a new sender bulk mail too, with how long ago its first email arrived", () => {
    expect(trustReport(input({ bulk: true })).rows).toMatchObject([{ tone: "info", title: "First email from this address" }]);
    const recent = trustReport(input({ familiarity: { ...stranger, receivedBefore: true, firstReceivedAt: "2026-11-21T12:00:00Z" } }));
    expect(recent.rows).toMatchObject([{ tone: "info", kind: "history", title: "New sender", detail: "First email 3 days ago" }]);
    expect(recent.summary).toBeNull();
  });

  it("stays new until the new-sender window, and not at it or after", () => {
    const at = (days: number) => new Date(Date.parse("2026-11-24T12:00:00Z") - days * 86_400_000).toISOString();
    const state = (days: number) => titles(input({ bulk: true, familiarity: { ...stranger, receivedBefore: true, firstReceivedAt: at(days) } }));
    expect(state(NEW_SENDER_DAYS - 0.1)).toContain("New sender");
    expect(state(NEW_SENDER_DAYS)).not.toContain("New sender");
    expect(state(NEW_SENDER_DAYS * 2)).not.toContain("New sender");
  });

  describe("a name that doesn't match the address it was sent from", () => {
    const link = (url: string) => analyzeLinks(`<p><a href="${url}">Open</a></p>`);
    const unsafe = (overrides: Partial<TrustInput>) => input({ trust: { ...verified, fromDomain: "mailer.example" }, ...overrides });
    const nameLinks = (value: TrustInput) => trustReport(value).rows.filter((finding) => finding.key === "name-sender");
    const fixtureA = (overrides: Partial<TrustInput> = {}) => unsafe({
      sender: "SendGrid <noreply@mailer.example>",
      bulk: true,
      links: link("http://url1106.mailer.example/ls/click?upn=abc"),
      ...overrides,
    });

    it("flags a bulk first-time sender whose name is nowhere in its address", () => {
      const report = trustReport(fixtureA());
      expect(report.summary).toBe("careful");
      expect(nameLinks(fixtureA())).toMatchObject([{
        tone: "warning", kind: "impersonation", strong: true, title: "Name doesn't match the sender",
        detail: "“SendGrid” · sent from mailer.example",
      }]);
      expect(report.rows.some((finding) => finding.kind === "history" && finding.title === "First email from this address")).toBe(true);
    });

    it("flags a non-bulk first-time message with a multi-word name and a third-party link", () => {
      const value = input({
        sender: "\"Northwind Payroll Team\" <alerts@secure-docs-portal.net>",
        trust: { ...verified, fromDomain: "secure-docs-portal.net" },
        links: link("https://files.sharehost.example/d/1"),
      });
      expect(nameLinks(value)).toMatchObject([{ detail: "“Northwind Payroll Team” · sent from secure-docs-portal.net, links open sharehost.example" }]);
      expect(trustReport(value).summary).toBe("careful");
    });

    it("caps the sites listed", () => {
      const html = ["a", "b", "c", "d", "e"].map((name) => `<a href="https://${name}.example/">x</a>`).join("");
      expect(nameLinks(fixtureA({ links: analyzeLinks(html) }))[0]?.detail).toBe("“SendGrid” · sent from mailer.example, links open a.example, b.example, c.example (and 2 more)");
    });

    it("stays quiet when the name relates to the address or any link host", () => {
      const quiet = (sender: string, url: string, fromDomain: string) =>
        nameLinks(input({ sender, trust: { ...verified, fromDomain }, links: link(url) }));
      expect(quiet("GitHub <noreply@github.com>", "https://github.com/notifications", "github.com")).toEqual([]);
      expect(quiet("\"Jane Doe\" <jane@acme.example>", "https://acme.example/inbox", "acme.example")).toEqual([]);
      expect(quiet("\"Morning Digest\" <crew@digest.example>", "https://click.digest.example/x", "digest.example")).toEqual([]);
      // The name matches the From domain even when every link goes elsewhere.
      expect(quiet("Acme <news@acme.example>", "https://click.tracker.example/c/1", "acme.example")).toEqual([]);
      // Hyphens and spacing don't hide a match: the whole name contains a domain label.
      expect(quiet("Acme Corp <hello@acmecorp.example>", "https://other.example/", "acmecorp.example")).toEqual([]);
      // A diacritic folds away.
      expect(quiet("Café Münch <hi@cafemunch.example>", "https://cafemunch.example/", "cafemunch.example")).toEqual([]);
    });

    it("warns when the name matches only a link host, not the address", () => {
      const platformer = input({ sender: "Platformer <news@substack.example>", trust: { ...verified, fromDomain: "substack.example" }, links: link("https://platformer.example/p/1") });
      expect(nameLinks(platformer)).toMatchObject([{ detail: "“Platformer” · sent from substack.example, links open platformer.example" }]);
      const local = input({ sender: "Platformer <platformer@substack.example>", trust: { ...verified, fromDomain: "substack.example" }, links: link("https://platformer.example/p/1") });
      expect(nameLinks(local)).toEqual([]);
      const footer = fixtureA({ links: analyzeLinks('<a href="http://url1106.mailer.example/ls/click?upn=abc">Confirm</a><a href="https://sendgrid.example/unsub">Unsubscribe</a>') });
      expect(nameLinks(footer)).toMatchObject([{ detail: "“SendGrid” · sent from mailer.example, links open sendgrid.example" }]);
    });

    it("stays quiet for an established, acquainted, or confirmed sender", () => {
      expect(nameLinks(fixtureA({ familiarity: { ...stranger, receivedBefore: true, firstReceivedAt: "2026-11-10T12:00:00Z" } }))).toEqual([]);
      expect(nameLinks(fixtureA({ familiarity: { ...stranger, sentCount: 2 } }))).toEqual([]);
      expect(nameLinks(fixtureA({ familiarity: { ...stranger, contactName: "SendGrid" } }))).toEqual([]);
      expect(nameLinks(fixtureA({ familiarity: null }))).toEqual([]);
      const pattern: SenderDeliveryPattern = { ...confirmedPattern, senderEmail: "noreply@mailer.example", replyTo: null, linkOrigins: ["http://url1106.mailer.example"] };
      const confirmed = fixtureA({ messageId: "m1", familiarity: { ...stranger, deliveryPatterns: [pattern] } });
      expect(nameLinks(confirmed)).toEqual([]);
      expect(nameLinks({ ...confirmed, messageId: pattern.sourceMessageId })).toEqual([]);
    });

    it("skips names with nothing to compare and messages with no links", () => {
      expect(nameLinks(fixtureA({ sender: "山田太郎 <noreply@mailer.example>" }))).toEqual([]);
      expect(nameLinks(fixtureA({ sender: "J R <noreply@mailer.example>" }))).toEqual([]);
      expect(nameLinks(fixtureA({ sender: "Support Team <noreply@mailer.example>" }))).toEqual([]);
      expect(nameLinks(fixtureA({ sender: "<noreply@mailer.example>" }))).toEqual([]);
      expect(nameLinks(fixtureA({ links: analyzeLinks("<p>No links</p>") }))).toEqual([]);
    });
  });

  it("warns when a display name the user knows arrives from a new address", () => {
    const value = input({ sender: "Jane Rivera <jane.rivera.office@freemail.example>", familiarity: { ...stranger, nameMatches: ["jane@partner.example", "j.rivera@partner.example"] } });
    const report = trustReport(value);
    expect(report.summary).toBe("careful");
    expect(report.rows[0]).toMatchObject({
      tone: "warning", kind: "impersonation", title: "Familiar name, different email address",
      detail: "Jane Rivera · Sending address: jane.rivera.office@freemail.example · Previously seen: jane@partner.example and 1 more",
      addressComparison: { name: "Jane Rivera", sending: "jane.rivera.office@freemail.example", previous: ["jane@partner.example", "j.rivera@partner.example"] },
    });
    // Someone the user writes to at this address is the person, not an impostor.
    expect(warnings({ ...value, familiarity: { ...stranger, sentCount: 1, nameMatches: ["jane@partner.example"] } })).toEqual([]);
  });

  it("warns when the subject writes words with look-alike letters, naming each trick once", () => {
    const report = trustReport(input({ subject: "Payouts Paused - COMPLETE REVlEW TO REClEVE PAYOUTS" }));
    expect(report.summary).toBe("careful");
    expect(report.rows[0]).toMatchObject({
      tone: "warning", kind: "subject", title: "Subject uses look-alike letters",
      detail: "“REVlEW” and “REClEVE” use a lowercase l in place of I",
    });
    expect(warnings(input({ subject: "Your pаypal ACC0UNT is on hold" }))[0]).toMatchObject({
      detail: "“pаypal” uses a Cyrillic letter in place of a Latin one; “ACC0UNT” uses the digit 0 in place of O",
    });
  });

  it("names a few disguised subject words and counts the rest", () => {
    // Distinct disguised words, each with a lowercase l where a capital I belongs.
    const disguised = (count: number) => Array.from({ length: count }, (_, index) => `${String.fromCharCode(65 + index)}BlC`);
    const detail = (count: number) => warnings(input({ subject: `VERIFY ACCOUNT ${disguised(count).join(" ")} NOW` }))[0]?.detail;
    const listed = disguised(TRUST_SUBJECT_WORD_LIMIT);
    expect(detail(TRUST_SUBJECT_WORD_LIMIT - 1)).not.toContain("more");
    expect(detail(TRUST_SUBJECT_WORD_LIMIT)).not.toContain("more");
    for (const word of listed) expect(detail(TRUST_SUBJECT_WORD_LIMIT + 2)).toContain(`“${word}”`);
    expect(detail(TRUST_SUBJECT_WORD_LIMIT + 1)).toMatch(/\(and 1 more\)$/);
    expect(detail(TRUST_SUBJECT_WORD_LIMIT + 2)).toMatch(/\(and 2 more\)$/);
    expect(detail(TRUST_SUBJECT_WORD_LIMIT + 1)).not.toContain(`“${disguised(TRUST_SUBJECT_WORD_LIMIT + 1).at(-1)}”`);
  });

  it("says nothing about ordinary subjects, even from someone the user writes to", () => {
    for (const subject of ["Q3 OKRs and the iPhone launch", "Re: COVID-19 update", "Москва: встреча в среду", "", "Fwd: MP3s from Win10Pro"]) {
      expect(warnings(input({ subject })), subject).toEqual([]);
    }
    expect(warnings(input({ subject: "PLEASE REVlEW", familiarity: { ...stranger, sentCount: 4 } }))).toHaveLength(1);
  });

  it("warns when a display name spells out another organization's address or domain", () => {
    expect(warnings(input({ sender: '"support@bank.example" <help@other.example>' }))[0]).toMatchObject({ title: "Name shows support@bank.example", detail: "Sent from help@other.example" });
    expect(warnings(input({ sender: "Shop.net Orders <orders@mailer.example>" }))[0]).toMatchObject({ title: "Name shows Shop.net" });
    // The sender's own organization, under any suffix, and initials are not claims.
    expect(warnings(input({ sender: "Partner.com <news@partner.example>" }))).toEqual([]);
    expect(warnings(input({ sender: "support@partner.example <help@mail.partner.example>" }))).toEqual([]);
    expect(warnings(input({ sender: "J.R. Doe <jr@other.example>" }))).toEqual([]);
    expect(warnings(input({ sender: "Jo.Doe <jo@other.example>" }))).toEqual([]);
  });

  it("warns when the sender's domain imitates one the user corresponds with", () => {
    for (const domain of ["partn3r.example", "xn--prtner-3nf.example", "parnter.example", "partnerr.example", "exampl.co.uk"]) {
      const [warning] = warnings(input({ sender: `Jane <jane@${domain}>`, trust: { ...verified, fromDomain: domain } }));
      expect(warning, domain).toMatchObject({ kind: "lookalike" });
      expect(warning?.title, domain).toMatch(/^Address looks like (partner\.example|example\.co\.uk)$/);
    }
    const [punycode] = warnings(input({ sender: "Jane <jane@xn--prtner-3nf.example>" }));
    expect(punycode?.detail).toBe("Sent from pаrtner.example (xn--prtner-3nf.example)");
    // A subdomain of a known site, a different suffix, or a short name a letter away is not a look-alike.
    expect(warnings(input({ sender: "Jane <jane@mail.partner.example>" }))).toEqual([]);
    expect(warnings(input({ sender: "Jane <jane@partner.test>" }))).toEqual([]);
    expect(warnings(input({ sender: "Ann <ann@stdio.example>", familiarity: { ...stranger, knownDomains: ["stdo.example"] } }))).toEqual([]);
  });

  it("warns about an address that mixes alphabets even with no known site to compare", () => {
    const [warning] = warnings(input({ sender: "Shop <orders@xn--shp-ted.example>", familiarity: { ...stranger, knownDomains: [] } }));
    expect(warning).toMatchObject({ title: "Address uses look-alike letters", detail: "Sent from shоp.example (xn--shp-ted.example)" });
    // A name written wholly in another alphabet is just a name.
    expect(warnings(input({ sender: "Магазин <shop@xn--80aairftm.example>", familiarity: { ...stranger, knownDomains: [] } }))).toEqual([]);
  });

  it("warns once per link about addresses that hide where they go, so each can be shown", () => {
    const html = `
      <p><a href="https://partner.example@login.other.example/x">Sign in</a>
        <a href="https://partner.example@login.other.example/y">Again</a></p>
      <p><a href="https://partnr.example/pay">Pay now</a></p>
      <table><tr><td><a href="https://partner.example.secure.other.test/">Review</a></td></tr></table>
      <div><a href="http://198.51.100.7/">Download</a></div>
      <a href="https://studio.example/ok">Studio</a>`;
    const rows = warnings(input({ links: analyzeLinks(html) }));
    expect(rows.map((finding) => [finding.title, finding.detail])).toEqual([
      ["Link hides where it goes", "Shows partner.example, opens other.example"],
      ["Link looks like partner.example", "Opens partnr.example"],
      ["Link looks like partner.example", "Opens partner.example.secure.other.test (and 1 more)"],
    ]);
    expect(rows[0]?.link).toEqual({ href: "https://partner.example@login.other.example/x", text: "Sign in" });
    expect(warnings(input({ links: analyzeLinks('<a href="http://198.51.100.7/">Download</a>') }))[0]).toMatchObject({ title: "Link opens a numeric address", detail: "Opens 198.51.100.7" });
    expect(warnings(input({ links: analyzeLinks('<a href="https://xn--shp-ted.example/">Shop</a>'), familiarity: null }))[0]).toMatchObject({ title: "Link uses look-alike letters" });
  });

  it.each(redirectWrappers)("checks $name destinations for hidden addresses and look-alikes", ({ wrap }) => {
    for (const [target, title] of [
      ["https://partner.example@login.other.example/", "Link hides where it goes"],
      ["https://partnr.example/pay", "Link looks like partner.example"],
      ["http://198.51.100.7/", "Link opens a numeric address"],
      ["https://xn--shp-ted.example/", "Link uses look-alike letters"],
    ]) {
      if (target === undefined) throw new Error("expected redirect target");
      const href = wrap(target);
      const rows = warnings(input({ links: analyzeLinks(`<a href="${href}">Join meeting</a>`) }));
      expect(rows, target).toMatchObject([{ title, link: { href, text: "Join meeting" } }]);
    }
  });

  it("does not add a second warning to a link whose text already mismatches", () => {
    const rows = warnings(input({ links: analyzeLinks('<a href="http://198.51.100.7/">partner.example</a>') }));
    expect(rows.map((finding) => finding.kind)).toEqual(["mismatch"]);
  });

  it("warns about programs and disguised files from anyone, and other risky files only from strangers", () => {
    const files = [attachment("invoice.pdf.exe"), attachment("setup.exe"), attachment("budget.xlsm"), attachment("logo.png", { inline: true }), attachment("notes.txt")];
    expect(warnings(input({ attachments: files })).map((finding) => finding.title)).toEqual(["invoice.pdf.exe", "setup.exe", "budget.xlsm"]);
    expect(warnings(input({ attachments: files, familiarity: { ...stranger, sentCount: 4 } })).map((finding) => finding.title)).toEqual(["invoice.pdf.exe", "setup.exe"]);
    const many = Array.from({ length: TRUST_ATTACHMENT_LIMIT + 2 }, (_, index) => attachment(`tool${index}.exe`));
    expect(warnings(input({ attachments: many }))).toHaveLength(TRUST_ATTACHMENT_LIMIT);
  });

  it("marks borrowed names, look-alike domains, and risky files strong enough to head the message", () => {
    const strongKeys = (value: TrustInput) => warnings(value).filter((finding) => finding.strong).map((finding) => finding.kind);
    expect(strongKeys(input({ sender: "Jane Rivera <jr@freemail.example>", familiarity: { ...stranger, nameMatches: ["jane@partner.example"] } }))).toEqual(["impersonation"]);
    expect(strongKeys(input({ sender: '"billing@studio.example" <desk@other.example>' }))).toEqual(["impersonation"]);
    expect(strongKeys(input({ sender: "Jane <jane@partn3r.example>", trust: { ...verified, fromDomain: "partn3r.example" } }))).toEqual(["lookalike"]);
    expect(strongKeys(input({ links: analyzeLinks('<a href="https://partnr.example/pay">Pay</a>') }))).toEqual(["link"]);
    expect(strongKeys(input({ links: analyzeLinks('<a href="https://xn--shp-ted.example/">Shop</a>'), familiarity: null }))).toEqual(["link"]);
    expect(strongKeys(input({ attachments: [attachment("invoice.pdf.exe")] }))).toEqual(["attachment"]);
  });

  it("keeps weaker warnings off the message body", () => {
    const weak = warnings(input({
      subject: "COMPLETE REVlEW",
      trust: { ...verified, replyTo: "desk@elsewhere.example" },
      links: analyzeLinks('<a href="http://198.51.100.7/">partner.example</a><a href="https://partner.example@other.example/">Sign in</a>'),
    }));
    expect(weak.map((finding) => finding.kind)).toEqual(["subject", "replyTo", "mismatch", "link"]);
    expect(weak.some((finding) => finding.strong)).toBe(false);
    const failed = warnings(input({ trust: { ...verified, authentication: { ...verified.authentication!, dkim: "fail", dmarc: null, dkimAligned: false } } }));
    expect(failed).toMatchObject([{ kind: "authentication" }]);
    expect(failed[0]?.strong).toBeUndefined();
  });

  it("sums up a report for the reader header as its first warning and a count of the rest", () => {
    expect(trustHeadline(trustReport(input({ familiarity: { ...stranger, sentCount: 3 } })))).toBeNull();
    expect(trustHeadline(trustReport(input({ attachments: [attachment("setup.exe")] })))).toBe("setup.exe");
    expect(trustHeadline(trustReport(input({ subject: "COMPLETE REVlEW", attachments: [attachment("setup.exe"), attachment("tool.exe")] }))))
      .toBe("Subject uses look-alike letters · 2 more");
  });

  it("keeps a Reply-To at a domain the user writes to out of the warnings", () => {
    const familiar = trustReport(input({ trust: { ...verified, replyTo: "desk@studio.example" } }));
    expect(familiar.rows.some((finding) => finding.kind === "replyTo")).toBe(false);
    expect(familiar.details.find((finding) => finding.kind === "replyTo")).toMatchObject({ tone: "info", detail: "Reply-To is desk@studio.example, a domain you write to" });
    expect(warnings(input({ trust: { ...verified, replyTo: "desk@elsewhere.example" } }))[0]).toMatchObject({ kind: "replyTo" });
  });
});
