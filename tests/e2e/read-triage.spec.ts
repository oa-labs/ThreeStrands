import { expect, test } from "@playwright/test";
import { addGmailAccount, connectCalendar, signInWithGoogle } from "./googleOAuth";

const threadOptions = (page: import("@playwright/test").Page) => page.getByRole("listbox").getByRole("option");

test("confirms and forgets a legitimate new email from the sender warning", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("complementary", { name: "Conversation context" })).toBeVisible();
  await page.evaluate(async () => {
    const resources = performance.getEntriesByType("resource");
    const reactPath = resources.find((entry) => new URL(entry.name).pathname.endsWith("/react.js"))!.name;
    const domPath = resources.find((entry) => new URL(entry.name).pathname.endsWith("/react-dom_client.js"))!.name;
    const cardPath = "/src/MessageCard.tsx";
    const senderPath = "/src/SenderSections.tsx";
    const clientPath = "/src/data/client.ts";
    const [{ default: React }, { default: ReactDOM }, { MessageCard }, { TrustSection }, { mailClient }] = await Promise.all([
      import(reactPath), import(domPath), import(cardPath), import(senderPath), import(clientPath),
    ]);
    const fixture = document.createElement("div");
    fixture.id = "sender-feedback-fixture";
    document.body.prepend(fixture);
    const message = {
      id: "new-message", threadId: "sender-feedback-thread", sender: "Ari Lane <sender@service.example>",
      recipients: [], attachments: [], bodyHtml: "", bodyText: "Please sign.", sentAt: new Date().toISOString(),
    };
    const earlier = {
      id: "earlier-confirmation", senderEmail: "sender@service.example", replyTo: null, linkOrigins: [],
      authenticated: true, sourceMessageId: "earlier-message", confirmedAt: new Date().toISOString(),
    };
    let patterns = [earlier];
    mailClient.messageTrust = async () => ({ fromDomain: "service.example", authentication: null, replyTo: null });
    mailClient.senderFamiliarity = async () => ({
      sentCount: 0, firstSentAt: null, receivedBefore: true, firstReceivedAt: null, contactName: null,
      nameMatches: ["ari@studio.example"], knownDomains: [], deliveryPatterns: patterns,
    });
    mailClient.confirmSenderDelivery = async () => {
      patterns = [earlier, { ...earlier, id: "new-confirmation", sourceMessageId: message.id, authenticated: false }];
    };
    mailClient.forgetSenderDelivery = async (id: string) => { patterns = patterns.filter((pattern) => pattern.id !== id); };
    const feedback = { message, subject: "Please sign", bulk: false };
    const noop = () => {};
    ReactDOM.createRoot(fixture).render(React.createElement(React.Fragment, null,
      React.createElement(MessageCard, {
        ...feedback, index: 0, isLatest: true, isExpanded: true, isActive: true, accounts: [], loadRemoteImages: false,
        theme: "light", fontScale: 1, fontFamily: "system", onActivate: noop, onToggle: noop, onRegisterNode: noop,
        onImageClick: noop, onNotice: noop, onMarkSpam: noop,
      }),
      React.createElement(TrustSection, feedback),
    ));
  });
  const fixture = page.locator("#sender-feedback-fixture");
  const banner = fixture.getByRole("note", { name: "Be careful" });
  const confirm = banner.getByRole("button", { name: "Confirm This Email" });
  await expect(confirm).toBeVisible();
  // Both centers come from one layout snapshot. The buttons are fixed-height
  // and centered in the same flex line, so they share a center in every
  // frame; two separate boundingBox() calls instead straddled a ~1px shift of
  // the whole banner while the page settled around the fixture.
  const centerGap = () => banner.evaluate((bannerEl) => {
    const center = (label: string) => {
      const button = [...bannerEl.querySelectorAll("button")].find((candidate) => candidate.textContent?.includes(label));
      if (!button) throw new Error(`No ${label} button in the sender warning`);
      const rect = button.getBoundingClientRect();
      return rect.top + rect.height / 2;
    };
    return center("Confirm This Email") - center("Mark Spam");
  });
  expect(await centerGap()).toBeCloseTo(0, 2);

  await confirm.click();
  await expect(banner).toHaveCount(0);
  const forget = fixture.getByRole("button", { name: "Forget Confirmation" });
  await expect(forget).toHaveCSS("border-top-style", "solid");
  await expect(forget).toHaveCSS("border-top-width", "1px");
  await forget.click();
  await expect(confirm).toBeVisible();
});

test("wraps Sender checks descriptions in a narrow sidebar", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("complementary", { name: "Conversation context" })).toBeVisible();
  await page.evaluate(async () => {
    const resources = performance.getEntriesByType("resource");
    const reactPath = resources.find((entry) => new URL(entry.name).pathname.endsWith("/react.js"))!.name;
    const domPath = resources.find((entry) => new URL(entry.name).pathname.endsWith("/react-dom_client.js"))!.name;
    const senderPath = "/src/SenderSections.tsx";
    const clientPath = "/src/data/client.ts";
    const [{ default: React }, { default: ReactDOM }, { TrustSection }, { mailClient }] = await Promise.all([
      import(reactPath), import(domPath), import(senderPath), import(clientPath),
    ]);
    const panel = document.createElement("aside");
    panel.id = "sender-checks-layout-fixture";
    panel.className = "context-panel";
    Object.assign(panel.style, { position: "fixed", top: "0", left: "0", bottom: "0", width: "260px" });
    document.body.append(panel);
    mailClient.messageTrust = async () => ({
      fromDomain: "bulletin.example", replyTo: null,
      authentication: { dkim: "neutral", dmarc: null, spf: null, dkimDomains: [], spfDomains: [], dkimAligned: false },
    });
    mailClient.senderFamiliarity = async () => null;
    const message = {
      id: "bulletin-message", threadId: "bulletin-thread", sender: "Studio Bulletin <news@bulletin.example>",
      recipients: [], attachments: [], unread: false, sentAt: new Date().toISOString(),
      bodyHtml: '<a href="https://bulletin.example">Read more</a><img src="https://bulletin.example/pixel" width="1" height="1">',
      bodyText: "Read more",
    };
    ReactDOM.createRoot(panel).render(React.createElement(TrustSection, { message, subject: "Studio Bulletin", bulk: true }));
  });

  const checks = page.locator("#sender-checks-layout-fixture").getByRole("region", { name: "Sender checks" });
  const details = checks.getByRole("button", { name: /^Details/ });
  await details.press("Enter");
  await expect(details).toHaveAttribute("aria-expanded", "true");
  for (const description of [/couldn't verify a DKIM signature/, /if remote images load/]) {
    const detail = checks.getByText(description);
    await expect(detail).toBeVisible();
    const layout = await detail.evaluate((element) => {
      const range = document.createRange();
      range.selectNodeContents(element);
      const lines = new Set([...range.getClientRects()].map((rect) => rect.top)).size;
      return { lines, fits: element.scrollWidth <= element.clientWidth };
    });
    expect(layout.lines).toBeGreaterThan(1);
    expect(layout.fits).toBe(true);
  }
});

for (const count of [0, 1, 3]) {
  test(`aligns ${count === 0 ? "the Get Brief icon" : count === 1 ? "a brief paragraph" : `${count} brief bullets`}, wrapped text, and the section header with Find Times`, async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("complementary", { name: "Conversation context" })).toBeVisible();
    // Render the production components together, with a long brief that wraps
    // at the panel's normal width. No screenshot or visual judgement is needed.
    await page.evaluate(async (lineCount) => {
      const resources = performance.getEntriesByType("resource");
      const reactPath = resources.find((entry) => new URL(entry.name).pathname.endsWith("/react.js"))!.name;
      const domPath = resources.find((entry) => new URL(entry.name).pathname.endsWith("/react-dom_client.js"))!.name;
      const assistPath = "/src/ThreadAssist.tsx";
      const availabilityPath = "/src/RecipientSections.tsx";
      const clientPath = "/src/data/client.ts";
      const [{ default: React }, { default: ReactDOM }, { ThreadAssist }, { AvailabilitySection }, { mailClient }] = await Promise.all([
        import(reactPath), import(domPath), import(assistPath), import(availabilityPath), import(clientPath),
      ]);
      const { createElement, Fragment } = React;
      const { createRoot } = ReactDOM;
      const detail = await mailClient.getThread("welcome");
      detail.thread.summary = lineCount === 0 ? null : Array.from({ length: lineCount }, () => "Building Tours is on Tuesday, October 27, from 1–3pm Eastern, organized by Taylor Collins with you and Bethany Simon as guests.").join("\n");
      const preferences = { timeZone: "America/New_York", workingWindows: [], defaultDurationMinutes: 30, slotIncrementMinutes: 30, driveTimeBufferMinutes: 0 };
      const noop = () => {};
      const panel = document.createElement("aside");
      panel.id = "brief-layout-fixture";
      panel.className = "context-panel";
      Object.assign(panel.style, { position: "fixed", top: "0", left: "0", bottom: "0", width: lineCount === 0 ? "260px" : "360px" });
      document.body.append(panel);
      createRoot(panel).render(createElement("div", { className: "context-ai-row" }, createElement(Fragment, null,
        createElement(AvailabilitySection, { preferences, ai: lineCount === 0, compact: true, draft: { sourceId: null, subject: "Invitation", body: "" }, onInsertTimes: noop, onOpenCalendarSettings: noop }),
        lineCount === 0 ? createElement("div", { className: "context-ai-launcher" }, createElement("button", { className: "btn btn-sm" }, "Delegate Work…")) : null,
        createElement(ThreadAssist, { detail, providerChosen: true,
          summary: { enabled: true, available: true, pending: false },
          suggestions: { enabled: false, available: false, requested: false, proposals: [], hiddenCount: 0, onDiscard: noop, onReview: noop },
          scheduling: { preferences, calendarConnected: true, onAddToCalendar: noop, onReplyWithTimes: noop, onConfirmTime: noop, onOpenCalendarSettings: noop },
          loading: false, error: null, providerName: null, onRun: noop, onOpenSettings: noop }),
      )));
    }, count);
    const fixture = page.locator("#brief-layout-fixture");
    await expect(fixture.locator(".thread-assist-summary li")).toHaveCount(count <= 1 ? 0 : count);
    await expect(fixture.locator("p.thread-assist-summary")).toHaveCount(count === 1 ? 1 : 0);
    for (const scale of [1, 1.4]) {
      await page.evaluate((value) => document.documentElement.style.setProperty("--font-scale", String(value)), scale);
      if (count === 0) {
        const times = fixture.getByRole("button", { name: "Find Times", exact: true });
        const brief = fixture.getByRole("button", { name: "Get Brief", exact: true });
        const timesBox = (await times.boundingBox())!;
        const briefBox = (await brief.boundingBox())!;
        const timesIcon = (await times.locator("svg").boundingBox())!;
        const briefIcon = (await brief.locator("svg").boundingBox())!;
        expect(briefBox.y).toBeGreaterThan(timesBox.y);
        expect(briefBox.x).toBeCloseTo(timesBox.x, 1);
        expect(briefIcon.x).toBeCloseTo(timesIcon.x, 1);
        expect(briefIcon.width).toBe(timesIcon.width);
        expect(briefIcon.height).toBe(timesIcon.height);
        continue;
      }
      const layout = await fixture.evaluate((panel) => {
        const chevron = panel.querySelector(".context-section-toggle svg")!.getBoundingClientRect();
        const heading = panel.querySelector(".context-section-toggle > span:last-child")!.getBoundingClientRect();
        const button = panel.querySelector(".compose-availability button")!.getBoundingClientRect();
        const rows = [...panel.querySelectorAll(".thread-assist-summary li, p.thread-assist-summary")].map((row) => {
          const marker = row.querySelector("svg")?.getBoundingClientRect();
          const text = row.tagName === "P" ? row : row.lastElementChild!;
          const range = document.createRange();
          range.selectNodeContents(text);
          return { markerX: marker?.x ?? null, textX: range.getClientRects()[0].x, lines: [...range.getClientRects()].map((rect) => rect.x) };
        });
        return { chevronX: chevron.x, headingX: heading.x, buttonX: button.x, rows };
      });
      for (const row of layout.rows) {
        if (row.markerX !== null) {
          expect(row.markerX).toBeCloseTo(layout.chevronX, 0);
          expect(row.markerX).toBeCloseTo(layout.buttonX, 0);
        }
        expect(row.textX).toBeCloseTo(layout.headingX, 0);
        expect(row.lines.length).toBeGreaterThan(1);
        for (const left of row.lines) expect(left).toBeCloseTo(row.textX, 0);
      }
    }
  });
}

test("keeps brief refresh status and cancellation inside a narrow panel at larger text sizes", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("complementary", { name: "Conversation context" })).toBeVisible();
  await page.evaluate(async () => {
    const resources = performance.getEntriesByType("resource");
    const reactPath = resources.find((entry) => new URL(entry.name).pathname.endsWith("/react.js"))!.name;
    const domPath = resources.find((entry) => new URL(entry.name).pathname.endsWith("/react-dom_client.js"))!.name;
    const assistPath = "/src/ThreadAssist.tsx";
    const clientPath = "/src/data/client.ts";
    const requestsPath = "/src/aiRequests.ts";
    const mocksPath = "/node_modules/@tauri-apps/api/mocks.js";
    const [{ default: React }, { default: ReactDOM }, { ThreadAssist }, { mailClient }, { invokeAi }, { mockIPC }] = await Promise.all([
      import(reactPath), import(domPath), import(assistPath), import(clientPath), import(requestsPath), import(mocksPath),
    ]);
    const detail = await mailClient.getThread("welcome");
    detail.thread.id = "refresh-layout-thread";
    detail.thread.summary = "- Your review is needed before the consent request.\n- Earlier: The proposed terms are still under discussion.";
    detail.thread.summaryRevision = "2026-10-01T10:00:00Z";
    detail.thread.lastMessageAt = "2026-10-02T10:00:00Z";
    let finish!: () => void;
    mockIPC((command: string) => {
      if (command === "ai_brief_thread") return new Promise<void>((resolve) => { finish = resolve; });
      if (command === "cancel_ai_request") finish();
      return null;
    });
    void invokeAi("ai_brief_thread", {}, detail.thread.id);
    const panel = document.createElement("aside");
    panel.id = "brief-refresh-fixture";
    panel.className = "context-panel";
    Object.assign(panel.style, { position: "fixed", top: "0", left: "0", bottom: "0", width: "260px" });
    document.body.append(panel);
    const noop = () => {};
    ReactDOM.createRoot(panel).render(React.createElement(ThreadAssist, {
      detail, providerChosen: true,
      summary: { enabled: true, available: true, pending: true },
      suggestions: { enabled: false, available: false, requested: false, proposals: [], hiddenCount: 0, onDiscard: noop, onReview: noop },
      scheduling: { preferences: {}, calendarConnected: false, onAddToCalendar: noop, onReplyWithTimes: noop, onConfirmTime: noop, onOpenCalendarSettings: noop },
      loading: true, error: null, onRun: noop, onOpenSettings: noop,
    }));
  });
  const fixture = page.locator("#brief-refresh-fixture");
  await expect(fixture.getByRole("status")).toHaveText("Updating brief…");
  await expect(fixture.getByText("Your review is needed before the consent request.")).toBeVisible();
  await expect(fixture.getByText("The proposed terms are still under discussion.")).toBeHidden();
  await expect(fixture.getByText("New messages since this brief.")).toHaveCount(0);
  for (const width of [260, 360]) {
    for (const scale of [1, 1.4]) {
      await fixture.evaluate((panel, values) => {
        panel.style.width = `${values.width}px`;
        document.documentElement.style.setProperty("--font-scale", String(values.scale));
      }, { width, scale });
      const geometry = await fixture.locator("header").evaluate((header) => {
        const progress = header.querySelector<HTMLElement>(".thread-assist-progress")!;
        const label = header.querySelector("h3")!.getBoundingClientRect();
        const status = progress.querySelector('[role="status"]')!.getBoundingClientRect();
        const cancel = progress.querySelector("button")!.getBoundingClientRect();
        return { left: header.getBoundingClientRect().left, right: header.getBoundingClientRect().right,
          labelRight: label.right, statusLeft: status.left, cancelLeft: cancel.left, cancelRight: cancel.right,
          width: progress.clientWidth, scroll: progress.scrollWidth };
      });
      expect(geometry.statusLeft).toBeGreaterThanOrEqual(geometry.labelRight);
      expect(geometry.cancelLeft).toBeGreaterThanOrEqual(geometry.left);
      expect(geometry.cancelRight).toBeLessThanOrEqual(geometry.right);
      expect(geometry.scroll).toBeLessThanOrEqual(geometry.width + 1);
    }
  }
  await fixture.getByRole("button", { name: "Brief", exact: true }).click();
  await expect(fixture.getByRole("button", { name: "Cancel", exact: true })).toBeVisible();
  await fixture.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(fixture.getByRole("button", { name: "Cancel", exact: true })).toHaveCount(0);
});

test("keeps a long suggested task inside the right panel", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("complementary", { name: "Conversation context" })).toBeVisible();

  const layout = await page.evaluate(() => {
    const panel = document.querySelector<HTMLElement>(".context-panel");
    if (!panel) throw new Error("Missing context panel");
    const section = document.createElement("section");
    section.className = "context-section thread-assist";
    section.innerHTML = `<div class="thread-assist-suggestions"><h4>Suggested</h4><div class="action-proposals"><article class="action-proposal-card"><strong>Review shared Google Doc and reply with thoughts</strong><p>Link from Mark: https://docs.google.com/document/d/${"A".repeat(180)}/edit?usp=sharing</p></article></div></div>`;
    panel.append(section);
    const card = section.querySelector<HTMLElement>(".action-proposal-card")!;
    const panelRight = panel.getBoundingClientRect().right - parseFloat(getComputedStyle(panel).paddingRight);
    return { cardRight: card.getBoundingClientRect().right, panelRight, cardScrollWidth: card.scrollWidth, cardClientWidth: card.clientWidth };
  });

  expect(layout.cardRight).toBeLessThanOrEqual(layout.panelRight + 1);
  expect(layout.cardScrollWidth).toBeLessThanOrEqual(layout.cardClientWidth + 1);
});

test("gives the conversation shortcut key breathing room", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("complementary", { name: "Conversation context" })).toBeVisible();

  const padding = await page.evaluate(() => {
    const prompt = document.createElement("button");
    prompt.className = "thread-chat-prompt";
    prompt.innerHTML = "<span>Ask about this conversation…</span><kbd>q</kbd>";
    document.querySelector(".context-panel")!.append(prompt);
    const style = getComputedStyle(prompt.querySelector("kbd")!);
    return { top: parseFloat(style.paddingTop), right: parseFloat(style.paddingRight), bottom: parseFloat(style.paddingBottom), left: parseFloat(style.paddingLeft) };
  });

  expect(padding.top).toBeGreaterThanOrEqual(2);
  expect(padding.bottom).toBeGreaterThan(padding.top);
  expect(padding.left).toBeGreaterThanOrEqual(6);
  expect(padding.right).toBeGreaterThanOrEqual(6);
});

test("keeps meeting titles and recent email subjects on one line in the context panel", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("complementary", { name: "Conversation context" })).toBeVisible();

  const layout = await page.evaluate(() => {
    const panel = document.querySelector(".context-panel")!;
    // Markup as ContextSection and ContextRow render it: an icon row, a row with no glyph, and a row with a control.
    const header = (title: string) => `<header class="context-section-header"><h3><button class="context-section-toggle"><span class="context-row-glyph"><svg width="12" height="12"></svg></span><span>${title}</span></button></h3></header>`;
    const row = ({ icon = "", control = "", title, date, detail, extra = "" }: { icon?: string; control?: string; title: string; date: string; detail: string; extra?: string }) =>
      `<div class="context-row context-row-interactive${control ? " context-row-has-control" : ""} ${extra}">`
      + (control ? `<span class="context-row-glyph context-row-control">${control}</span>` : "")
      + `<button class="context-row-main">${control ? "" : `<span class="context-row-glyph context-row-icon">${icon}</span>`}`
      + `<span class="context-row-text"><span class="context-row-line"><strong class="context-row-title">${title}</strong><small class="context-row-date">${date}</small></span><small class="context-row-detail">${detail}</small></span></button></div>`;
    const meetings = document.createElement("section");
    meetings.className = "context-section context-collapsible context-meetings";
    meetings.innerHTML = header("Upcoming meetings") + "<div>" + row({ icon: '<svg width="14" height="14"></svg>', title: "Momentum Prep Call - EO Pittsburgh - Week 7 and 8 ".repeat(3), date: "Mon, Oct 5", detail: `<span class="context-meeting-details">with ${"Beth Goldstein ".repeat(8)}</span><span class="context-meeting-response"> · Going</span>`, extra: "context-meeting" }) + "</div>";
    const history = document.createElement("section");
    history.className = "context-section context-collapsible context-history";
    history.innerHTML = header("Recent emails") + '<div><p class="context-section-note"><span>Sep 28 – Oct 7</span></p>' + row({ title: "Invitation: Call with Jody and McKenzie on Tuesday ".repeat(3), date: "Sep 21", detail: "beth@example.com" }) + '<button class="context-section-disclosure"><span class="context-row-glyph"><svg width="12" height="12"></svg></span><span>Show 2 more emails</span></button></div>';
    const tasks = document.createElement("section");
    tasks.className = "context-section context-collapsible context-tasks";
    tasks.innerHTML = header("Tasks") + "<div>" + row({ control: '<input type="checkbox" class="context-task-checkbox">', title: "Email the sync errors", date: "Due Tomorrow", detail: "Re: Data quality" }) + "</div>";
    panel.append(meetings, history, tasks);
    const left = (element: Element) => element.getBoundingClientRect().left;
    const titles = [meetings, history].map((section) => {
      const title = section.querySelector(".context-row-title")!;
      const style = getComputedStyle(title);
      const meta = getComputedStyle(section.querySelector(".context-row-detail")!);
      const main = getComputedStyle(title.closest("button")!);
      return {
        whiteSpace: style.whiteSpace, textOverflow: style.textOverflow, scrollWidth: title.scrollWidth, clientWidth: title.clientWidth,
        font: `${style.fontFamily}|${style.fontSize}|${style.fontWeight}|${style.color}`,
        metaFont: `${meta.fontFamily}|${meta.fontSize}|${meta.color}`,
        rowBackground: main.backgroundColor, rowTextAlign: main.textAlign,
      };
    });
    const dates = [meetings, history, tasks].map((section) => {
      const rowBox = section.querySelector(".context-row")!.getBoundingClientRect();
      const title = section.querySelector(".context-row-title")!.getBoundingClientRect();
      const date = section.querySelector(".context-row-date")!.getBoundingClientRect();
      const rowStyle = getComputedStyle(section.querySelector(".context-row")!);
      return { titleTop: title.top, titleBottom: title.bottom, dateTop: date.top, dateBottom: date.bottom, dateRight: date.right, rowContentRight: rowBox.right - parseFloat(rowStyle.paddingRight) };
    });
    const edges = {
      labels: [meetings, history, tasks].map((section) => left(section.querySelector(".context-section-toggle > span:last-child")!)),
      rows: [meetings, history, tasks].map((section) => left(section.querySelector(".context-row-title")!)),
      note: left(history.querySelector(".context-section-note")!),
      disclosureText: left(history.querySelector(".context-section-disclosure > span:last-child")!),
    };
    const footer = history.querySelector(".context-section-disclosure")!;
    const footerBounds = footer.getBoundingClientRect();
    const historyBounds = history.getBoundingClientRect();
    const footerInsets = { left: footerBounds.left - historyBounds.left, right: historyBounds.right - footerBounds.right };
    const meta = meetings.querySelector<HTMLElement>(".context-row-detail")!;
    const response = meetings.querySelector<HTMLElement>(".context-meeting-response")!;
    return { titles, dates, edges, footerInsets, metaWhiteSpace: getComputedStyle(meta).whiteSpace, metaHeight: meta.clientHeight, responseHeight: response.clientHeight, responseRight: response.getBoundingClientRect().right, metaRight: meta.getBoundingClientRect().right };
  });

  for (const title of layout.titles) {
    expect(title.whiteSpace).toBe("nowrap");
    expect(title.textOverflow).toBe("ellipsis");
    expect(title.scrollWidth).toBeGreaterThan(title.clientWidth);
    expect(title.rowBackground).toBe("rgba(0, 0, 0, 0)");
    expect(title.rowTextAlign).toBe("left");
  }
  // Recent email rows use the same type as meeting rows, not browser button defaults.
  expect(layout.titles[1].font).toBe(layout.titles[0].font);
  expect(layout.titles[1].metaFont).toBe(layout.titles[0].metaFont);
  expect(layout.metaWhiteSpace).toBe("nowrap");
  expect(layout.metaHeight).toBeLessThanOrEqual(layout.responseHeight + 1);
  expect(layout.responseRight).toBeLessThanOrEqual(layout.metaRight + 1);

  // Section labels, row titles, notes, and disclosure text share the same left edge.
  const edge = layout.edges.labels[0];
  for (const value of [...layout.edges.labels, ...layout.edges.rows, layout.edges.note, layout.edges.disclosureText]) expect(Math.abs(value - edge)).toBeLessThanOrEqual(0.5);
  expect(layout.footerInsets.left).toBeCloseTo(0);
  expect(layout.footerInsets.right).toBeCloseTo(0);
  // The date always ends the title line, at the row's right edge.
  for (const date of layout.dates) {
    expect(date.dateTop).toBeGreaterThanOrEqual(date.titleTop - 1);
    expect(date.dateBottom).toBeLessThanOrEqual(date.titleBottom + 1);
    expect(Math.abs(date.dateRight - date.rowContentRight)).toBeLessThanOrEqual(0.5);
  }
});

test("keeps the sender contact card to three type sizes with details below the email address", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
  // The context panel no longer has a contact card; the reader shows it on hover.
  await expect(page.locator(".context-panel .context-contact-text")).toHaveCount(0);
  await page.locator(".message-sender-row .address").first().hover();
  const text = page.locator(".address-card .context-contact-text").first();
  await expect(text).toBeVisible();

  const sizes = await text.evaluate((element) => {
    element.insertAdjacentHTML("beforeend", '<p>Managing Director · Acme</p><p class="context-contact-activity">10 emails since Jun 2026 · You last wrote Sep 29</p><p>Phoenix, AZ</p>');
    const size = (node: Element) => parseFloat(getComputedStyle(node).fontSize);
    const activity = element.querySelector<HTMLElement>("p.context-contact-activity")!;
    return {
      name: size(element.querySelector(".context-contact-title")!),
      email: size(element.querySelector(".contact-sidebar-email-row a span")!),
      details: [...element.querySelectorAll("p")].map(size),
      activityLines: Math.round(activity.getBoundingClientRect().height / parseFloat(getComputedStyle(activity).lineHeight)),
    };
  });

  expect(new Set([sizes.name, sizes.email, ...sizes.details]).size).toBeLessThanOrEqual(3);
  expect(new Set(sizes.details).size).toBe(1);
  expect(sizes.details[0]).toBeLessThan(sizes.email);
  expect(sizes.email).toBeLessThan(sizes.name);
  // The card widens for a typical history line instead of wrapping it.
  expect(sizes.activityLines).toBe(1);
});

test("processes the inbox from the keyboard", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();

  await page.keyboard.press("s");
  await expect(page.getByRole("button", { name: "Unstar (s)" })).toBeVisible();

  await page.keyboard.press("j");
  await expect(page.getByRole("heading", { name: "Phase 1: read and triage" })).toBeVisible();

  await page.keyboard.press("e");
  await expect(page.getByRole("status")).toContainText("Conversation archived");
  await expect(page.getByRole("heading", { name: "2 conversations" })).toBeVisible();
  await expect(page.getByRole("listbox").getByRole("option", { selected: true })).toContainText("Your inbox stays local");
  await expect(page.getByRole("heading", { name: "Your inbox stays local" })).toBeVisible();

  await expect(page.getByRole("status")).toBeHidden({ timeout: 10_000 });
  await page.keyboard.press("Shift+E");
  await expect(page.getByRole("heading", { name: "Phase 1: read and triage" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();
  await expect(page.getByRole("listbox").getByRole("option", { selected: true })).toContainText("Phase 1: read and triage");
});

test("keeps a sender contact card open while moving to its copy button", async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: async () => undefined },
    });
  });
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();

  const address = page.locator(".message-sender-row .address").first();
  // The card renders at the top of the page, so find it there rather than inside the address.
  const popover = page.locator(".address-card");
  // Other people's addresses open the contact card, whose copy button names the action.
  const copy = popover.getByRole("button", { name: "Copy email address" });

  await address.hover();
  await expect(popover).toBeVisible();
  await expect(popover).toContainText("hello@threestrands.local");
  // Nothing covers or clips the card: its far corner is the card itself and it fits in the window.
  const onTop = await popover.evaluate((card) => {
    const box = card.getBoundingClientRect();
    const hit = document.elementFromPoint(box.right - 4, box.bottom - 4);
    return { covered: !card.contains(hit), right: box.right, width: window.innerWidth };
  });
  expect(onTop.covered).toBe(false);
  expect(onTop.right).toBeLessThanOrEqual(onTop.width);

  const addressBox = await address.boundingBox();
  const popoverBox = await popover.boundingBox();
  expect(addressBox).not.toBeNull();
  expect(popoverBox).not.toBeNull();
  if (!addressBox || !popoverBox) return;

  await page.mouse.move(popoverBox.x + 4, (addressBox.y + addressBox.height + popoverBox.y) / 2);
  await expect(popover).toBeVisible();
  await copy.hover();
  await copy.click();
  await expect(popover.getByRole("button", { name: "Copied email address" })).toBeVisible();
});

test("confirms unsubscribe with Cmd/Ctrl+U when the message advertises one-click support", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
  await expect(page.getByRole("button", { name: /^Unsubscribe \((⌘|Ctrl\+)U\)$/ })).toBeVisible();

  await page.keyboard.press("ControlOrMeta+u");
  const dialog = page.getByRole("dialog", { name: "Unsubscribe" });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText("threestrands.example");
  await expect(dialog).toContainText("one-click request");

  await dialog.getByRole("button", { name: "Send One-Click Request" }).click();
  await expect(page.getByRole("status")).toContainText("Unsubscribe request sent");
  await expect(dialog).not.toBeVisible();
});

test("searches and opens the command palette", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("textbox", { name: "Search Mail" })).toHaveCount(0);
  await expect(page.locator(".thread-header").getByRole("button", { name: "Filters" })).toBeVisible();
  await expect(page.getByRole("navigation", { name: "Mailboxes" }).getByRole("button", { name: "Refresh Mail" })).toBeVisible();
  await page.keyboard.press("/");
  const search = page.getByRole("textbox", { name: "Search Mail" });
  await expect(search).toBeFocused();
  await search.fill("SQLite");
  await expect(threadOptions(page)).toHaveCount(1);
  await expect(page.getByRole("heading", { name: "Your inbox stays local" })).toBeVisible();

  await page.keyboard.press("ControlOrMeta+k");
  const palette = page.getByRole("dialog", { name: "Command Palette" });
  await expect(palette).toBeVisible();
  await expect(palette.getByRole("button", { name: /Increase Font Size/ })).toContainText(/⌘=|Ctrl\+=/);
  await expect(palette.getByRole("button", { name: /Increase Font Size/ })).toContainText(/⌘\+|Ctrl\+\+/);
  await expect(palette.getByRole("button", { name: /Decrease Font Size/ })).toContainText(/⌘-|Ctrl\+-/);
});

test("dismisses search with Escape", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
  await page.keyboard.press("/");
  const search = page.getByRole("textbox", { name: "Search Mail" });
  await search.fill("SQLite");
  await expect(threadOptions(page)).toHaveCount(1);

  await page.keyboard.press("Escape");
  await expect(search).toHaveCount(0);
  await expect(threadOptions(page)).toHaveCount(3);
});

test("changes the app font size with desktop shortcuts and restores it", async ({ page }) => {
  await page.goto("/");
  const messageBody = page.frameLocator(".message-body").locator("body");
  await expect(messageBody).toHaveCSS("font-size", "15px");

  await page.keyboard.press("ControlOrMeta+=");
  await expect(messageBody).toHaveCSS("font-size", "16.5px");
  await expect.poll(() => page.evaluate(() => localStorage.getItem("threestrands.fontScale"))).toBe("110");

  await page.reload();
  await expect(messageBody).toHaveCSS("font-size", "16.5px");

  await page.keyboard.press("ControlOrMeta+Shift+=");
  await expect(messageBody).toHaveCSS("font-size", "18px");
  await page.keyboard.press("ControlOrMeta+-");
  await expect(messageBody).toHaveCSS("font-size", "16.5px");
});

test("shows and dismisses dedicated keyboard shortcut help", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();

  await page.keyboard.press("Shift+/");
  const help = page.getByRole("dialog", { name: "Keyboard Shortcuts" });
  await expect(help).toBeVisible();
  // The catalog's labels are covered by the AppChrome unit test.

  await page.keyboard.press("Escape");
  await expect(help).not.toBeVisible();

  await page.keyboard.press("/");
  const search = page.getByRole("textbox", { name: "Search Mail" });
  await search.focus();
  await page.keyboard.type("?");
  await expect(search).toHaveValue("?");
  await expect(help).not.toBeVisible();

  // The sidebar has no dedicated button; the palette entry is the discoverable path.
  const sidebar = page.getByRole("navigation", { name: "Mailboxes" });
  await expect(sidebar.getByRole("button", { name: /Keyboard Shortcuts/ })).toHaveCount(0);
  await sidebar.getByRole("button", { name: /^Command Palette \(/ }).click();
  const palette = page.getByRole("dialog", { name: "Command Palette" });
  await palette.getByRole("textbox", { name: "Filter Commands" }).fill("keyboard");
  await palette.getByRole("button", { name: /Keyboard Shortcuts/ }).click();
  await expect(palette).not.toBeVisible();
  await expect(help).toBeVisible();
  await page.locator(".modal-backdrop").click({ position: { x: 5, y: 5 } });
  await expect(help).not.toBeVisible();
});

test("switches accounts from the keyboard and palette, and disconnecting one leaves the other unaffected", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();

  // Connect a second account from Settings → Accounts.
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await expect(settings).toBeVisible();
  await settings.getByRole("button", { name: "Mail Accounts", exact: true }).click();
  await addGmailAccount(settings);
  await expect(settings.locator(".accounts-list > li")).toHaveCount(2);
  await page.keyboard.press("Escape");
  await expect(settings).not.toBeVisible();

  // The sidebar shows a filter icon per account once a second account exists.
  const rail = page.getByRole("radiogroup", { name: "Filter by account" });
  await expect(rail).toBeVisible();

  // Cmd/Ctrl+2 scopes to the new (empty) account; Cmd/Ctrl+1 returns to the first.
  await page.keyboard.press("ControlOrMeta+2");
  await expect(page.getByRole("heading", { name: "0 conversations" })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+0");
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+2");
  await expect(page.getByRole("heading", { name: "0 conversations" })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+1");
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();

  // Picking an account from another workspace keeps that workspace open, by shortcut or rail click; mail then shows the chosen account.
  await page.keyboard.press("2");
  await expect(page.getByRole("region", { name: "Calendar week" })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+2");
  await expect(page.getByRole("region", { name: "Calendar week" })).toBeVisible();
  await page.keyboard.press("1");
  await expect(page.getByRole("heading", { name: "0 conversations" })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+1");
  await page.keyboard.press("2");
  await expect(page.getByRole("region", { name: "Calendar week" })).toBeVisible();
  await rail.getByRole("radio", { name: "demo-2@example.com" }).click();
  await expect(page.getByRole("region", { name: "Calendar week" })).toBeVisible();
  await page.keyboard.press("1");
  await expect(page.getByRole("heading", { name: "0 conversations" })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+1");
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();

  // Returning to an account reselects the conversation it last had open.
  const rows = threadOptions(page);
  await expect(rows.first()).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("j");
  await expect(rows.nth(1)).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("ControlOrMeta+2");
  await expect(page.getByRole("heading", { name: "0 conversations" })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+1");
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();
  await expect(rows.nth(1)).toHaveAttribute("aria-selected", "true");
  await expect(rows.first()).toHaveAttribute("aria-selected", "false");

  // The command palette offers the same switching, discoverable like any other command.
  await page.keyboard.press("ControlOrMeta+k");
  let palette = page.getByRole("dialog", { name: "Command Palette" });
  await palette.getByRole("button", { name: /Switch to demo-2@example.com/ }).click();
  await expect(page.getByRole("heading", { name: "0 conversations" })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+k");
  palette = page.getByRole("dialog", { name: "Command Palette" });
  await palette.getByRole("button", { name: /Show All Accounts/ }).click();
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();

  // A new message offers a From selector once more than one account is connected.
  await page.keyboard.press("c");
  const composer = page.getByRole("dialog", { name: "New Message" });
  const from = composer.getByRole("combobox", { name: "Send From" });
  const subject = composer.getByRole("textbox", { name: "Subject" });
  await expect(from).toHaveValue("demo@example.com");
  // From uses the compact control height; Subject keeps the standard height.
  await expect(from).toHaveCSS("box-sizing", "border-box");
  await expect(from).toHaveCSS("height", "28px");
  await expect(subject).toHaveCSS("box-sizing", "border-box");
  await expect(subject).toHaveCSS("height", "34px");
  await from.selectOption("demo-2@example.com");
  await expect(from).toHaveValue("demo-2@example.com");
  await composer.getByRole("button", { name: "Discard Draft" }).click();
  await expect(composer).not.toBeVisible();

  // Shortcut help documents the new per-account bindings.
  await page.keyboard.press("Shift+/");
  const help = page.getByRole("dialog", { name: "Keyboard Shortcuts" });
  await expect(help).toContainText("Switch to demo@example.com");
  await expect(help).toContainText("Switch to demo-2@example.com");
  await expect(help).toContainText("Show All Accounts");
  await page.keyboard.press("Escape");
  await expect(help).not.toBeVisible();

  // The sidebar rail lists both accounts and can switch back to "All accounts", still showing per-thread account dots.
  await expect(rail.getByRole("radio", { name: /demo-2@example.com/ })).toBeVisible();
  await rail.getByRole("radio", { name: "All Accounts" }).click();
  await expect(page.locator(".thread-row .account-dot").first()).toBeVisible();

  // Removing the second account keeps the first account identifiable and its inbox unaffected.
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  await expect(settings).toBeVisible();
  await settings.getByRole("button", { name: "Mail Accounts", exact: true }).click();
  const cardSecond = settings.locator("li", { hasText: "demo-2@example.com" });
  await cardSecond.getByRole("button", { name: "More actions for demo-2@example.com" }).click();
  await cardSecond.getByRole("menuitem", { name: "Disconnect…" }).click();
  await cardSecond.getByRole("button", { name: "Disconnect Account" }).click();
  await expect(settings.locator(".accounts-list > li")).toHaveCount(1);
  await page.keyboard.press("Escape");
  await expect(settings).not.toBeVisible();
  await expect(rail.getByRole("radio")).toHaveCount(1);
  await rail.getByRole("radio", { name: /demo@example.com/ }).hover();
  await expect(page.getByRole("tooltip", { name: "demo@example.com" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();
  await page.keyboard.press("j");
  await expect(page.getByRole("heading", { name: "Phase 1: read and triage" })).toBeVisible();
});

test("saves an independent sender name for each account", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Mail Accounts", exact: true }).click();
  await addGmailAccount(settings);

  const personalName = settings.getByRole("textbox", { name: "Sender name for demo@example.com" });
  await personalName.fill("Sam Rivera");
  await personalName.press("Enter");
  await expect(personalName.locator("xpath=ancestor::form").getByRole("status")).toHaveText(/Saved/);

  const workName = settings.getByRole("textbox", { name: "Sender name for demo-2@example.com" });
  await workName.fill("Jody at Work");
  // Leaving the field saves it too.
  await workName.blur();
  await expect(workName.locator("xpath=ancestor::form").getByRole("status")).toHaveText(/Saved/);

  await expect(personalName).toHaveValue("Sam Rivera");
  await expect(workName).toHaveValue("Jody at Work");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  await settings.getByRole("button", { name: "Mail Accounts", exact: true }).click();
  await expect(settings.getByRole("textbox", { name: "Sender name for demo@example.com" })).toHaveValue("Sam Rivera");
  await expect(settings.getByRole("textbox", { name: "Sender name for demo-2@example.com" })).toHaveValue("Jody at Work");
});

test("reorders navbar accounts by dragging their icons", async ({ page }) => {
  // Keep the open conversation unread, so its count can't clear before the order is checked.
  await page.addInitScript(() => localStorage.setItem("threestrands.settings.markReadOnOpen", "false"));
  await page.goto("/");

  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Mail Accounts", exact: true }).click();
  await addGmailAccount(settings);
  await page.keyboard.press("Escape");

  const rail = page.getByRole("radiogroup", { name: "Filter by account" });
  const personal = rail.getByRole("radio", { name: "demo@example.com" });
  const work = rail.getByRole("radio", { name: "demo-2@example.com" });
  await expect(rail.getByRole("radio")).toHaveCount(3);

  await work.dragTo(personal);
  await expect.poll(async () => rail.getByRole("radio").evaluateAll((icons) =>
    icons.map((icon) => icon.getAttribute("aria-label")),
  )).toEqual(["All accounts, 1 unread", "demo-2@example.com", "demo@example.com, 1 unread"]);

  // Reordering also updates the sort-order-based account shortcuts.
  await page.keyboard.press("ControlOrMeta+1");
  await expect(page.getByRole("heading", { name: "0 conversations" })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+2");
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();
});

test("the account color picker keeps the last color picked, even while dragging rapidly", async ({ page }) => {
  await page.clock.install();
  await page.goto("/");
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Mail Accounts", exact: true }).click();
  const swatch = settings.locator('input[aria-label="Color for demo@example.com"]');
  const initial = await swatch.inputValue();

  // `<input type="color">` fires `input` continuously while its native
  // picker is open, not just once on commit — simulate a drag through
  // several intermediate colors landing on a final one. Setting `.value`
  // through the native property setter (rather than the plain JS property,
  // which React's controlled-input tracking treats as a no-op) is required
  // for React to see each change as real, same as a genuine picker drag.
  for (const value of ["#111111", "#222222", "#333333", "#abcdef"]) {
    await swatch.evaluate((input: HTMLInputElement, value: string) => {
      const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value")!.set!;
      setter.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    }, value);
  }

  await expect(swatch).toHaveValue("#abcdef");
  // Let the debounced save fire; closing Settings before then drops the pick.
  await page.clock.fastForward(500);

  // Reopening the panel re-fetches from the store; the final pick, not an
  // intermediate flicker, must be what was actually saved. (The debounce
  // itself is unit-tested in AccountsSettings.test.tsx.)
  await page.keyboard.press("Escape");
  await expect(settings).not.toBeVisible();
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  await expect(settings).toBeVisible();
  await settings.getByRole("button", { name: "Mail Accounts", exact: true }).click();
  await expect(settings.locator('input[aria-label="Color for demo@example.com"]')).toHaveValue("#abcdef");
  expect(initial).not.toBe("#abcdef");
});

test("connects Work Gmail from the welcome screen after disconnecting the last account", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();

  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Mail Accounts", exact: true }).click();
  const cardOnly = settings.locator("li", { hasText: "demo@example.com" });
  await cardOnly.getByRole("button", { name: "More actions for demo@example.com" }).click();
  await cardOnly.getByRole("menuitem", { name: "Disconnect…" }).click();
  await cardOnly.getByRole("button", { name: "Disconnect Account" }).click();
  await expect(settings.locator(".accounts-list > li")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(settings).not.toBeVisible();

  const setup = page.getByRole("region", { name: "Connect Your First Account" });
  await expect(setup).toBeVisible();
  await page.keyboard.press("?");
  await expect(page.getByRole("dialog", { name: "Keyboard Shortcuts" })).toHaveCount(0);
  await setup.getByRole("button", { name: /^Work Gmail/ }).click();
  await signInWithGoogle(setup);
  await expect(setup).not.toBeVisible();
  await expect(page.getByRole("navigation", { name: "Mailboxes" }).getByRole("radio", { name: "demo-1@example.com" })).toBeVisible();
});

test("opens Superhuman-compatible folder destinations", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
  const eyebrow = page.locator(".thread-header .eyebrow");

  await page.keyboard.press("g");
  await page.keyboard.press("d");
  await expect(eyebrow).toHaveText("Drafts");
  await expect(page.getByRole("heading", { name: "0 drafts" })).toBeVisible();

  await page.keyboard.press("g");
  await page.keyboard.press("o");
  await expect(eyebrow).toHaveText("Outbox");
  await expect(page.getByRole("heading", { name: "0 outgoing" })).toBeVisible();

  await page.keyboard.press("g");
  await page.keyboard.press("a");
  await expect(eyebrow).toHaveText("All Mail");
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();

  await page.keyboard.press("g");
  await page.keyboard.press("t");
  await expect(eyebrow).toHaveText("Trash");
  await expect(page.getByRole("heading", { name: "0 conversations" })).toBeVisible();

  await page.keyboard.press("g");
  await page.keyboard.press("i");
  await expect(page.getByRole("button", { name: "Choose folder, current folder Inbox" })).toBeVisible();
  await expect(page.getByRole("tablist", { name: "Mailbox views" })).toBeVisible();
  await expect(page.getByRole("tab", { name: /^Main/ })).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("tab", { name: /Starred/ })).toBeVisible();
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();

  await page.keyboard.press("l");
  await expect(page.getByRole("dialog", { name: "Manage Labels" })).toBeVisible();
});

test("cycles Split Inboxes after selecting conversation sidebar text", async ({ page }) => {
  await page.goto("/");
  const context = page.getByRole("complementary", { name: "Conversation context" });
  const main = page.getByRole("tab", { name: /^Main/ });
  const starred = page.getByRole("tab", { name: /^Starred/ });
  await expect(main).toHaveAttribute("aria-selected", "true");
  await expect(starred).toBeVisible();

  const list = page.getByRole("listbox");
  const selected = list.getByRole("option", { selected: true });
  await expect(selected).toHaveCSS("border-radius", "0px");
  const listBounds = await list.evaluate((element) => ({
    x: element.getBoundingClientRect().x,
    width: element.clientWidth,
  }));
  const rowBox = await selected.boundingBox();
  expect(rowBox!.x).toBeCloseTo(listBounds.x, 0);
  expect(rowBox!.width).toBeCloseTo(listBounds.width, 0);
  const subjects = await list.locator(".thread-subject").evaluateAll((elements) => (
    elements.map((element) => element.getBoundingClientRect().left)
  ));
  expect(subjects.length).toBeGreaterThan(1);
  expect(new Set(subjects).size).toBe(1);

  const sidebarText = context.getByText("Archive a conversation", { exact: true });
  for (const [key, destination] of [["Tab", starred], ["Shift+Tab", main]] as const) {
    await sidebarText.dblclick({ position: { x: 14, y: 8 } });
    await expect.poll(() => page.evaluate(() => window.getSelection()?.toString().trim())).toBe("Archive");
    await expect(context).toBeFocused();
    await page.keyboard.press(key);
    await expect(destination).toHaveAttribute("aria-selected", "true");
  }
});

test("marks an unread conversation read after the configured delay", async ({ page }) => {
  await page.addInitScript(() => {
    localStorage.setItem("threestrands.settings.autoReadDelaySeconds", "60");
  });
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();

  const welcome = threadOptions(page).filter({ hasText: "Welcome to ThreeStrands" });
  await expect(welcome).toHaveAccessibleName(/\bUnread\b/);

  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Reading & Triage", exact: true }).click();
  await settings.getByRole("spinbutton", { name: "Mark Read Delay in Seconds" }).fill("1");
  await page.keyboard.press("Escape");

  await expect(welcome).not.toHaveAccessibleName(/\bUnread\b/, { timeout: 3_000 });
  await expect(page.getByRole("button", { name: "Mark Unread" })).toBeVisible();
});

test("Reading & Triage can show total Inbox conversations in the account rail", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("threestrands.settings.markReadOnOpen", "false"));
  await page.goto("/");
  const account = page.getByRole("radiogroup", { name: "Filter by account" }).getByRole("radio", { name: /^demo@example.com/ });
  const badge = account.locator(".account-inbox-badge");
  await expect(badge).toHaveText("1");

  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Reading & Triage", exact: true }).click();
  const option = settings.getByRole("checkbox", { name: "Show Total Inbox Count in Account Rail" });
  await expect(option).not.toBeChecked();
  await option.check();
  await page.keyboard.press("Escape");

  await expect(account).toHaveAccessibleName("demo@example.com, 3 Inbox conversations, 1 unread");
  await expect(badge).toHaveText("3");
  const accent = await badge.evaluate((element) => getComputedStyle(element).backgroundColor);
  await page.getByRole("button", { name: "Mark Read (u)" }).click();
  await expect(account).toHaveAccessibleName("demo@example.com, 3 Inbox conversations, 0 unread");
  await expect(badge).toHaveText("3");
  await expect(badge).not.toHaveCSS("background-color", accent);

  await page.getByRole("button", { name: "Archive (e)" }).click();
  await expect(badge).toHaveText("2");
  await page.keyboard.press("z");
  await expect(badge).toHaveText("3");
});

test("leaves an opened conversation unread when mark read after opening is Never", async ({ page }) => {
  await page.clock.install();
  await page.addInitScript(() => {
    localStorage.setItem("threestrands.settings.autoReadDelaySeconds", "60");
  });
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();

  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Reading & Triage", exact: true }).click();
  await settings.getByRole("spinbutton", { name: "Mark Read Delay in Seconds" }).fill("1");
  await settings.getByRole("combobox", { name: "Mark Read After Opening" }).selectOption("never");
  await expect(settings.getByRole("spinbutton", { name: "Mark Read Delay in Seconds" })).toHaveCount(0);
  await page.keyboard.press("Escape");

  // Well past the 1 second delay the setting had before Never replaced it.
  await page.clock.fastForward(5_000);
  const welcome = threadOptions(page).filter({ hasText: "Welcome to ThreeStrands" });
  await expect(welcome).toHaveAccessibleName(/\bUnread\b/);
  await expect(page.getByRole("button", { name: "Mark Read (u)" })).toBeVisible();
});

test("loads message images according to the privacy setting", async ({ page }) => {
  await page.route("https://example.invalid/tracker.gif", (route) => route.fulfill({
    body: "GIF89a",
    contentType: "image/gif",
    headers: { "access-control-allow-origin": "*" },
  }));
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();

  const messageImage = page.frameLocator('[data-testid="message-body"]').locator("img");
  await expect(messageImage).not.toHaveAttribute("src");
  await expect(page.getByText("Images are blocked in this message.")).toBeVisible();

  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Privacy", exact: true }).click();
  await settings.getByRole("checkbox", { name: "Load Remote Images Automatically" }).check();
  await page.keyboard.press("Escape");

  await expect(messageImage).toHaveAttribute("src", /^data:image\/gif;base64,/);
  await expect(page.getByText("Images are blocked in this message.")).not.toBeVisible();
});

test("keeps sync diagnostics and crash reports together in Settings", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();

  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Diagnostics", exact: true }).click();

  await expect(settings.getByRole("heading", { name: "Sync Health" })).toBeVisible();
  await expect(settings.getByText("Sync is healthy")).toBeVisible();
  await expect(settings.getByRole("heading", { name: "Crash Reports" })).toBeVisible();
  await expect(settings.getByRole("checkbox", { name: "Share Sanitized Crash Reports" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Sync diagnostics need attention" })).not.toBeVisible();
});

test("Reading & Triage can mark archives read before the timer and Undo restores unread", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("threestrands.settings.autoReadDelaySeconds", "60"));
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Mark Read (u)" })).toBeVisible();
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Reading & Triage" }).click();
  const option = settings.getByRole("checkbox", { name: "Mark Read When Archiving" });
  await expect(option).not.toBeChecked();
  await option.check();
  await page.keyboard.press("Escape");
  await page.keyboard.press("e");
  await expect(page.getByRole("status")).toContainText("Conversation archived");
  await page.keyboard.press("g");
  await page.keyboard.press("a");
  const welcome = page.getByRole("listbox").getByRole("option", { name: /Welcome to ThreeStrands/ });
  await welcome.click();
  await expect(page.getByRole("button", { name: "Mark Unread (u)" })).toBeVisible();
  await page.keyboard.press("z");
  await expect(page.getByRole("button", { name: "Mark Read (u)" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Archive (e)" })).toBeVisible();
});

test("archived and trashed threads move between Inbox, All Mail, and Trash", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();
  const main = page.getByRole("tab", { name: "Main", exact: true });
  // Main is active, so it drops its visible count (the list title carries
  // it); the count stays available to screen readers.
  await expect(main).toHaveText("Main");
  await expect(main).toHaveAttribute("aria-description", "3 conversations");
  const roadmap = /Phase 1: read and triage/;

  await page.getByRole("listbox").getByRole("option", { name: roadmap }).click();
  await page.keyboard.press("e");
  await expect(page.getByRole("heading", { name: "2 conversations" })).toBeVisible();
  await expect(main).toHaveAttribute("aria-description", "2 conversations");

  // Archived, so it's gone from Inbox but still shows in All Mail.
  await page.keyboard.press("g");
  await page.keyboard.press("a");
  await expect(page.getByRole("listbox").getByRole("option", { name: roadmap })).toBeVisible();

  // Trash it from All Mail; it leaves All Mail and lands in Trash.
  await page.getByRole("listbox").getByRole("option", { name: roadmap }).click();
  await page.keyboard.press("#");
  await expect(page.getByRole("listbox").getByRole("option", { name: roadmap })).not.toBeVisible();

  await page.keyboard.press("g");
  await page.keyboard.press("t");
  await expect(page.getByRole("listbox").getByRole("option", { name: roadmap })).toBeVisible();

  // Restoring from Trash returns it to the Inbox.
  await page.getByRole("listbox").getByRole("option", { name: roadmap }).click();
  await page.getByRole("button", { name: "Restore" }).click();
  await expect(page.getByRole("listbox").getByRole("option", { name: roadmap })).not.toBeVisible();

  await page.keyboard.press("g");
  await page.keyboard.press("i");
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();
  await expect(main).toHaveAttribute("aria-description", "3 conversations");
  await expect(page.getByRole("listbox").getByRole("option", { name: roadmap })).toBeVisible();
});

test("shows folder labels and shortcuts in the header menu", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();

  const trigger = page.getByRole("button", { name: "Choose folder, current folder Inbox" });
  await trigger.click();
  const folders = page.getByRole("group", { name: "Folders" });
  await expect(folders.getByRole("button", { name: "Inbox" }).locator("kbd")).toHaveText("g then i");
  await expect(folders.getByRole("button", { name: "Drafts" }).locator("kbd")).toHaveText("g then d");
  await expect(folders.getByRole("button", { name: "Outbox" }).locator("kbd")).toHaveText("g then o");
  await trigger.click();

  await page.getByRole("button", { name: "Labels (l)" }).hover();
  const labelsTooltip = page.getByRole("tooltip").filter({ hasText: "Manage Labels" });
  await expect(labelsTooltip).toBeVisible();
  await expect(labelsTooltip.locator("kbd")).toHaveText("l");

});

test("switches themes and remembers the choice after reload", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/");
  await page.getByRole("button", { name: "Switch to Light Mode" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await expect(page.locator(".reader")).toHaveCSS("background-color", "rgb(255, 255, 255)");
  await page.reload();
  await expect(page.getByRole("button", { name: "Switch to Dark Mode" })).toBeVisible();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await page.getByRole("button", { name: "Switch to Dark Mode" }).click();
  await expect(page.locator(".reader")).toHaveCSS("background-color", "rgb(18, 18, 20)");
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await page.keyboard.press("ControlOrMeta+d");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await expect(page.getByRole("button", { name: "Switch to Dark Mode" })).toBeVisible();
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await page.keyboard.press("ControlOrMeta+d");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
});

test("resizes the inbox with pointer and keyboard and restores the preferred width", async ({ page }) => {
  await page.setViewportSize({ width: 1920, height: 800 });
  await page.goto("/");
  const divider = page.getByRole("separator", { name: "Resize Inbox" });
  await expect(divider).toHaveAttribute("aria-valuenow", "400");
  const bounds = (await divider.boundingBox())!;
  await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + 150);
  await page.mouse.down();
  await page.mouse.move(bounds.x + bounds.width / 2 + 120, bounds.y + 150);
  await page.mouse.up();
  await expect(page.locator(".thread-column")).toHaveCSS("width", "520px");
  await expect.poll(() => page.evaluate(() => localStorage.getItem("threestrands.inboxWidth"))).toBe("520");
  await page.reload();
  await expect(divider).toHaveAttribute("aria-valuenow", "520");
  await divider.focus();
  await page.keyboard.press("ArrowLeft");
  await expect(divider).toHaveAttribute("aria-valuenow", "510");
  // A smaller window caps the inbox at 30% of it without forgetting the preferred width.
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(divider).toHaveAttribute("aria-valuenow", "384");
  await page.setViewportSize({ width: 1920, height: 800 });
  await expect(divider).toHaveAttribute("aria-valuenow", "510");
  await page.keyboard.press("Home");
  await expect(divider).toHaveAttribute("aria-valuenow", "280");
  await divider.dblclick();
  await expect(divider).toHaveAttribute("aria-valuenow", "400");
});

test("lays batch actions out in two even right-aligned rows and shows their help at the minimum inbox width", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto("/");
  const divider = page.getByRole("separator", { name: "Resize Inbox" });
  await divider.focus();
  await page.keyboard.press("Home");
  await expect(divider).toHaveAttribute("aria-valuenow", "280");

  const selectedThread = page.getByRole("listbox").getByRole("option", { selected: true });
  await selectedThread.focus();
  await page.keyboard.press("x");

  const toolbar = page.getByRole("toolbar", { name: "Batch actions" });
  await expect(toolbar).toBeVisible();
  await expect(toolbar.getByRole("button", { name: /star/i })).toHaveCount(1);
  await expect(toolbar.locator(".batch-count")).toHaveCSS("white-space", "nowrap");

  const actionLayout = await toolbar.evaluate((toolbarElement) => {
    const buttons = [...toolbarElement.querySelectorAll(".batch-actions button")];
    const checkboxBounds = toolbarElement.querySelector(".select-all input")!.getBoundingClientRect();
    const countBounds = toolbarElement.querySelector(".batch-count")!.getBoundingClientRect();
    const actionsBounds = toolbarElement.querySelector(".batch-actions")!.getBoundingClientRect();
    const toolbarBounds = toolbarElement.getBoundingClientRect();
    const rows = new Map<number, DOMRect[]>();
    for (const button of buttons) {
      const bounds = button.getBoundingClientRect();
      const top = Math.round(bounds.top);
      rows.set(top, [...(rows.get(top) ?? []), bounds]);
    }
    return {
      rowSizes: [...rows.values()].map((row) => row.length),
      rowRights: [...rows.values()].map((row) => Math.round(Math.max(...row.map((bounds) => bounds.right)))),
      overflows: buttons.some((button) => {
        const buttonBounds = button.getBoundingClientRect();
        return buttonBounds.left < toolbarBounds.left || buttonBounds.right > toolbarBounds.right;
      }),
      toolbarRight: Math.round(toolbarBounds.right),
      checkboxCenter: checkboxBounds.top + checkboxBounds.height / 2,
      countCenter: countBounds.top + countBounds.height / 2,
      actionsCenter: actionsBounds.top + actionsBounds.height / 2,
    };
  });
  expect(actionLayout.rowSizes).toEqual([4, 4]);
  expect(actionLayout.rowRights[0]).toBe(actionLayout.rowRights[1]);
  expect(actionLayout.rowRights[0]).toBe(actionLayout.toolbarRight);
  expect(actionLayout.overflows).toBe(false);
  expect(actionLayout.countCenter).toBeCloseTo(actionLayout.actionsCenter, 0);
  expect(actionLayout.checkboxCenter).toBeCloseTo(actionLayout.actionsCenter, 0);

  await toolbar.getByRole("button", { name: "Archive" }).hover();
  await expect(toolbar.getByRole("tooltip", { name: "Archive" })).toBeVisible();
});

test("keeps the theme toggle on screen with a long email", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/");
  await expect(page.getByTestId("message-body")).toBeVisible();
  await page.getByTestId("message-body").evaluate((body) => {
    body.innerHTML = '<p>A long email paragraph.</p>'.repeat(150);
  });
  const toggle = page.getByRole("button", { name: "Switch to Light Mode" });
  await expect(toggle).toBeInViewport();
  await toggle.click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await expect(page.locator(".message-stack")).toHaveJSProperty("scrollTop", 0);
});

test("keeps the latest message at the top of a long conversation while its email loads, until the reader scrolls", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await page.goto("/");
  await expect(page.getByTestId("message-body")).toBeVisible();
  const email = page.frameLocator(".message-body").locator("body");
  const stack = page.locator(".message-stack");
  // Earlier messages fill the stack above a latest message that is still short.
  await stack.evaluate((node) => {
    const earlier = document.createElement("div");
    earlier.style.height = "2000px";
    node.prepend(earlier);
  });
  const latestOffset = () => stack.evaluate((node) => {
    const latest = node.querySelector<HTMLElement>(".message-card-expanded")!;
    return Math.round(latest.getBoundingClientRect().top - node.getBoundingClientRect().top);
  });

  await email.evaluate((node) => { node.innerHTML = "<p>A long email paragraph.</p>".repeat(150); });
  await expect.poll(latestOffset).toBe(24);

  await stack.hover();
  await page.mouse.wheel(0, -300);
  await expect.poll(latestOffset).toBeGreaterThan(24);
  const scrolled = await latestOffset();
  await email.evaluate((node) => { node.innerHTML += "<p>More text.</p>".repeat(100); });
  await expect.poll(latestOffset).toBe(scrolled);
});


test("reopens a long email from the list where the reader left it", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await page.goto("/");
  await expect(page.getByTestId("message-body")).toBeVisible();
  // Make the welcome email newsletter-length wherever it is loaded from.
  await page.evaluate(async () => {
    const { mailClient } = await import("/src/data/client.ts");
    const getThread = mailClient.getThread.bind(mailClient);
    mailClient.getThread = async (id: string) => {
      const detail = await getThread(id);
      if (id === "welcome") {
        for (const message of detail.messages) {
          message.bodyHtml = Array.from({ length: 200 }, (_, index) => `<p>Newsletter paragraph ${index + 1}.</p>`).join("");
        }
      }
      return detail;
    };
  });
  const welcome = threadOptions(page).filter({ hasText: "Welcome to ThreeStrands" });
  const other = threadOptions(page).filter({ hasNotText: "Welcome to ThreeStrands" }).first();
  const stack = page.locator(".message-stack");
  const latestOffset = () => stack.evaluate((node) => {
    const latest = node.querySelector<HTMLElement>(".message-card-expanded")!;
    return Math.round(latest.getBoundingClientRect().top - node.getBoundingClientRect().top);
  });
  const email = page.frameLocator(".message-body").locator("body");

  await other.click();
  await welcome.click();
  await expect(email).toContainText("Newsletter paragraph 200.");
  await expect.poll(latestOffset).toBe(24);
  await stack.hover();
  await page.mouse.wheel(0, 1500);
  await expect.poll(latestOffset).toBeLessThan(-1000);
  const place = await latestOffset();

  await other.click();
  await expect(email).not.toContainText("Newsletter paragraph");
  await welcome.click();
  await expect(email).toContainText("Newsletter paragraph 200.");
  await expect.poll(latestOffset).toBe(place);
});

test("batch shortcuts act on checked mail and Select All preserves email text selection", async ({ page }) => {
  await page.goto("/");
  const rows = threadOptions(page);
  await expect(rows).toHaveCount(3);
  await page.keyboard.press("x");
  await page.keyboard.press("j");
  await page.keyboard.press("x");
  await page.keyboard.press("j");
  await expect(page.getByText("2 selected", { exact: true })).toBeVisible();
  await page.keyboard.press("e");
  await expect(rows).toHaveCount(1);
  await page.keyboard.press("z");
  await expect(rows).toHaveCount(3);
  await page.keyboard.press("ControlOrMeta+a");
  await expect(page.getByText("3 selected", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("toolbar", { name: "Batch actions" })).toHaveCount(0);
  const email = page.frameLocator(".message-body").locator("body");
  await email.click();
  await email.press("ControlOrMeta+a");
  await expect.poll(() => email.evaluate(() => window.getSelection()?.toString().length ?? 0)).toBeGreaterThan(0);
  await expect(page.getByRole("toolbar", { name: "Batch actions" })).toHaveCount(0);
});

test("calendar and contacts creation shortcuts stay in their current workspace", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Calendar (2)" }).click();
  await expect(page.getByRole("button", { name: "New Event…", exact: true })).toBeVisible();
  await page.keyboard.press("Shift+n");
  const event = page.getByRole("dialog", { name: "New Event" });
  await expect(event).toBeVisible();
  await event.getByRole("textbox", { name: "Title" }).fill("Keyboard meeting");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Contacts (5)" }).click();
  await expect(page.getByRole("button", { name: "New Contact", exact: true })).toBeVisible();
  await page.keyboard.press("Shift+n");
  const dialog = page.getByRole("dialog", { name: "New Contact" });
  await expect(dialog).toBeVisible();
  const name = dialog.getByRole("textbox", { name: "Name", exact: true });
  await name.fill("Keyboard Contact");
  await name.press("ControlOrMeta+Enter");
  await expect(dialog).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Keyboard Contact" })).toBeVisible();
  await page.getByRole("button", { name: "New Group", exact: true }).focus();
  await page.keyboard.press("Shift+g");
  const group = page.getByRole("dialog", { name: "New Group" });
  await expect(group.getByRole("textbox", { name: "Group Name" })).toBeFocused();
});

test("a Brief's offered slots reach calendar checks and a reply without a meeting suggestion", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(async () => {
    const clientPath = "/src/data/client.ts";
    const aiPath = "/src/aiSettings.ts";
    const [{ mailClient }, { saveAiProvider, saveAiFeatures, DEFAULT_AI_FEATURES, setAiApiKey }] = await Promise.all([import(clientPath),import(aiPath)]);
    saveAiProvider("openai");
    saveAiFeatures({...DEFAULT_AI_FEATURES,summarize:true,actionExtraction:true,proactiveBriefs:false});
    await setAiApiKey("test-key");
    const check = mailClient.checkProposedTimes.bind(mailClient);
    const ready = new Promise<void>((resolve) => { mailClient.releaseProposedCheck = resolve; });
    mailClient.checkProposedTimes = async (...args: unknown[]) => { await ready; return check(...args); };
    const original = mailClient.briefThread.bind(mailClient);
    mailClient.briefThread = async (...args: unknown[]) => ({...await original(...args),analysis:{proposals:[],hiddenCount:0},offeredTimes:{sourceMessageId:"welcome-message",times:[
      {sourceText:"1) Tuesday, November 3, 2099 at 7 PM for one hour",localStart:"2099-11-03T19:00",durationMinutes:60,timeZone:"America/New_York"},
      {sourceText:"2) Wednesday, November 4, 2099 at 7 PM for one hour",localStart:"2099-11-04T19:00",durationMinutes:60,timeZone:"America/New_York"},
    ]}});
  });
  await page.getByRole("button",{name:/^Settings \((⌘|Ctrl\+),\)$/}).click();
  const settings = page.getByRole("dialog",{name:"Settings"});
  await settings.getByRole("button",{name:"Calendar Accounts",exact:true}).click();
  await connectCalendar(settings);
  await settings.getByRole("button",{name:"Close",exact:true}).click();
  const context = page.getByRole("complementary",{name:"Conversation context"});
  const get = context.getByRole("button",{name:/^(Get Brief|Refresh brief)$/});
  await get.click();
  const proposed = context.getByRole("region",{name:"Proposed times"});
  await expect(proposed.getByRole("status")).toHaveText("Checking proposed times…");
  const candidates = proposed.getByRole("checkbox",{name:/^Include \d+\./});
  await expect(candidates).toHaveCount(2);
  await expect(candidates.first()).toBeDisabled();
  await expect(proposed.locator(".proposed-time-title")).toHaveText([
    "1. Tuesday, November 3, 2099 at 7 PM for one hour",
    "2. Wednesday, November 4, 2099 at 7 PM for one hour",
  ]);
  for (const scale of [1,1.4]) {
    await page.evaluate((value) => document.documentElement.style.setProperty("--font-scale",String(value)),scale);
    const layout = await proposed.evaluate((section) => {
      const probe = document.createElement("span"); section.append(probe);
      const size = (role: string) => { probe.style.fontSize = `var(${role})`; return getComputedStyle(probe).fontSize; };
      const secondary = size("--text-secondary"); const meta = size("--text-meta"); probe.remove();
      const list = section.querySelector(".proposed-times-list")!;
      const left = (element: Element) => element.getBoundingClientRect().left;
      const rows = [...list.querySelectorAll(".proposed-time")].map((row) => {
        const title = row.querySelector(".proposed-time-title")!;
        const detail = row.querySelector(".proposed-time-detail")!;
        const box = row.querySelector('input[type="checkbox"]')!;
        return {titleSize:getComputedStyle(title).fontSize,detailSize:getComputedStyle(detail).fontSize,
          boxRight:box.getBoundingClientRect().right,titleLeft:left(title),rowLeft:left(row),
          // Where the detail's text starts, inside its indent.
          detailLeft:left(detail) + parseFloat(getComputedStyle(detail).paddingInlineStart)};
      });
      return {secondary,meta,rows,marker:getComputedStyle(list).listStyleType,
        sectionLeft:left(section),summaryLeft:left(section.querySelector(".proposed-times-summary")!),
        actionsLeft:left(section.querySelector(".proposed-times-actions")!),
        loadingSize:getComputedStyle(section.querySelector('[role="status"]')!).fontSize,
        summarySize:getComputedStyle(section.querySelector(".proposed-times-summary")!).fontSize};
    });
    expect(layout.marker).toBe("none");
    expect(layout.loadingSize).toBe(layout.meta);
    expect(layout.summarySize).toBe(layout.meta);
    // One left edge for the summary, the options and the actions.
    expect(layout.summaryLeft).toBe(layout.sectionLeft);
    expect(layout.actionsLeft).toBe(layout.sectionLeft);
    for (const row of layout.rows) {
      expect(row.rowLeft).toBe(layout.sectionLeft);
      expect(row.titleSize).toBe(layout.secondary);
      expect(row.detailSize).toBe(layout.meta);
      expect(row.boxRight).toBeLessThanOrEqual(row.titleLeft + 1);
      expect(Math.abs(row.detailLeft - row.titleLeft)).toBeLessThanOrEqual(1);
    }
  }
  await page.evaluate(async () => {
    document.documentElement.style.setProperty("--font-scale","1");
    const clientPath = "/src/data/client.ts"; const {mailClient} = await import(clientPath);
    mailClient.releaseProposedCheck();
  });
  await expect(candidates.first()).toBeEnabled();
  await candidates.first().focus();
  await candidates.first().press("Space");
  await expect(candidates.first()).toBeChecked();
  await candidates.first().press("Space");
  await expect(candidates.first()).not.toBeChecked();
  await candidates.first().press("Space");
  await proposed.getByRole("button",{name:"Draft Reply With Selected Times"}).click();
  const reply = page.getByRole("dialog",{name:"Reply Message"});
  await expect(reply.getByRole("textbox",{name:"Message Body"})).toContainText("Here are some times that work for me:");
  await expect(reply.getByRole("textbox",{name:"Message Body"})).toContainText("2099");
});

test("dates offered without times are checked against chosen hours and answered by date", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(async () => {
    const clientPath = "/src/data/client.ts";
    const aiPath = "/src/aiSettings.ts";
    const [{ mailClient }, { saveAiProvider, saveAiFeatures, DEFAULT_AI_FEATURES, setAiApiKey }] = await Promise.all([import(clientPath), import(aiPath)]);
    saveAiProvider("openai");
    saveAiFeatures({ ...DEFAULT_AI_FEATURES, summarize: true, actionExtraction: true, proactiveBriefs: false });
    await setAiApiKey("test-key");
    const original = mailClient.briefThread.bind(mailClient);
    const date = (sourceText: string, localDate: string) => ({ sourceText, localStart: null, localDate, unclear: null, durationMinutes: null, timeZone: null });
    mailClient.briefThread = async (...args: unknown[]) => ({
      ...await original(...args), analysis: { proposals: [], hiddenCount: 0 },
      offeredTimes: { sourceMessageId: "welcome-message", meetingType: "dinner", times: [date("Jan. 9", "2099-01-09"), date("15", "2099-01-15"), date("Feb. 4", "2099-02-04")] },
    });
  });
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Calendar Accounts", exact: true }).click();
  await connectCalendar(settings);
  await settings.getByRole("button", { name: "Close", exact: true }).click();
  const context = page.getByRole("complementary", { name: "Conversation context" });
  await context.getByRole("button", { name: /^(Get Brief|Refresh brief)$/ }).click();
  const proposed = context.getByRole("region", { name: "Proposed times" });

  // No profile is set for dinner, so the card asks instead of guessing.
  await expect(proposed.getByRole("status")).toContainText("Choose hours for this dinner invitation");
  await proposed.getByRole("combobox", { name: "Hours" }).selectOption({ label: "Default" });
  await expect(proposed.getByRole("group", { name: "January 2099" }).locator(".proposed-time-title")).toHaveText(["Fri, Jan 9", "Thu, Jan 15"]);
  await expect(proposed.getByRole("group", { name: "February 2099" }).locator(".proposed-time-title")).toHaveText(["Wed, Feb 4"]);
  await expect(proposed.locator(".proposed-time-detail").first()).toHaveText(/^Free /);
  await expect(proposed.getByText(/Couldn’t tell/)).toHaveCount(0);

  await proposed.getByRole("checkbox", { name: "Include Fri, Jan 9" }).check();
  await expect(proposed.getByRole("button", { name: "Choose a Time & Add to Calendar" })).toBeVisible();
  await proposed.getByRole("checkbox", { name: "Include Wed, Feb 4" }).check();
  await expect(proposed.getByRole("button", { name: "Choose a Time & Add to Calendar" })).toHaveCount(0);
  await proposed.getByRole("button", { name: "Draft Reply With Selected Dates" }).click();
  const body = page.getByRole("dialog", { name: "Reply Message" }).getByRole("textbox", { name: "Message Body" });
  await expect(body).toContainText("These days work for me for dinner:");
  await expect(body).toContainText("Friday, January 9");
  await expect(body).toContainText("Wednesday, February 4");
});

test("in a narrow window the context panel is a drawer over a full-width reader", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto("/");
  const context = page.getByRole("complementary", { name: "Conversation context" });
  const reader = page.getByRole("region", { name: "Conversation" });
  await expect(context).toBeHidden();
  expect((await reader.boundingBox())!.x + (await reader.boundingBox())!.width).toBe(1280);

  const show = page.getByRole("button", { name: "Show Context" });
  await show.click();
  await expect(context).toBeVisible();
  await expect(show).toHaveAttribute("aria-expanded", "true");
  await page.getByRole("button", { name: "Hide Context" }).click();
  await expect(context).toBeHidden();

  await show.click();
  await page.keyboard.press("Escape");
  await expect(context).toBeHidden();

  // Clicking back into the message puts the drawer away.
  await show.click();
  await page.getByLabel("Message content", { exact: true }).contentFrame().locator("body").click();
  await expect(context).toBeHidden();

  await page.setViewportSize({ width: 1440, height: 800 });
  await expect(context).toBeVisible();
  await expect(show).toHaveCount(0);
});

test("the sidebar's views and actions fit a short window without lengthening the page", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await page.goto("/");
  const sidebar = page.getByRole("navigation", { name: "Mailboxes" });
  await expect(sidebar.getByRole("button", { name: "Agents (7)" })).toBeInViewport();
  const sizes = await sidebar.evaluate((element) => ({ rail: element.scrollHeight, page: document.documentElement.scrollHeight }));
  expect(sizes.rail).toBeLessThanOrEqual(600);
  expect(sizes.page).toBeLessThanOrEqual(600);
});

test("the sidebar anchors workspaces near the top and utilities at the bottom", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  const sidebar = page.getByRole("navigation", { name: "Mailboxes" });
  const nav = sidebar.locator(".sidebar-nav");
  const spacer = sidebar.locator(".sidebar-spacer");
  const utilities = sidebar.locator(".sidebar-utilities");
  await expect(nav).toBeVisible();
  await expect(utilities).toBeVisible();
  const boxes = await Promise.all([
    sidebar.boundingBox(),
    nav.boundingBox(),
    spacer.boundingBox(),
    utilities.boundingBox(),
  ]);
  const [sidebarBox, navBox, spacerBox, utilitiesBox] = boxes;
  expect(sidebarBox && navBox && spacerBox && utilitiesBox).toBeTruthy();
  expect(navBox!.y + navBox!.height).toBeLessThanOrEqual(spacerBox!.y + 1);
  expect(spacerBox!.height).toBeGreaterThan(40);
  expect(spacerBox!.y + spacerBox!.height).toBeLessThanOrEqual(utilitiesBox!.y);
  expect(sidebarBox!.y + sidebarBox!.height - (utilitiesBox!.y + utilitiesBox!.height)).toBeLessThanOrEqual(24);
});

test("clicking an HTML email body selects its message and clicking the sender leaves no persistent underline", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByTestId("message-body")).toBeVisible();
  await page.evaluate(async () => {
    const { mailClient } = await import("/src/data/client.ts");
    const getThread = mailClient.getThread.bind(mailClient);
    mailClient.getThread = async (id: string) => {
      const detail = await getThread(id);
      if (id === "welcome" && detail.messages.length > 0) {
        const first = {
          ...detail.messages[0],
          id: "welcome-m1",
          sender: "Ada Lovelace <ada@example.com>",
          unread: true,
          bodyHtml: "<p>First message body.</p>",
          bodyText: "First message body.",
        };
        const second = {
          ...detail.messages[0],
          id: "welcome-m2",
          sender: "Grace Hopper <grace@example.com>",
          sentAt: "2026-03-05T17:30:00Z",
          unread: true,
          bodyHtml: "<p>Second message body.</p>",
          bodyText: "Second message body.",
        };
        return { ...detail, messages: [first, second] };
      }
      return detail;
    };
  });

  const welcome = threadOptions(page).filter({ hasText: "Welcome to ThreeStrands" });
  const other = threadOptions(page).filter({ hasNotText: "Welcome to ThreeStrands" }).first();
  await other.click();
  await welcome.click();

  const firstCard = page.locator('.message-card[data-message-id="welcome-m1"]');
  const secondCard = page.locator('.message-card[data-message-id="welcome-m2"]');
  await expect(firstCard).toBeVisible();
  await expect(secondCard).toBeVisible();
  await expect(secondCard).toHaveClass(/message-active/);

  await firstCard.locator("iframe.message-body").contentFrame().locator("p").click();
  await expect(firstCard).toHaveClass(/message-active/);
  await expect(secondCard).not.toHaveClass(/message-active/);

  const senderButton = firstCard.locator(".message-sender-row .address-name");
  await senderButton.click();
  await expect(senderButton.locator("..")).toHaveClass(/address-selected/);
  await page.mouse.move(0, 0);
  await expect(senderButton).toHaveCSS("text-decoration-line", "none");
});

for (const [phase, hour] of [["day", "17"], ["dusk", "23"], ["night", "03"]] as const) {
  test(`Inbox zero landscape blends Split Inboxes into the ${phase} sky until Undo`, async ({ page }) => {
    await page.clock.setFixedTime(new Date(`2026-11-18T${hour}:43:00Z`));
    await page.addInitScript(() => localStorage.setItem("threestrands.today.backdrop", "all"));
    await page.goto("/");
    await page.getByRole("button", { name: "Hide Getting Started" }).click();
    const main = page.getByRole("tab", { name: "Main" });
    const starred = page.getByRole("tab", { name: "Starred" });
    const rail = page.locator(".mailbox-tabs");
    await expect(main).toBeVisible();
    const height = await rail.evaluate(el => el.clientHeight);
    for (const remaining of [3, 2, 1]) {
      await expect(threadOptions(page)).toHaveCount(remaining);
      await threadOptions(page).first().click();
      await page.keyboard.press("e");
    }
    await expect(page.locator(".inbox-landscape")).toHaveAttribute("data-phase", phase);
    await expect(rail).toHaveCSS("background-image", /linear-gradient/);
    await expect(rail).toHaveJSProperty("clientHeight", height);
    await expect(main).toHaveCSS("text-decoration-line", "underline");
    await expect(main).toHaveCSS("color", await page.locator(".inbox-zero-title").evaluate(el => getComputedStyle(el).color));
    if (phase !== "day") await expect(starred).toHaveCSS("color", await page.locator(".inbox-zero-copy").evaluate(el => getComputedStyle(el).color));
    await starred.hover();
    await expect(starred).not.toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
    await page.getByRole("button", { name: "Undo" }).click();
    await expect(threadOptions(page)).toHaveCount(1);
    await expect(rail).toHaveCSS("background-image", "none");
    await expect(main).toHaveCSS("text-decoration-line", "none");
  });
}

test("Inbox zero landscape celebrates the final archive and respects reduced motion on Undo and retry", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.clock.setFixedTime(new Date("2026-11-18T03:43:00Z"));
  await page.addInitScript(() => {
    localStorage.setItem("threestrands.settings.showStarredInbox", "false");
    localStorage.setItem("threestrands.today.backdrop", "all");
  });
  await page.goto("/");
  await page.getByRole("button", { name: "Hide Getting Started" }).click();
  for (const remaining of [3, 2, 1]) {
    await expect(threadOptions(page)).toHaveCount(remaining);
    await threadOptions(page).first().click();
    await page.keyboard.press("e");
  }
  await expect(page.getByText("Today · 3 archived")).toBeVisible();
  await expect(page.locator(".inbox-landscape")).toBeVisible();
  await expect(page.locator(".inbox-plane")).toHaveCSS("animation-name", "inbox-flight");
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(threadOptions(page)).toHaveCount(1);
  await threadOptions(page).first().click();
  await page.keyboard.press("e");
  await expect(page.getByText("Today · 3 archived")).toBeVisible();
  await expect(page.locator(".inbox-plane")).toBeHidden();
  await page.getByRole("button", { name: "Undo" }).click();
  await threadOptions(page).first().click();
  await page.keyboard.press("h");
  await page.getByRole("dialog", { name: "Snooze Conversation" }).getByRole("button", { name: "Tomorrow", exact: true }).click();
  await expect(page.getByText("Today · 2 archived · 1 snoozed")).toBeVisible();
  await page.keyboard.press("g");
  await page.keyboard.press("a");
  await expect(threadOptions(page).first()).toBeVisible();
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.keyboard.press("g");
  await page.keyboard.press("i");
  await expect(page.getByText("Today · 2 archived · 1 snoozed")).toBeVisible();
  await expect(page.locator(".inbox-plane")).toBeHidden();
  for (const viewport of [{ width: 1917, height: 1050 }, { width: 1180, height: 900 }, { width: 2560, height: 900 }, { width: 1000, height: 1000 }]) {
    await page.setViewportSize(viewport);
    await expect.poll(async () => page.locator(".inbox-zero").evaluate(pane => {
      const scene = pane.querySelector(".inbox-landscape")?.getBoundingClientRect();
      const bounds = pane.getBoundingClientRect();
      const header = document.querySelector(".thread-header");
      if (!header || getComputedStyle(header).borderBottomWidth !== "0px") return Infinity;
      return scene ? Math.max(
        Math.abs(bounds.left - document.querySelector(".sidebar")!.getBoundingClientRect().right),
        Math.abs(bounds.right - window.innerWidth),
        Math.abs(bounds.top - header.getBoundingClientRect().bottom),
        Math.abs(bounds.bottom - window.innerHeight),
        ...(["left", "right", "top", "bottom"] as const)
        .map(edge => Math.abs(bounds[edge] - scene[edge]))) : Infinity;
    })).toBeLessThan(1);
    await expect(page.locator(".inbox-vista")).toHaveCSS("mask-image", "none");
    await expect(page.locator('.inbox-landscape [data-orb] circle[clip-path]')).toBeInViewport({ ratio: 0.99 });
  }
});

async function mountInboxVista(page: import("@playwright/test").Page, scene: number, hour = "17") {
  await page.goto("/");
  await expect(threadOptions(page).first()).toBeVisible();
  // Playwright replaces the resource timing entries when it installs the clock.
  const paths = await page.evaluate(() => {
    const resources = performance.getEntriesByType("resource");
    const reactPath = resources.find(entry => new URL(entry.name).pathname.endsWith("/react.js"))!.name;
    const domPath = resources.find(entry => new URL(entry.name).pathname.endsWith("/react-dom_client.js"))!.name;
    return { reactPath, domPath };
  });
  await page.clock.setFixedTime(new Date(`2026-11-18T${hour}:00:00Z`));
  await page.evaluate(async ({ scene, reactPath, domPath }) => {
    const vistaPath = "/src/InboxVista.tsx";
    const [{ default: React }, { default: ReactDOM }, { InboxVista }] = await Promise.all([
      import(reactPath), import(domPath), import(vistaPath),
    ]);
    const fixture = document.createElement("div");
    fixture.id = "vista-fixture";
    document.body.append(fixture);
    ReactDOM.createRoot(fixture).render(React.createElement(InboxVista, { scene }));
  }, { scene, ...paths });
  return page.locator("#vista-fixture .inbox-landscape");
}

test("Inbox zero landscape picker cycles backdrops without replaying the celebration", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/");
  await page.getByRole("button", { name: "Hide Getting Started" }).click();
  const picker = page.getByRole("radiogroup", { name: "Inbox zero backdrop" });
  await expect(picker).toHaveCount(0);
  for (const remaining of [3, 2, 1]) {
    await expect(threadOptions(page)).toHaveCount(remaining);
    await threadOptions(page).first().click();
    await page.keyboard.press("e");
  }
  const dots = picker.getByRole("radio");
  const scene = page.locator(".inbox-landscape");
  await expect(dots).toHaveCount(10);
  const notice = page.locator(".toast").filter({ has: page.getByRole("button", { name: "Undo" }) });
  await expect(notice).toBeVisible();
  expect((await notice.boundingBox())!.y + (await notice.boundingBox())!.height).toBeLessThan((await picker.boundingBox())!.y);
  await expect(picker.getByRole("radio", { checked: true })).toHaveCount(1);
  await expect(page.locator(".inbox-plane")).toBeHidden();
  await picker.getByRole("radio", { name: "Lighthouse" }).click();
  await expect(scene.locator('[data-detail="lighthouse"]')).toBeVisible();
  await dots.nth(1).focus();
  for (let i = 2; i <= 11; i++) {
    await page.keyboard.press("ArrowRight");
    await expect(dots.nth(i % 10)).toBeFocused();
    await expect(dots.nth(i % 10)).toBeChecked();
    await expect(scene).toHaveAttribute("data-scene", String(i % 10));
  }
  await page.keyboard.press("ArrowLeft");
  await expect(dots.first()).toBeChecked();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByText("Today · 3 archived")).toBeVisible();
  await expect(page.locator(".inbox-plane")).toBeHidden();
  await page.keyboard.press("g");
  await page.keyboard.press("a");
  await expect(threadOptions(page).first()).toBeVisible();
  await expect(picker).toHaveCount(0);
  await page.keyboard.press("g");
  await page.keyboard.press("i");
  await expect(scene).toHaveAttribute("data-scene", "1");
  await expect(dots.nth(1)).toBeChecked();
  await page.setViewportSize({ width: 1000, height: 900 });
  await expect(dots.first()).toBeInViewport({ ratio: 1 });
  await expect(dots.last()).toBeInViewport({ ratio: 1 });
});

test("Inbox zero landscape Lighthouse sweeps from the lamp, pauses and keeps a still night with Reduce Motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const coast = await mountInboxVista(page, 1, "03");
  const beam = coast.locator("[data-beam]");
  await expect(beam).toBeVisible();
  const animations = () => coast.evaluate(el => el.getAnimations({ subtree: true }).map(a => a.playState));
  await expect.poll(animations).toHaveLength(21); // 16 stars, three wave groups, buoy and beam.
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect.poll(async () => new Set(await animations())).toEqual(new Set(["paused"]));
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { configurable: true, value: false });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect.poll(async () => new Set(await animations())).toEqual(new Set(["running"]));
  const [right, near, left] = await beam.evaluate(el => {
    const sweep = el.getAnimations()[0];
    sweep.pause();
    const inverse = el.closest<SVGGElement>("[data-detail]")!.getScreenCTM()!.inverse();
    return [0, .25, .5].map(progress => {
      sweep.currentTime = Number(sweep.effect!.getTiming().duration) * progress;
      const matrix = inverse.multiply((el as SVGGElement).getScreenCTM()!);
      return { x: matrix.e, y: matrix.f, reach: matrix.a, opacity: Number(getComputedStyle(el).opacity) };
    });
  });
  for (const position of [right, near, left]) {
    expect(position.x).toBeCloseTo(306, 1);
    expect(position.y).toBeCloseTo(272, 1);
  }
  expect(right.reach).toBeGreaterThan(.9);
  expect(left.reach).toBeLessThan(-.9);
  expect(near.opacity).toBeLessThan(.05);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect.poll(animations).toEqual([]);
  await expect(beam).toBeVisible();
  await expect(coast.locator(".landscape-birds, .coast-whale")).toHaveCount(0);
});

test("Inbox zero landscape Lighthouse rolls waves toward shore and lets the whale dive and return", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const coast = await mountInboxVista(page, 1);
  await expect(coast.locator(".vista-flock")).toBeVisible();
  const waves = await coast.locator(".coast-wave").evaluateAll(elements => elements.map(el => {
    const wave = el.getAnimations()[0];
    const { duration, delay } = wave.effect!.getTiming();
    const positions = [1.1, 1.6].map(fraction => {
      wave.currentTime = delay! + Number(duration) * fraction;
      return new DOMMatrix(getComputedStyle(el).transform).e;
    });
    return { delay, positions };
  }));
  expect(new Set(waves.map(wave => wave.delay)).size).toBe(3);
  for (const { positions } of waves) expect(positions[0] - positions[1]).toBeGreaterThan(20);
  const whale = coast.locator(".coast-whale");
  const visit = await whale.elementHandle();
  const [start, surface, dive] = await visit.evaluate(el => {
    const animations = el.getAnimations({ subtree: true });
    const back = el.querySelector(".coast-back")!;
    const plume = el.querySelector(".coast-spout")!;
    const samples = [0, .36, .95].map(fraction => {
      for (const a of animations) {
        const { duration, delay } = a.effect!.getTiming();
        a.currentTime = delay! + Number(duration) * fraction;
      }
      return { depth: new DOMMatrix(getComputedStyle(back).transform).f, mist: Number(getComputedStyle(plume).opacity) };
    });
    for (const a of animations) a.finish();
    return samples;
  });
  expect(start.depth).toBeGreaterThan(12);
  expect(surface.depth).toBeLessThan(2);
  expect(surface.mist).toBeGreaterThan(.95);
  expect(dive.depth).toBeGreaterThan(12);
  expect(dive.mist).toBeLessThan(.05);
  await expect.poll(() => visit.evaluate(el => el.isConnected)).toBe(false);
  await visit.dispose();
  expect(await whale.evaluate(el => el.getAnimations()[0].effect!.getTiming().delay)).toBeGreaterThanOrEqual(105_000);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect(whale).toHaveCSS("opacity", "0");
  await expect(coast.locator(".landscape-birds")).toBeVisible();
  await expect.poll(() => coast.evaluate(el => el.getAnimations({ subtree: true }).length)).toBe(0);
});

for (const [hour, phase] of [["17", "day"], ["23", "dusk"], ["03", "night"]]) {
  test(`Inbox zero landscape limits Desert Mesa motion at ${phase} and pauses when hidden`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const mesa = await mountInboxVista(page, 2, hour);
    await expect(mesa).toHaveAttribute("data-phase", phase);
    const animations = () => mesa.evaluate(svg => svg.getAnimations({ subtree: true })
      .map(a => `${(a as CSSAnimation).animationName} ${a.playState}`).sort());
    const names = await mesa.evaluate(svg => svg.getAnimations({ subtree: true }).map(a => (a as CSSAnimation).animationName).sort());
    const expected = ["mesa-gust"];
    if (phase !== "night") expected.push("vista-cross", "vista-soar", "vista-flap");
    if (phase !== "day") expected.push("vista-twinkle");
    if (phase === "night") expected.push("vista-streak");
    expect(new Set(names)).toEqual(new Set(expected));
    await expect.poll(animations).toEqual(names.map(name => `${name} running`));
    const setHidden = (hidden: boolean) => page.evaluate(hidden => {
      Object.defineProperty(document, "hidden", { configurable: true, value: hidden });
      document.dispatchEvent(new Event("visibilitychange"));
    }, hidden);
    await setHidden(true);
    await expect.poll(animations).toEqual(names.map(name => `${name} paused`));
    await setHidden(false);
    await expect.poll(animations).toEqual(names.map(name => `${name} running`));
    await page.emulateMedia({ reducedMotion: "reduce" });
    await expect.poll(animations).toEqual([]);
    await expect(mesa.locator(".vista-flock")).toBeHidden();
    if (phase === "night") {
      await expect(mesa.locator(".vista-meteor")).toHaveCSS("opacity", "0");
      await expect(mesa.locator(".landscape-birds")).toHaveCount(0);
    } else {
      await expect(mesa.locator(".landscape-birds")).toBeVisible();
    }
    await page.emulateMedia({ reducedMotion: "no-preference" });
    await expect.poll(animations).toEqual(names.map(name => `${name} running`));
    // Delayed animations have no active frame during the quiet interval.
    expect(await mesa.evaluate(svg => svg.getAnimations({ subtree: true })
      .every(a => (a as CSSAnimation).animationName === "vista-twinkle" || a.effect!.getComputedTiming().progress === null))).toBe(true);
  });
}

test("Inbox zero landscape keeps sending birds through the same open Mesa", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const mesa = await mountInboxVista(page, 2);
  const routes = new Set<string>();
  for (let pass = 0; pass < 8; pass++) {
    const group = await mesa.locator(".vista-flock").elementHandle();
    const timing = await group.evaluate(el => {
      const animations = el.getAnimations({ subtree: true });
      const bird = el.querySelector<SVGGElement>(".vista-flight")!;
      const { delay, duration } = bird.getAnimations()[0].effect!.getTiming();
      const positions = [.01, .3, .89].map(progress => {
        for (const a of animations) a.currentTime = delay! + Number(duration) * progress;
        return bird.getScreenCTM()!.e;
      });
      for (const a of animations) a.finish();
      return { delay: delay!, duration: Number(duration), positions };
    });
    const [start, middle, end] = timing.positions;
    routes.add(start < middle ? "right" : "left");
    expect(timing.delay).toBeGreaterThanOrEqual(pass ? 20_000 : 2000);
    expect(timing.delay).toBeLessThanOrEqual(pass ? 45_000 : 5000);
    expect(timing.duration).toBeGreaterThanOrEqual(12_000);
    expect(timing.duration).toBeLessThanOrEqual(22_000);
    expect((middle - start) * (end - middle)).toBeGreaterThan(0);
    await expect.poll(() => group.evaluate(el => el.isConnected)).toBe(false);
    await group.dispose();
  }
  expect(routes.size).toBe(2);
});

test("Inbox zero landscape birds cross the sky, dip below the recap and flap between glides", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const mesa = await mountInboxVista(page, 2);
  const [start, flap, glide, middle, end] = await mesa.locator(".vista-flock").evaluate(flock => {
    const flight = flock.getAnimations({ subtree: true });
    const wings = flock.querySelector(".vista-wings")!;
    const pane = flock.closest("svg")!.getBoundingClientRect();
    return [0, .14, .3, .5, .99].map(progress => {
      for (const a of flight) {
        a.pause();
        const { duration, delay } = a.effect!.getTiming();
        a.currentTime = delay! + Number(duration) * progress;
      }
      const bird = wings.getBoundingClientRect();
      return { x: (bird.x - pane.x) / pane.width, y: (bird.y - pane.y) / pane.height,
        lift: new DOMMatrix(getComputedStyle(wings).transform).d };
    });
  });
  expect(Math.min(start.x, end.x)).toBeLessThan(0);
  expect(Math.max(start.x, end.x)).toBeGreaterThan(1);
  expect(flap.lift).toBeLessThan(0);
  expect(glide.lift).toBeGreaterThan(0);
  expect(middle.x).toBeCloseTo(.5, 1);
  expect(middle.y).toBeGreaterThan(.38);
  expect(middle.y).toBeLessThan(.55);
});

test("Inbox zero landscape gusts pass from one rooted plant to the next", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const mesa = await mountInboxVista(page, 2);
  const brush = mesa.locator(".mesa-brush");
  await expect(brush).toHaveCount(2);
  const original = await brush.first().elementHandle();
  const plants = await brush.evaluateAll(elements => elements.map(element => {
    const plant = element as SVGGElement;
    const gust = plant.getAnimations()[0];
    const { delay, duration } = gust.effect!.getTiming();
    const { x, y, height } = plant.getBBox();
    const sample = (progress: number) => {
      gust.currentTime = delay! + Number(duration) * progress;
      const matrix = plant.getScreenCTM()!;
      return { tip: new DOMPoint(x, y).matrixTransform(matrix).x,
        root: new DOMPoint(x, y + height).matrixTransform(matrix).x };
    };
    const start = sample(0);
    const bend = sample(.18);
    gust.finish();
    return { delay: delay!, duration: Number(duration), movement: bend.tip - start.tip, drift: bend.root - start.root };
  }));
  const [first, second] = [...plants].sort((a, b) => a.delay - b.delay);
  expect(first.delay).toBeGreaterThanOrEqual(30_000);
  expect(first.delay).toBeLessThanOrEqual(90_000);
  expect(second.delay - first.delay).toBeGreaterThanOrEqual(500);
  expect(second.delay - first.delay + second.duration).toBeLessThanOrEqual(5000);
  for (const plant of plants) {
    expect(Math.abs(plant.drift)).toBeLessThan(.1);
    expect(Math.abs(plant.movement)).toBeGreaterThan(4);
  }
  expect(first.movement * second.movement).toBeGreaterThan(0);
  expect(first.movement > 0).toBe(first === plants[0]);
  await expect.poll(() => original.evaluate(el => el.isConnected)).toBe(false);
  await original.dispose();
  await expect(brush).toHaveCount(2);
});

test("Inbox zero landscape stars twinkle and occasional meteors fade as they cross the night sky", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const mesa = await mountInboxVista(page, 2, "03");
  const dots = mesa.locator('[data-star="dot"]');
  await expect(dots).toHaveCount(20);
  const shades = await dots.evaluateAll(nodes => nodes.map(node => getComputedStyle(node).fill));
  expect(new Set(shades).size).toBeGreaterThan(3);
  const glints = await mesa.locator(".vista-twinkle").evaluateAll(stars => stars.map(star => {
    const pulse = star.getAnimations()[0];
    pulse.pause();
    const { duration, delay } = pulse.effect!.getTiming();
    const sample = (fraction: number) => {
      pulse.currentTime = delay! + Number(duration) * fraction;
      const { x, y, width, height } = star.getBoundingClientRect();
      return { x: x + width / 2, y: y + height / 2, width, opacity: Number(getComputedStyle(star).opacity) };
    };
    return { kind: star.parentElement!.getAttribute("data-star"), delay,
      // Sample a complete cycle after the initial negative offsets.
      resting: sample(1.72), still: sample(1.95), bright: sample(2.13) };
  }));
  expect(glints).toHaveLength(16);
  expect(new Set(glints.map(g => g.delay)).size).toBe(glints.length);
  for (const { kind, resting, still, bright } of glints) {
    expect(still).toEqual(resting);
    expect(bright.opacity - resting.opacity).toBeGreaterThan(.35);
    expect(bright.width / resting.width).toBeCloseTo(kind === "round" ? 1.15 : kind === "diamond" ? 1.24 : 1.3, 2);
    expect(bright.x).toBeCloseTo(resting.x, 2);
    expect(bright.y).toBeCloseTo(resting.y, 2);
  }
  for (const width of [600, 1200, 1500, 1920]) {
    await page.setViewportSize({ width, height: 600 });
    const meteor = await mesa.locator(".vista-meteor").elementHandle();
    const { delay, duration, samples } = await meteor.evaluate(el => {
      const flight = el.getAnimations()[0];
      const { delay, duration } = flight.effect!.getTiming();
      const samples = [-.01, .55, .99].map(fraction => {
        flight.currentTime = delay! + Number(duration) * fraction;
        const head = el.querySelector("circle")!.getBoundingClientRect();
        const sky = el.closest("svg")!.getBoundingClientRect();
        return { opacity: Number(getComputedStyle(el).opacity), x: (head.x - sky.x) / sky.width, y: (head.y - sky.y) / sky.height };
      });
      flight.finish();
      return { delay: delay!, duration: Number(duration), samples };
    });
    expect(delay).toBeGreaterThanOrEqual(60_000);
    expect(delay + duration).toBeLessThanOrEqual(180_000);
    const [start, middle, end] = samples;
    expect(start.opacity).toBe(0);
    expect(middle.opacity).toBeGreaterThan(.7);
    expect(end.opacity).toBeLessThan(.1);
    expect(Math.abs(end.x - start.x)).toBeGreaterThan(.1);
    expect(end.y).toBeGreaterThan(start.y);
    expect(middle.x).toBeGreaterThan(0);
    expect(middle.x).toBeLessThan(1);
    expect(middle.y).toBeGreaterThan(0);
    expect(middle.y).toBeLessThan(.45);
    await expect.poll(() => meteor.evaluate(el => el.isConnected)).toBe(false);
    await meteor.dispose();
  }
});

test("Inbox zero landscape Lake & Canoe glides, paddles and pauses between fish visits", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const lake = await mountInboxVista(page, 4);
  await expect(lake.locator(".lake-fish")).toHaveCSS("opacity", "0");
  const sample = (selector: string, fractions: number[]) => lake.locator(selector).first().evaluate((node, times) => {
    const motion = node.getAnimations()[0];
    const { delay, duration } = motion.effect!.getTiming();
    return times.map(time => {
      motion.currentTime = delay! + Number(duration) * time;
      const style = getComputedStyle(node);
      const { a, b, e, f } = new DOMMatrix(style.transform);
      return { scale: a, turn: b, x: e, y: f, opacity: Number(style.opacity) };
    });
  }, fractions);
  const [left, right] = await sample(".lake-canoe", [0, .48]);
  expect(right.x - left.x).toBeGreaterThan(35);
  const [reach, pull] = await sample(".lake-paddle", [.08, .22]);
  expect(reach.turn).toBeLessThan(0);
  expect(pull.turn).toBeGreaterThan(0);
  const [wake, rest] = await sample(".lake-wake", [.25, .6]);
  expect(wake.opacity).toBeGreaterThan(.8);
  expect(rest.opacity).toBe(0);
  // Glints start with negative delays. Sample the next full cycle.
  const [dim, bright] = await sample(".lake-glint", [1, 1.46]);
  expect(bright.scale).toBeGreaterThan(dim.scale);
  expect(bright.opacity).toBeGreaterThan(dim.opacity);

  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect.poll(() => lake.evaluate(svg => svg.getAnimations({ subtree: true }).every(a => a.playState === "paused"))).toBe(true);
  await page.evaluate(() => {
    Reflect.deleteProperty(document, "hidden");
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect.poll(() => lake.evaluate(svg => svg.getAnimations({ subtree: true }).every(a => a.playState === "running"))).toBe(true);
  const [rise, peak, dive, gone] = await sample(".lake-fish", [.04, .16, .28, .4]);
  expect(rise.x).toBeLessThan(peak.x);
  expect(dive.x).toBeGreaterThan(peak.x);
  expect(peak.y).toBeLessThan(Math.min(rise.y, dive.y) - 10);
  expect(peak.opacity).toBe(1);
  expect(gone.opacity).toBe(0);
  const [early, splash, fading] = await sample(".lake-splash", [.2, .36, .92]);
  expect(early.opacity).toBe(0);
  expect(fading.scale).toBeGreaterThan(splash.scale);
  expect(fading.opacity).toBeLessThan(splash.opacity);
  const ring = lake.locator(".lake-splash");
  await ring.evaluate(el => el.getAnimations()[0].finish());
  await expect.poll(() => ring.evaluate(el => el.getAnimations()[0]?.effect?.getTiming().delay ?? 0)).toBeGreaterThanOrEqual(65_000);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect.poll(() => lake.evaluate(svg => svg.getAnimations({ subtree: true }).length)).toBe(0);
  await expect(lake.locator(".landscape-birds")).toBeVisible();
  await expect(lake.locator(".lake-canoe")).toBeVisible();
  for (const detail of ["fish", "splash", "spray", "wake"]) {
    await expect(lake.locator(`.lake-${detail}`)).toHaveCSS("opacity", "0");
  }
});

test("Inbox zero landscape Lake & Canoe mirrors a shooting star and renews the pair together", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const lake = await mountInboxVista(page, 4, "03");
  const streaks = lake.locator(".vista-meteor");
  await expect(streaks).toHaveCount(2);
  const [sky, water] = await streaks.evaluateAll(nodes => nodes.map(node => {
    const animation = node.getAnimations()[0];
    const { delay, duration } = animation.effect!.getTiming();
    const [start, end] = [.25, .65].map(time => {
      animation.currentTime = delay! + Number(duration) * time;
      return node.querySelector("circle")!.getBoundingClientRect().toJSON();
    });
    return { delay, start, end };
  }));
  expect(water.delay).toBe(sky.delay);
  expect(sky.end.y).toBeGreaterThan(sky.start.y);
  expect(water.end.y).toBeLessThan(water.start.y);
  expect(water.end.x).toBeCloseTo(sky.end.x, 0);
  const reflection = await streaks.last().elementHandle();
  await streaks.first().evaluate(el => el.getAnimations()[0].finish());
  await expect.poll(() => reflection.evaluate(el => el.isConnected)).toBe(false);
  await reflection.dispose();
  await expect(streaks).toHaveCount(2);
});

for (const [hour, phase] of [["17", "day"], ["23", "dusk"], ["03", "night"]]) {
  test(`Inbox zero landscape limits Snowy Village motion at ${phase} and pauses when hidden`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const village = await mountInboxVista(page, 7, hour);
    await expect(village).toHaveAttribute("data-phase", phase);
    const animations = () => village.evaluate(svg => svg.getAnimations({ subtree: true })
      .map(a => `${(a as CSSAnimation).animationName} ${a.playState}`).sort());
    const names = await village.evaluate(svg => svg.getAnimations({ subtree: true }).map(a => (a as CSSAnimation).animationName).sort());
    const expected = ["village-snowfall", "village-smoke-rise"];
    if (phase !== "day") expected.push("vista-twinkle", "village-lamp");
    if (phase === "night") expected.push("vista-streak");
    expect(new Set(names)).toEqual(new Set(expected));
    await expect.poll(animations).toEqual(names.map(name => `${name} running`));
    const setHidden = (hidden: boolean) => page.evaluate(hidden => {
      Object.defineProperty(document, "hidden", { configurable: true, value: hidden });
      document.dispatchEvent(new Event("visibilitychange"));
    }, hidden);
    await setHidden(true);
    await expect.poll(animations).toEqual(names.map(name => `${name} paused`));
    await setHidden(false);
    await expect.poll(animations).toEqual(names.map(name => `${name} running`));
    await page.emulateMedia({ reducedMotion: "reduce" });
    await expect.poll(animations).toEqual([]);
    await expect(village.locator(".village-snow").first()).toBeVisible();
    await expect(village.locator(".village-smoke-static").first()).toBeVisible();
    await expect(village.locator(".village-smoke-plume").first()).toBeHidden();
    if (phase !== "day") {
      const opacities = await village.locator(".village-window-lit").evaluateAll(nodes =>
        nodes.map(node => Number(getComputedStyle(node).opacity)));
      expect(opacities.every(opacity => opacity === 1)).toBe(true);
    }
    if (phase === "night") {
      await expect(village.locator(".vista-meteor")).toHaveCSS("opacity", "0");
    }
  });
}

test("Inbox zero landscape Snowy Village snow drifts, smoke rises and lights and meteors recur", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const village = await mountInboxVista(page, 7, "03");
  const snow = await village.locator(".village-snow").evaluateAll(layers => layers.map(layer => {
    const fall = layer.getAnimations()[0];
    const { duration, delay } = fall.effect!.getTiming();
    const ys = [1.2, 1.8].map(fraction => {
      fall.currentTime = delay! + Number(duration) * fraction;
      return new DOMMatrix(getComputedStyle(layer).transform).f;
    });
    return { duration, delay, ys };
  }));
  expect(snow).toHaveLength(4);
  expect(new Set(snow.map(layer => layer.duration)).size).toBe(4);
  expect(new Set(snow.map(layer => layer.delay)).size).toBe(4);
  for (const { ys } of snow) expect(ys[1] - ys[0]).toBeGreaterThan(20);

  const smoke = await village.locator(".village-smoke").first().evaluate(puff => {
    const rise = puff.getAnimations()[0];
    const { duration, delay } = rise.effect!.getTiming();
    const samples = [2.1, 2.7].map(fraction => {
      rise.currentTime = delay! + Number(duration) * fraction;
      const matrix = new DOMMatrix(getComputedStyle(puff).transform);
      return { y: matrix.f, scale: Math.hypot(matrix.a, matrix.b) };
    });
    return samples;
  });
  expect(smoke[1].y).toBeLessThan(smoke[0].y);
  expect(smoke[1].scale).toBeGreaterThan(smoke[0].scale);

  const glow = village.locator(".village-window-glow");
  const firstWindow = await glow.getAttribute("data-window");
  const lampHandle = await glow.elementHandle();
  const opacities = await lampHandle.evaluate(el => {
    const lamp = el.getAnimations()[0];
    const { duration, delay } = lamp.effect!.getTiming();
    const values = [0, .5, 1].map(fraction => {
      lamp.currentTime = delay! + Number(duration) * fraction;
      return Number(getComputedStyle(el).opacity);
    });
    lamp.finish();
    return values;
  });
  expect(opacities[0]).toBeLessThan(.05);
  expect(opacities[1]).toBeGreaterThan(.95);
  expect(opacities[2]).toBeLessThan(.05);
  await expect.poll(() => lampHandle.evaluate(el => el.isConnected)).toBe(false);
  await lampHandle.dispose();
  await expect(glow).not.toHaveAttribute("data-window", firstWindow!);
  expect(await glow.evaluate(el => el.getAnimations()[0].effect!.getTiming().delay)).toBeGreaterThanOrEqual(14_000);

  const meteorHandle = await village.locator(".vista-meteor").elementHandle();
  const meteorSamples = await meteorHandle.evaluate(el => {
    const streak = el.getAnimations()[0];
    const { duration, delay } = streak.effect!.getTiming();
    const values = [-.01, .55, .99].map(fraction => {
      streak.currentTime = delay! + Number(duration) * fraction;
      return Number(getComputedStyle(el).opacity);
    });
    streak.finish();
    return values;
  });
  expect(meteorSamples[0]).toBe(0);
  expect(meteorSamples[1]).toBeGreaterThan(.7);
  expect(meteorSamples[2]).toBeLessThan(.1);
  await expect.poll(() => meteorHandle.evaluate(el => el.isConnected)).toBe(false);
  await meteorHandle.dispose();
  expect(await village.locator(".vista-meteor").evaluate(el => el.getAnimations()[0].effect!.getTiming().delay)).toBeGreaterThanOrEqual(60_000);
});

for (const [hour, phase] of [["17", "day"], ["23", "dusk"], ["03", "night"]]) {
  test(`Inbox zero landscape limits Pine Forest motion at ${phase} and pauses when hidden`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const forest = await mountInboxVista(page, 3, hour);
    await expect(forest).toHaveAttribute("data-phase", phase);
    const animations = () => forest.evaluate(svg => svg.getAnimations({ subtree: true })
      .map(a => `${(a as CSSAnimation).animationName} ${a.playState}`).sort());
    const names = await forest.evaluate(svg => svg.getAnimations({ subtree: true }).map(a => (a as CSSAnimation).animationName).sort());
    const expected = ["forest-sway"];
    if (phase !== "night") expected.push("forest-leaf-fall", "forest-leaf-flutter");
    if (phase !== "day") expected.push("vista-twinkle", "forest-firefly-drift", "forest-gather");
    expect(new Set(names)).toEqual(new Set(expected));
    await expect.poll(animations).toEqual(names.map(name => `${name} running`));
    const setHidden = (hidden: boolean) => page.evaluate(hidden => {
      Object.defineProperty(document, "hidden", { configurable: true, value: hidden });
      document.dispatchEvent(new Event("visibilitychange"));
    }, hidden);
    await setHidden(true);
    await expect.poll(animations).toEqual(names.map(name => `${name} paused`));
    await setHidden(false);
    await expect.poll(animations).toEqual(names.map(name => `${name} running`));
    await page.emulateMedia({ reducedMotion: "reduce" });
    await expect.poll(animations).toEqual([]);
    await expect(forest.locator(".forest-pine").first()).toBeVisible();
    await expect(forest.locator(".forest-leaves")).toBeHidden();
    await expect(forest.locator(".forest-gathering")).toBeHidden();
    if (phase !== "day") {
      await expect(forest.locator(".forest-firefly")).toHaveCount(9);
      for (let i = 0; i < 9; i++) {
        await expect(forest.locator(".forest-firefly").nth(i)).toBeVisible();
      }
    }
  });
}

test("Inbox zero landscape Pine Forest sways trees and drops leaves", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const day = await mountInboxVista(page, 3, "17");
  const pineData = await day.locator(".forest-pine").evaluateAll(pines => pines.map(el => {
    const sway = el.getAnimations()[0];
    const { duration, delay } = sway.effect!.getTiming();
    sway.currentTime = delay! + Number(duration) * .22;
    return { delay: delay!, skew: new DOMMatrix(getComputedStyle(el).transform).c };
  }));
  expect(pineData).toHaveLength(10);
  expect(new Set(pineData.map(p => p.delay)).size).toBe(10);
  for (const pine of pineData) expect(Math.abs(pine.skew)).toBeGreaterThan(.01);

  const downwindIndex = pineData[0].delay < pineData[pineData.length - 1].delay ? pineData.length - 1 : 0;
  const firstPineHandle = await day.locator(".forest-pine").nth(downwindIndex).elementHandle();
  await firstPineHandle.evaluate(el => el.getAnimations()[0].finish());
  await expect.poll(() => firstPineHandle.evaluate(el => el.isConnected)).toBe(false);
  await firstPineHandle.dispose();
  const nextDelays = await day.locator(".forest-pine").evaluateAll(pines => pines.map(el => el.getAnimations()[0].effect!.getTiming().delay!));
  expect(Math.min(...nextDelays)).toBeGreaterThanOrEqual(14_000);

  const leafGroup = await day.locator(".forest-leaves").elementHandle();
  const leafSamples = await leafGroup.evaluate(group => {
    const falls = [...group.querySelectorAll(".forest-leaf-fall")];
    const lastFall = falls[falls.length - 1];
    const flutter = lastFall.querySelector(".forest-leaf-flutter")!;
    const fallAnim = lastFall.getAnimations()[0];
    const flutterAnim = flutter.getAnimations()[0];
    const { duration, delay } = fallAnim.effect!.getTiming();
    const values = [.15, .85].map(fraction => {
      fallAnim.currentTime = delay! + Number(duration) * fraction;
      flutterAnim.currentTime = delay! + Number(duration) * fraction;
      return {
        y: new DOMMatrix(getComputedStyle(lastFall).transform).f,
        flutter: getComputedStyle(flutter).transform,
      };
    });
    fallAnim.finish();
    return values;
  });
  expect(leafSamples[1].y - leafSamples[0].y).toBeGreaterThan(50);
  expect(leafSamples[1].flutter).not.toBe(leafSamples[0].flutter);
  await expect.poll(() => leafGroup.evaluate(el => el.isConnected)).toBe(false);
  await leafGroup.dispose();
  expect(await day.locator(".forest-leaf-fall").first().evaluate(el => el.getAnimations()[0].effect!.getTiming().delay)).toBeGreaterThanOrEqual(14_000);
});

test("Inbox zero landscape Pine Forest drifts and gathers fireflies at dusk", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const dusk = await mountInboxVista(page, 3, "23");
  const fireflySamples = await dusk.locator(".forest-firefly").evaluateAll(flies => flies.map(el => {
    const drift = el.getAnimations()[0];
    const { duration, delay } = drift.effect!.getTiming();
    const values = [2.0, 2.24].map(fraction => {
      drift.currentTime = delay! + Number(duration) * fraction;
      return {
        opacity: Number(getComputedStyle(el).opacity),
        transform: getComputedStyle(el).transform,
      };
    });
    return { duration, delay, values };
  }));
  expect(fireflySamples).toHaveLength(9);
  expect(new Set(fireflySamples.map(f => f.duration)).size).toBe(9);
  for (const { values } of fireflySamples) {
    expect(values[1].opacity).toBeGreaterThan(values[0].opacity + .3);
    expect(values[1].transform).not.toBe(values[0].transform);
  }

  const gatherGroup = await dusk.locator(".forest-gathering").elementHandle();
  const gatherSamples = await gatherGroup.evaluate(group => {
    const flies = [...group.querySelectorAll(".forest-gather-fly")];
    const lastFly = flies[flies.length - 1];
    const gather = lastFly.getAnimations()[0];
    const { duration, delay } = gather.effect!.getTiming();
    const values = [0, .24, 1].map(fraction => {
      gather.currentTime = delay! + Number(duration) * fraction;
      return {
        opacity: Number(getComputedStyle(lastFly).opacity),
        x: new DOMMatrix(getComputedStyle(lastFly).transform).e,
      };
    });
    gather.finish();
    return values;
  });
  expect(gatherSamples[0].opacity).toBeLessThan(.05);
  expect(gatherSamples[1].opacity).toBeGreaterThan(.95);
  expect(gatherSamples[2].opacity).toBeLessThan(.05);
  expect(Math.abs(gatherSamples[1].x - gatherSamples[0].x)).toBeGreaterThan(20);
  await expect.poll(() => gatherGroup.evaluate(el => el.isConnected)).toBe(false);
  await gatherGroup.dispose();
  expect(await dusk.locator(".forest-gather-fly").first().evaluate(el => el.getAnimations()[0].effect!.getTiming().delay)).toBeGreaterThanOrEqual(75_000);
});

for (const [hour, phase] of [["17", "day"], ["23", "dusk"], ["03", "night"]]) {
  test(`Inbox zero landscape limits Prairie Barn motion at ${phase} and pauses when hidden`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const prairie = await mountInboxVista(page, 5, hour);
    await expect(prairie).toHaveAttribute("data-phase", phase);
    const animations = () => prairie.evaluate(svg => svg.getAnimations({ subtree: true })
      .map(a => `${(a as CSSAnimation).animationName} ${a.playState}`).sort());
    const names = await prairie.evaluate(svg => svg.getAnimations({ subtree: true }).map(a => (a as CSSAnimation).animationName).sort());
    const expected = ["prairie-spin", "prairie-gust", "prairie-front-pass", "prairie-rain-drift", "prairie-lightning-flash"];
    if (phase !== "night") expected.push("vista-cross", "vista-soar", "vista-flap");
    if (phase !== "day") expected.push("vista-twinkle");
    expect(new Set(names)).toEqual(new Set(expected));
    await expect.poll(animations).toEqual(names.map(name => `${name} running`));
    const setHidden = (hidden: boolean) => page.evaluate(hidden => {
      Object.defineProperty(document, "hidden", { configurable: true, value: hidden });
      document.dispatchEvent(new Event("visibilitychange"));
    }, hidden);
    await setHidden(true);
    await expect.poll(animations).toEqual(names.map(name => `${name} paused`));
    await setHidden(false);
    await expect.poll(animations).toEqual(names.map(name => `${name} running`));
    await page.emulateMedia({ reducedMotion: "reduce" });
    await expect.poll(animations).toEqual([]);
    await expect(prairie.locator(".prairie-wheel")).toBeVisible();
    await expect(prairie.locator(".prairie-grass").first()).toBeVisible();
    await expect(prairie.locator(".vista-flock")).toBeHidden();
    await expect(prairie.locator(".prairie-front-group")).toBeHidden();
    if (phase === "night") {
      await expect(prairie.locator(".landscape-birds")).toHaveCount(0);
    } else {
      await expect(prairie.locator(".landscape-birds")).toBeVisible();
    }
  });
}

test("Inbox zero landscape Prairie Barn turns the windmill, bends grasses and rolls a weather front", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const prairie = await mountInboxVista(page, 5, "17");

  const wheelTransforms = await prairie.locator(".prairie-wheel").evaluate(el => {
    const spin = el.getAnimations()[0];
    const duration = Number(spin.effect!.getTiming().duration);
    return [.1, .6].map(fraction => {
      spin.currentTime = duration * fraction;
      return getComputedStyle(el).transform;
    });
  });
  expect(wheelTransforms[1]).not.toBe(wheelTransforms[0]);

  const grassData = await prairie.locator(".prairie-grass").evaluateAll(stalks => stalks.map(el => {
    const gust = el.getAnimations()[0];
    const { duration, delay } = gust.effect!.getTiming();
    gust.currentTime = delay! + Number(duration) * .2;
    return { delay: delay!, skew: new DOMMatrix(getComputedStyle(el).transform).c };
  }));
  expect(grassData).toHaveLength(13);
  expect(new Set(grassData.map(g => g.delay)).size).toBeGreaterThan(1);
  for (const stalk of grassData) expect(Math.abs(stalk.skew)).toBeGreaterThan(.02);

  const downwindIndex = grassData[3].delay < grassData[grassData.length - 1].delay ? grassData.length - 1 : 3;
  const firstStalkHandle = await prairie.locator(".prairie-grass").nth(downwindIndex).elementHandle();
  await firstStalkHandle.evaluate(el => el.getAnimations()[0].finish());
  await expect.poll(() => firstStalkHandle.evaluate(el => el.isConnected)).toBe(false);
  await firstStalkHandle.dispose();
  const nextDelays = await prairie.locator(".prairie-grass").evaluateAll(stalks => stalks.map(el => el.getAnimations()[0].effect!.getTiming().delay!));
  expect(Math.min(...nextDelays)).toBeGreaterThanOrEqual(16_000);

  const frontHandle = await prairie.locator(".prairie-front").elementHandle();
  const frontSamples = await frontHandle.evaluate(el => {
    const pass = el.getAnimations()[0];
    const lightning = el.querySelector(".prairie-lightning")!.getAnimations()[0];
    const { duration, delay } = pass.effect!.getTiming();
    const values = [0, .36, .39, 1].map(fraction => {
      pass.currentTime = delay! + Number(duration) * fraction;
      lightning.currentTime = delay! + Number(duration) * fraction;
      return {
        opacity: Number(getComputedStyle(el).opacity),
        x: new DOMMatrix(getComputedStyle(el).transform).e,
        flash: Number(getComputedStyle(el.querySelector(".prairie-lightning")!).opacity),
      };
    });
    pass.finish();
    return values;
  });
  expect(frontSamples[0].opacity).toBeLessThan(.05);
  expect(frontSamples[1].opacity).toBeGreaterThan(.95);
  expect(frontSamples[3].opacity).toBeLessThan(.05);
  expect(Math.abs(frontSamples[3].x - frontSamples[0].x)).toBeGreaterThan(40);
  expect(frontSamples[1].flash).toBeGreaterThan(.95);
  expect(frontSamples[2].flash).toBeLessThan(.05);
  await expect.poll(() => frontHandle.evaluate(el => el.isConnected)).toBe(false);
  await frontHandle.dispose();
  expect(await prairie.locator(".prairie-front").evaluate(el => el.getAnimations()[0].effect!.getTiming().delay)).toBeGreaterThanOrEqual(110_000);
});

test("Inbox zero landscape keeps the windmill wheel round and in frame as the pane changes shape", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const prairie = await mountInboxVista(page, 5);
  await expect.poll(() => prairie.evaluate(svg => svg.getAnimations({ subtree: true }).length)).toBe(0);
  const wheel = prairie.locator(".landscape-upright circle").first();
  for (const width of [600, 1200, 1500, 1920]) {
    await page.setViewportSize({ width, height: 600 });
    await expect(wheel).toBeInViewport({ ratio: 0.99 });
    const difference = await wheel.evaluate(element => {
      const bounds = element.getBoundingClientRect();
      return Math.abs(bounds.width - bounds.height);
    });
    expect(difference).toBeLessThan(1);
  }
});

test("keeps the active newest message in view as earlier expanded messages load", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("complementary", { name: "Conversation context" })).toBeVisible();
  await page.evaluate(async () => {
    const resources = performance.getEntriesByType("resource");
    const reactPath = resources.find((entry) => new URL(entry.name).pathname.endsWith("/react.js"))!.name;
    const domPath = resources.find((entry) => new URL(entry.name).pathname.endsWith("/react-dom_client.js"))!.name;
    const [
      { default: React },
      { default: ReactDOM },
      { MessageCard },
      { useReaderState },
      { useReaderMessageBodies },
      { mailClient },
    ] = await Promise.all([
      import(reactPath),
      import(domPath),
      import("/src/MessageCard.tsx"),
      import("/src/useReaderState.ts"),
      import("/src/useReaderMessageBodies.ts"),
      import("/src/data/client.ts"),
    ]);

    const threadId = "long-scroll-thread";
    const count = 20;
    const messages = Array.from({ length: count }, (_, index) => ({
      id: `m${index}`,
      threadId,
      sender: `Sender ${index} <sender${index}@example.com>`,
      recipients: ["me@example.com"],
      sentAt: new Date(Date.UTC(2026, 0, 1, index)).toISOString(),
      bodyHtml: "",
      bodyText: "",
      bodyPending: true,
      unread: true,
      attachments: [],
    }));
    const headers = {
      thread: {
        id: threadId,
        providerThreadId: threadId,
        subject: "Long thread",
        snippet: "",
        participants: [],
        lastMessageAt: messages[count - 1].sentAt,
        lastReceivedAt: messages[count - 1].sentAt,
        unread: true,
        starred: false,
        archived: false,
        trashed: false,
        labels: ["INBOX"],
        accountId: "me@example.com",
        summary: null,
        summaryGeneratedAt: null,
        summaryRevision: null,
        hasAttachments: false,
      },
      messages,
    };

    const resolvers = new Map<string, (body: { bodyHtml: string; bodyText: string }) => void>();
    mailClient.getReaderMessageBody = (_tid: string, messageId: string) =>
      new Promise((resolve) => { resolvers.set(messageId, resolve); });

    const orderedIds = messages.map((m) => m.id).reverse();
    const resolveMessage = (id: string) => {
      const resolve = resolvers.get(id);
      if (!resolve) return false;
      resolvers.delete(id);
      resolve({
        bodyHtml: `<div style="height:500px;padding:12px"><p>Loaded body for ${id}</p></div>`,
        bodyText: `Loaded body for ${id}`,
      });
      return true;
    };

    (window as unknown as Record<string, unknown>).__longThreadTest = {
      resolveMessage,
      hasResolver: (id: string) => resolvers.has(id),
    };

    const noop = () => {};
    function Fixture() {
      const { detail, outcomes } = useReaderMessageBodies(headers, orderedIds);
      const displayedMessages = React.useMemo(() => detail?.messages ?? [], [detail]);
      const reader = useReaderState({
        selectedThreadId: threadId,
        detail: headers,
        displayedMessages,
        composerOpen: false,
      });
      return React.createElement(
        "section",
        { className: "reader", id: "long-thread-fixture", style: { position: "fixed", inset: "0", zIndex: "9999", height: "600px" } },
        React.createElement(
          "div",
          { className: "message-stack", ref: reader.attachMessageStack, style: { flex: "1 1 auto" } },
          displayedMessages.map((message: { id: string }, index: number) =>
            React.createElement(MessageCard, {
              key: message.id,
              message,
              bodyError: outcomes.get(message.id)?.error,
              index,
              isLatest: index === displayedMessages.length - 1,
              isExpanded: true,
              isActive: (reader.activeMessageId ?? reader.latestDisplayedMessageId) === message.id,
              accounts: [],
              queuedItem: undefined,
              loadRemoteImages: false,
              theme: "light",
              fontScale: 1,
              fontFamily: "system",
              onActivate: (id: string) => {
                reader.activeMessageIdRef.current = id;
                reader.setActiveMessageId(id);
              },
              onToggle: noop,
              onRegisterNode: (id: string, isLatest: boolean, node: HTMLElement | null) => {
                if (isLatest) reader.latestMessageRef.current = node;
                if (node) reader.messageRefs.current.set(id, node);
                else reader.messageRefs.current.delete(id);
              },
              onImageClick: noop,
              onNotice: noop,
            }),
          ),
        ),
      );
    }

    const host = document.createElement("div");
    document.body.append(host);
    ReactDOM.createRoot(host).render(React.createElement(Fixture));
  });

  const latestCard = page.locator('#long-thread-fixture [data-message-id="m19"]');
  const stack = page.locator("#long-thread-fixture .message-stack");
  await expect(latestCard).toBeVisible();

  const waitAndResolve = async (id: string) => {
    await expect.poll(() => page.evaluate((mid) => (window as unknown as { __longThreadTest: { hasResolver(id: string): boolean } }).__longThreadTest.hasResolver(mid), id)).toBe(true);
    await page.evaluate((mid) => (window as unknown as { __longThreadTest: { resolveMessage(id: string): boolean } }).__longThreadTest.resolveMessage(mid), id);
  };

  const latestOffsetFromStackTop = async () => page.evaluate(() => {
    const scroller = document.querySelector("#long-thread-fixture .message-stack")!;
    const card = document.querySelector('#long-thread-fixture [data-message-id="m19"]')!;
    const padding = parseFloat(getComputedStyle(scroller).scrollPaddingTop) || 0;
    return card.getBoundingClientRect().top - (scroller.getBoundingClientRect().top + padding);
  });

  // Resolve the newest active message first.
  await waitAndResolve("m19");
  await expect(latestCard.locator("iframe.message-body")).toHaveCount(1);
  await expect.poll(latestOffsetFromStackTop).toBeLessThanOrEqual(4);
  await expect.poll(latestOffsetFromStackTop).toBeGreaterThanOrEqual(-4);

  // While still pinned, resolve earlier messages m18..m10 and confirm m19 stays at the top.
  for (let index = 18; index >= 10; index -= 1) {
    await waitAndResolve(`m${index}`);
    await expect(page.locator(`#long-thread-fixture [data-message-id="m${index}"] iframe.message-body`)).toHaveCount(1);
    await expect.poll(async () => Math.abs(await latestOffsetFromStackTop())).toBeLessThanOrEqual(4);
  }

  // Click the newest card header to simulate user interaction releasing the open pin.
  await latestCard.locator(".message-expanded-header").click();
  const offsetAfterClick = await latestOffsetFromStackTop();

  // Resolve the remaining earlier messages m9..m0 and confirm m19 does not drift backwards.
  for (let index = 9; index >= 0; index -= 1) {
    await waitAndResolve(`m${index}`);
    await expect(page.locator(`#long-thread-fixture [data-message-id="m${index}"] iframe.message-body`)).toHaveCount(1);
    await expect.poll(async () => Math.abs((await latestOffsetFromStackTop()) - offsetAfterClick)).toBeLessThanOrEqual(4);
  }

  expect(await stack.evaluate((el) => el.scrollTop)).toBeGreaterThan(2000);
});

test("Main and Starred show the selected email in a long conversation", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByTestId("message-body")).toBeVisible();
  await page.evaluate(async () => {
    const { mailClient } = await import("/src/data/client.ts");
    const getThread = mailClient.getThread.bind(mailClient);
    mailClient.getThread = async (id: string) => {
      const detail = await getThread(id);
      if (id !== "roadmap") return detail;
      const messages = Array.from({ length: 16 }, (_, index) => ({
        ...detail.messages[0], id: `letter-${index}`, bodyHtml: "<p>Project update</p>".repeat(40),
      }));
      return { ...detail, messages };
    };
    localStorage.setItem("threestrands.readerPresentation", JSON.stringify([{
      threadId: "roadmap", latestMessageId: "letter-15", activeMessageId: "letter-13",
      expanded: Array.from({ length: 16 }, (_, index) => [`letter-${index}`, true]),
    }]));
  });
  const row = threadOptions(page).filter({ hasText: "Phase 1: read and triage" });
  const selected = page.locator('.message-active[data-message-id="letter-13"]');
  await row.click();
  await expect(selected).toBeInViewport();
  await threadOptions(page).filter({ hasText: "Welcome to ThreeStrands" }).click();
  await expect(selected).toHaveCount(0);
  // Keep Welcome selected across the tab switch so the row click opens the thread.
  await page.keyboard.press("s");
  const welcome = threadOptions(page).filter({ hasText: "Welcome to ThreeStrands" });
  await expect(welcome.locator(".starred")).toBeVisible();
  // A previous scroll in an earlier email must not override the selection from Main.
  await page.evaluate(() => {
    localStorage.setItem("threestrands.readingPositions", JSON.stringify([{
      threadId: "roadmap", latestMessageId: "letter-15",
      anchor: { messageId: "letter-2", offset: 150 }, savedAt: Date.now(),
    }]));
  });
  await page.getByRole("tab", { name: /^Starred/ }).click();
  await expect(welcome).toHaveAttribute("aria-selected", "true");
  await expect(row).toHaveAttribute("aria-selected", "false");
  await row.click();
  await expect(selected).toBeInViewport();
});
