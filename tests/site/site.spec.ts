import { readFileSync } from "node:fs";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { publishedSections, sectionId } from "../../site/changelog";
import { DOC_SLUGS, headingId, renderDoc } from "../../site/docs";
import { shortcutGroups } from "../../src/shortcutCatalog";

const RELEASES = "https://github.com/oa-labs/ThreeStrands/releases/latest";
const LICENSE_URL = "https://github.com/oa-labs/ThreeStrands/blob/master/LICENSE";
const TOUR_SCENES = ["inbox", "split-inbox", "newsletter", "reply", "tasks", "goals", "today", "find-times", "calendar-week", "calendar-create", "notes", "notes-meeting", "meeting-prep", "notes-linked", "contacts", "files", "inbox-assistants", "meeting-recording"];
const { version } = JSON.parse(readFileSync(path.resolve("package.json"), "utf8")) as { version: string };

/** Walks the whole page so every lazy image and scroll-driven effect gets a chance to run. */
async function scrollThrough(page: Page) {
  await page.evaluate(async () => {
    for (const example of document.querySelectorAll<HTMLDetailsElement>(".showcase details")) example.open = true;
    const step = Math.max(200, Math.floor(window.innerHeight * 0.6));
    for (let y = 0; y < document.documentElement.scrollHeight; y += step) {
      window.scrollTo(0, y);
      await new Promise((resolve) => setTimeout(resolve, 60));
    }
    window.scrollTo(0, document.documentElement.scrollHeight);
  });
}

test.describe("links", () => {
  test("every download button points to the latest GitHub release", async ({ page }) => {
    await page.goto("./");
    const downloads = page.locator("a[data-download]");
    expect(await downloads.count()).toBeGreaterThanOrEqual(3);
    for (const href of await downloads.evaluateAll((links) => links.map((link) => link.getAttribute("href")))) {
      expect(href).toBe(RELEASES);
    }
    await expect(page.getByRole("link", { name: "Download on GitHub" }).first()).toBeVisible();
  });

  test("external links never hand the opener to another site", async ({ page }) => {
    await page.goto("./");
    const unsafe = await page.locator('a[href^="http"]').evaluateAll((links) =>
      links.filter((link) => !(link.getAttribute("rel") ?? "").split(/\s+/).includes("noopener")).map((link) => link.outerHTML),
    );
    expect(unsafe).toEqual([]);
  });

  test("distinguishes waiting for a reply from completing promised work", async ({ page }) => {
    await page.goto("./");
    await expect(page.locator('[data-step="tasks"]')).toContainText("Only linked Waiting for Reply tasks close automatically");
    await expect(page.locator(".highlights")).toContainText("Waiting On");
    await expect(page.locator(".privacy-questions dt")).toHaveCount(4);
    const examples = page.locator(".showcase details");
    await expect(examples).toHaveCount(6);
    for (const example of await examples.all()) {
      await example.locator("summary").click();
      const image = example.locator("img");
      await image.scrollIntoViewIfNeeded();
      await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0);
      await expect(example.getByRole("link")).toHaveAttribute("href", /^docs\//);
    }
  });

  test("shows the app version from package.json", async ({ page }) => {
    await page.goto("./");
    await expect(page.locator(".badge")).toContainText(`v${version}`);
  });
});

test.describe("feature claims", () => {
  test("explains source availability and the restriction on competing products", async ({ page }) => {
    await page.goto("./");
    await expect(page.locator(".hero .fine-print")).toContainText("Source available");
    await expect(page.locator('meta[name="description"]')).toHaveAttribute("content", /source-available/);
    await expect(page.locator('meta[property="og:description"]')).toHaveAttribute("content", /source-available/);
    const privacy = page.locator("#privacy");
    await expect(privacy.getByRole("link", { name: "Inspect the source" })).toHaveAttribute("href", "https://github.com/oa-labs/ThreeStrands");
    await expect(privacy.getByRole("link", { name: "PolyForm Perimeter License 1.0.1" })).toHaveAttribute("href", LICENSE_URL);
    await expect(privacy).toContainText("personal or internal business use");
    await expect(privacy).toContainText("prohibits providing others with a competing product built from this software, even for free");
  });

  test("describes mail compatibility separately from calendars in copy and metadata", async ({ page }) => {
    await page.goto("./");
    await expect(page).toHaveTitle(/Gmail and IMAP/);
    for (const selector of ['meta[name="description"]', 'meta[property="og:description"]']) {
      await expect(page.locator(selector)).toHaveAttribute("content", /Gmail and IMAP/);
    }
    await expect(page.locator(".hero .fine-print")).toContainText("Gmail + IMAP · macOS · Windows + Linux experimental builds");
    const tour = page.locator("#features");
    await expect(tour).toContainText("Proton Mail through Proton Mail Bridge");
    await expect(tour).toContainText("Outlook.com and Microsoft 365 connect via IMAP/SMTP with Microsoft OAuth2");
    await expect(tour).toContainText("Google Calendar and Microsoft Calendar connect separately");
    await expect(tour).toContainText("with any supported mail account or on its own");
    await expect(tour).toContainText("CalDAV and CardDAV connections are not yet available");
    await expect(tour.locator('[data-step="inbox"]')).toContainText("Gmail and IMAP accounts");
    await expect(page.locator(".flow")).toHaveAttribute("aria-label", /Gmail or your IMAP\/SMTP server/);
    await expect(page.locator(".finale .fine-print")).toContainText("Gmail and IMAP/SMTP");
    await expect(page.locator("main")).not.toContainText(/Gmail today|Gmail is the only|every Gmail account/i);

    await page.getByRole("link", { name: "See account setup options" }).click();
    await expect(page).toHaveURL(/docs\/getting-started\.html#connect-gmail$/);
    for (const section of ["google-workspace-gmail", "gmail-with-an-app-password", "connect-google-calendar"]) {
      await expect(page.getByRole("heading").and(page.locator(`#${section}`))).toBeVisible();
    }
  });

  test("shows each ⌘ shortcut with Ctrl off Apple platforms", async ({ page }) => {
    await page.addInitScript(() => {
      Object.defineProperty(navigator, "platform", { get: () => "Win32" });
      Object.defineProperty(navigator, "userAgent", { get: () => "Mozilla/5.0 (Windows NT 10.0; Win64; x64)" });
    });
    await page.goto("./");
    await expect(page.locator(".details [data-mod-key]")).toHaveText("Ctrl D");
    await expect(page.locator("figcaption [data-mod-key]")).toHaveText("Ctrl K");
    await expect(page.locator('[data-key="mod+k"]')).toHaveAttribute("aria-label", "Ctrl K: Command palette");
  });

  test("keeps scheduled delivery ownership and missed-time requirements beside the feature", async ({ page }) => {
    await page.goto("./");
    const scheduled = page.locator("#send-later");
    await expect(scheduled.getByRole("heading")).toHaveText("Send Later");
    for (const claim of [
      "date, time, and timezone", "Reschedule or return to draft before sending starts",
      "With encrypted sync enabled, other computers can see the schedule and its last reported status",
      "Sends from the computer where you scheduled it", "ThreeStrands must be running",
      "awake, online, and authorized", "Missed times wait for your review", "another computer never takes over",
    ]) await expect(scheduled).toContainText(claim);
    await expect(page.locator('[data-step="reply"]')).toContainText("Send now includes a ten-second undo window");
    await expect(page.locator(".stamps")).toContainText("Missed scheduled sends wait for your review");
    await expect(page.locator("main")).not.toContainText(/every send gets|on every message/i);
  });

  test("explains AI activation, sharing choices, and reviewed actions", async ({ page }) => {
    await page.goto("./");
    const ai = page.locator(".ai");
    await expect(ai).toContainText("AI starts off. Set up your provider and key, then enable the features you want.");
    await expect(ai).toContainText("Proactive briefs are a separate opt-in");
    await expect(ai).toContainText("qualifying conversations are sent to your provider");
    await expect(ai).toContainText("Chat searches other mail only when you choose Search other mail. You select which readable attachments to share");
    await expect(ai).toContainText("Contact enrichment reviews correspondence with that person when you request it");
    await expect(ai).toContainText("You review and apply tasks, calendar events, contact changes, and drafts. You choose when to send.");
    await expect(ai).toContainText("estimated costs");
    await expect(ai).toContainText("optional fast model");
    await expect(ai).toContainText("subject, written text, and any goal you add when you click Review");
    await expect(ai).toContainText("What was sent shows exactly what went to your provider");
    await expect(ai).toContainText("Recipient fields, separately stored quoted history, and attachments are excluded");
    await expect(ai).toContainText("Inbox Assistants");
    await expect(ai).toContainText("Straitly");
    await expect(ai).not.toContainText("Web Research");
    await expect(ai).toContainText("Review suggested wording before applying it; revisions can be undone");
    for (const scene of ["thread-assist", "thread-chat"]) {
      const shot = ai.locator(`picture:has(img[src*="${scene}-"])`);
      await expect(shot).toHaveCount(1);
      expect(await shot.locator("img").getAttribute("alt")).toBeTruthy();
    }
  });

  test("includes saved contacts in encrypted export and sync without promising mail transfer", async ({ page }) => {
    await page.goto("./");
    const stamps = page.locator(".stamps");
    for (const title of ["Encrypted Settings Export", "Encrypted Sync"]) {
      const stamp = stamps.locator("li").filter({ has: page.getByRole("heading", { name: new RegExp(title) }) });
      await expect(stamp).toContainText("saved contacts");
    }
    const exportStamp = stamps.locator("li").filter({ has: page.getByRole("heading", { name: "Encrypted Settings Export", exact: true }) });
    await expect(exportStamp).toContainText("Mail, drafts, queued sends, and credentials stay behind");
    const sync = stamps.locator("li").filter({ has: page.getByRole("heading", { name: "Encrypted Sync", exact: true }) });
    await expect(sync).toContainText("Sync tasks, goals, saved contacts");
    await expect(sync).toContainText("Drafts travel through your Gmail or IMAP Drafts folder, attachments included");
    await expect(sync).not.toContainText("Sync drafts");
    // Notes sync but never travel in the settings export.
    await expect(page.locator("#privacy")).toContainText("Notes sync to your other devices too");
    await expect(page.locator("#privacy")).toContainText("Notes stay behind too; export them as Markdown");
    await expect(page.locator(".privacy-shot")).toContainText("ThreeStrands verifies senders’ DKIM signatures itself");
    await expect(sync).toContainText("Mail, attachment files, queued send payloads");
    await expect(sync).toContainText("Scheduled-send summaries share the account, subject, timing, sending computer, and last reported status");
    await expect(sync).toContainText("queued send payloads, and provider credentials stay on each device");
    await expect(sync).toContainText("Scheduled bodies, recipients, and attachments never sync");
    await expect(stamps.locator(".tag")).toHaveCount(0);
    await expect(stamps).not.toContainText(/\bbeta\b/i);
  });
});

test.describe("privacy", () => {
  test("makes no third-party requests, even after every lazy asset loads", async ({ page, baseURL }) => {
    const origin = new URL(baseURL!).origin;
    const foreign: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url());
      if (url.protocol.startsWith("http") && url.origin !== origin) foreign.push(request.url());
    });
    await page.goto("./");
    await scrollThrough(page);
    await page.waitForLoadState("networkidle");
    expect(foreign).toEqual([]);
  });
});

test.describe("images", () => {
  for (const mount of ["/", "/ThreeStrands/"]) {
    test(`the same build loads its assets and bounds images when hosted at ${mount}`, async ({ page, baseURL }) => {
      const server = new URL(baseURL!);
      const outsideMount: string[] = [];
      // Mount the production output at either URL, as Pages does when a
      // custom domain and the repository URL serve the same artifact.
      await page.route(`${server.origin}/**`, async (route) => {
        const requested = new URL(route.request().url());
        if (!requested.pathname.startsWith(mount)) {
          outsideMount.push(requested.pathname);
          await route.abort();
          return;
        }
        const asset = new URL(requested.pathname.slice(mount.length) + requested.search, server);
        await route.fulfill({ response: await route.fetch({ url: asset.href }) });
      });
      await page.goto(`${server.origin}${mount}`);
      // A missing stylesheet leaves SVGs at their intrinsic (gigantic) size.
      await expect(page.locator(".brand-mark")).toHaveCSS("width", "32px");
      await expect(page.locator("[data-theme-switch]")).toBeVisible();
      await scrollThrough(page);
      await expect.poll(() => page.locator("img").evaluateAll((images) =>
        images.filter((image) => image.getClientRects().length > 0 && (!image.complete || image.naturalWidth === 0)).length,
      )).toBe(0);
      const oversized = await page.locator("img").evaluateAll((images) =>
        images.filter((image) => image.getBoundingClientRect().width > document.documentElement.clientWidth)
          .map((image) => image.currentSrc),
      );
      expect(oversized).toEqual([]);
      await page.getByRole("navigation", { name: "Sections" }).getByRole("link", { name: "Workflows" }).click();
      await expect(page).toHaveURL(server.origin + mount + "workflows.html");
      await expect(page.locator("footer").getByRole("link", { name: "Roadmap" })).toHaveAttribute("href", "./#roadmap");
      await page.locator(".workflow-related a").first().click();
      expect(new URL(page.url()).pathname.startsWith(mount + "docs/")).toBe(true);
      await expect(page.locator("footer").getByRole("link", { name: "Roadmap" })).toHaveAttribute("href", "../#roadmap");
      await page.waitForLoadState("networkidle");
      await page.unrouteAll({ behavior: "wait" });
      expect(outsideMount).toEqual([]);
    });
  }

  test("every rendered screenshot loads and meaningful images are described", async ({ page }) => {
    await page.goto("./");
    await scrollThrough(page);
    const pending = () =>
      page.locator("img").evaluateAll((elements) =>
        elements.filter((image) => image.getClientRects().length > 0 && !(image as HTMLImageElement).complete).length,
      );
    await expect.poll(pending, { timeout: 20_000 }).toBe(0);
    const images = await page.locator("img").evaluateAll((elements) =>
      elements.map((image) => {
        const element = image as HTMLImageElement;
        return {
          alt: element.getAttribute("alt"),
          rendered: element.getClientRects().length > 0,
          loaded: element.complete && element.naturalWidth > 0,
          hidden: Boolean(element.closest('[aria-hidden="true"]')),
          src: element.currentSrc || element.src,
        };
      }),
    );
    expect(images.filter((image) => image.alt === null)).toEqual([]);
    expect(images.filter((image) => image.rendered && !image.loaded)).toEqual([]);
    const described = images.filter((image) => !image.hidden && image.alt);
    // Hero, command palette, sandboxed reader, Trust, two AI scenes, and one inline image per tour step.
    // Three scheduling highlights, six expandable examples and Inbox zero.
    expect(described).toHaveLength(6 + 3 + 6 + 1 + TOUR_SCENES.length);
  });

  test("each tour step has a matching sticky frame and an inline fallback", async ({ page }) => {
    await page.goto("./");
    for (const scene of TOUR_SCENES) {
      await expect(page.locator(`[data-tour-frames] picture[data-scene="${scene}"]`)).toHaveCount(1);
      const inline = page.locator(`.tour-step[data-step="${scene}"] .tour-inline img`);
      await expect(inline).toHaveCount(1);
      expect(await inline.getAttribute("alt")).toBeTruthy();
    }
  });

  test("screenshots follow the visitor's color scheme", async ({ page }) => {
    const image = page.locator(".palette-figure img");
    // Hashed asset names drop the theme folder, so compare against the <source> the browser should pick.
    const pickedDarkSource = () =>
      image.evaluate((element) => {
        const picture = element.closest("picture")!;
        const dark = [...picture.querySelectorAll("source[media]")].map((source) => (source as HTMLSourceElement).srcset).join(",");
        const current = new URL((element as HTMLImageElement).currentSrc).pathname;
        return current.length > 1 && dark.includes(current);
      });
    await page.emulateMedia({ colorScheme: "dark" });
    await page.goto("./");
    await image.scrollIntoViewIfNeeded();
    // A lazy image has no currentSrc until it starts loading.
    await expect.poll(() => image.evaluate((element) => (element as HTMLImageElement).currentSrc)).not.toBe("");
    await expect.poll(pickedDarkSource).toBe(true);
    await page.emulateMedia({ colorScheme: "light" });
    await page.reload();
    await image.scrollIntoViewIfNeeded();
    await expect.poll(() => image.evaluate((element) => (element as HTMLImageElement).currentSrc)).not.toBe("");
    await expect.poll(pickedDarkSource).toBe(false);
  });
});

test.describe("accessibility", () => {
  for (const colorScheme of ["light", "dark"] as const) {
    test(`has no serious or critical axe violations in ${colorScheme} mode`, async ({ page }) => {
      await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
      await page.goto("./");
      await scrollThrough(page);
      await page.addScriptTag({ path: path.resolve("node_modules/axe-core/axe.min.js") });
      const violations = await page.evaluate(async () => {
        const axe = (window as unknown as { axe: { run: (context: Document) => Promise<{ violations: { id: string; impact: string; nodes: { target: string[] }[] }[] }> } }).axe;
        const result = await axe.run(document);
        return result.violations
          .filter((violation) => violation.impact === "serious" || violation.impact === "critical")
          .map((violation) => ({ id: violation.id, targets: violation.nodes.map((node) => node.target.join(" ")).slice(0, 5) }));
      });
      expect(violations).toEqual([]);
    });
  }

  test("the skip link moves focus to the main content", async ({ page }) => {
    await page.goto("./");
    await page.keyboard.press("Tab");
    await expect(page.getByRole("link", { name: "Skip to Content" })).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.locator("main")).toBeFocused();
  });

  test("keyboard users reach a download button within the first few stops", async ({ page }) => {
    await page.goto("./");
    for (let stop = 0; stop < 8; stop += 1) {
      await page.keyboard.press("Tab");
      if (await page.evaluate(() => document.activeElement?.hasAttribute("data-download"))) return;
    }
    throw new Error("No download button in the first eight tab stops");
  });
});

test.describe("layout", () => {
  for (const width of [360, 390, 768, 1440]) {
    test(`never scrolls horizontally at ${width}px`, async ({ page }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.goto("./");
      await scrollThrough(page);
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      expect(overflow).toBeLessThanOrEqual(0);
    });
  }
});

test.describe("motion", () => {
  test("reduced motion stops every infinite animation and draws strands fully", async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto("./");
    await scrollThrough(page);
    const infinite = await page.evaluate(() =>
      document
        .getAnimations()
        .filter((animation) => animation.playState === "running" && animation.effect?.getTiming().iterations === Infinity)
        .map((animation) => (animation as CSSAnimation).animationName ?? "unknown"),
    );
    expect(infinite).toEqual([]);
    const offsets = await page.locator(".draw").evaluateAll((paths) => paths.map((path) => parseFloat(getComputedStyle(path).strokeDashoffset)));
    expect(offsets.length).toBeGreaterThan(0);
    expect(offsets.every((offset) => offset === 0)).toBe(true);
  });
});

test.describe("interactions", () => {
  test("the hero switch swaps the screenshot theme", async ({ page }) => {
    await page.goto("./");
    const hero = page.locator("[data-hero-window]");
    await expect(hero).toHaveAttribute("data-theme-shot", "dark");
    await page.getByRole("button", { name: "Light" }).click();
    await expect(hero).toHaveAttribute("data-theme-shot", "light");
    await expect(page.getByRole("button", { name: "Light" })).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByRole("button", { name: "Dark" })).toHaveAttribute("aria-pressed", "false");
  });

  test("the shortcut demo responds to keys while it is on screen", async ({ page }) => {
    await page.goto("./");
    const demo = page.locator("[data-demo]");
    const caption = page.locator("[data-demo-caption]");
    const rows = page.locator("[data-demo-list] li");
    await demo.scrollIntoViewIfNeeded();
    await expect(rows).toHaveCount(5);

    await page.keyboard.press("j");
    await expect(caption).toContainText("Next conversation");
    await expect(rows.nth(1)).toHaveClass(/is-selected/);

    await page.keyboard.press("s");
    await expect(caption).toContainText("Starred");

    await page.keyboard.press("e");
    await expect(caption).toContainText("Archived");
    await expect(rows).toHaveCount(4);

    await page.getByRole("button", { name: /Command palette/ }).click();
    await expect(page.locator("[data-demo-palette]")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.locator("[data-demo-palette]")).toBeHidden();
  });

  test("the shortcut demo ignores keys typed into editable fields", async ({ page }) => {
    await page.goto("./");
    const demo = page.locator("[data-demo]");
    await demo.scrollIntoViewIfNeeded();
    const caption = page.locator("[data-demo-caption]");
    const before = await caption.textContent();
    await demo.evaluate((element) => {
      const input = document.createElement("input");
      input.setAttribute("aria-label", "Scratch field");
      element.prepend(input);
    });
    await page.getByRole("textbox", { name: "Scratch field" }).press("e");
    await expect(page.getByRole("textbox", { name: "Scratch field" })).toHaveValue("e");
    await expect(caption).toHaveText(before!);
    await expect(page.locator("[data-demo-list] li")).toHaveCount(5);
  });

  test("the tour window follows the step in the middle of the viewport", async ({ page }) => {
    await page.goto("./");
    for (const scene of TOUR_SCENES) {
      await page.locator(`.tour-step[data-step="${scene}"]`).evaluate((step) => step.scrollIntoView({ block: "center" }));
      await expect(page.locator(`[data-tour-frames] picture[data-scene="${scene}"]`)).toHaveAttribute("data-active", "");
      await expect(page.locator(`.tour-step[data-step="${scene}"]`)).toHaveAttribute("data-active", "");
    }
  });

  for (const { height, from, to } of [
    { height: 620, from: "goals", to: "today" },
    { height: 900, from: "find-times", to: "calendar-week" },
  ]) {
    test(`Space and Shift+Space land feature titles below the fixed navigation at ${height}px`, async ({ page }) => {
      await page.setViewportSize({ width: 1440, height });
      await page.goto("./");
      const start = page.locator(`[data-step="${from}"] .step-count`);
      const next = page.locator(`[data-step="${to}"] .step-count`);
      const top = (step: typeof start) => step.evaluate((element) => element.getBoundingClientRect().top);
      await start.evaluate((element) => element.scrollIntoView({ block: "start", behavior: "instant" }));
      const anchor = await top(start);
      const nav = await page.locator("[data-nav]").boundingBox();
      expect(anchor).toBeGreaterThan(nav!.y + nav!.height);

      await page.keyboard.press("Space");
      await expect.poll(async () => Math.abs(await top(next) - anchor)).toBeLessThanOrEqual(1);
      await expect(page.locator(`[data-tour-frames] picture[data-scene="${to}"]`)).toHaveAttribute("data-active", "");

      await page.keyboard.press("Shift+Space");
      await expect.poll(async () => Math.abs(await top(start) - anchor)).toBeLessThanOrEqual(1);
    });
  }

  test("Space pages through a tall feature before moving to the next one", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 480 });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto("./");
    const feature = page.locator('[data-step="reply"] .step-count');
    const next = page.locator('[data-step="tasks"] .step-count');
    await feature.evaluate((element) => element.scrollIntoView({ block: "start" }));
    const start = await page.evaluate(() => window.scrollY);

    await page.keyboard.press("Space");
    const after = await page.evaluate(() => window.scrollY);
    expect(after).toBeGreaterThan(start);
    expect(after - start).toBeLessThan(480 - 88);
    expect((await next.boundingBox())!.y).toBeGreaterThan(88);

    await page.keyboard.press("Shift+Space");
    expect(await page.evaluate(() => window.scrollY)).toBe(start);
  });
});

test.describe("without JavaScript", () => {
  test.use({ javaScriptEnabled: false });

  test("still presents the full page", async ({ page }) => {
    await page.goto("./");
    await expect(page.getByRole("heading", { level: 1 })).toContainText("From Inbox to Done.");
    await expect(page.locator("a[data-download]").first()).toBeVisible();
    await expect(page.locator("[data-theme-switch]")).toBeHidden();
    const step = page.locator('.tour-step[data-step="tasks"]');
    await expect.poll(() => step.evaluate((element) => getComputedStyle(element).opacity)).toBe("1");
  });
});

const LEGAL_PAGES = [
  { file: "privacy.html", link: "Privacy Policy" },
  { file: "terms.html", link: "Terms of Service" },
];

test.describe("legal pages", () => {
  for (const { file, link } of LEGAL_PAGES) {
    test(`${file} is linked from every page footer and links back home`, async ({ page }) => {
      for (const from of ["./", ...LEGAL_PAGES.map((other) => `./${other.file}`)]) {
        await page.goto(from);
        await page.locator("footer").getByRole("link", { name: link }).click();
        await expect(page).toHaveURL(new RegExp(`${file.replace(".", "\\.")}$`));
        await expect(page.getByRole("heading", { level: 1 })).toHaveText(link);
      }
      await expect(page.locator(".brand-mark")).toHaveCSS("width", "32px");
      await expect(page.locator("footer").getByRole("link", { name: link })).toHaveAttribute("aria-current", "page");
      await page.getByRole("link", { name: "ThreeStrands home" }).click();
      await expect(page.getByRole("heading", { level: 1 })).toContainText("From Inbox to Done.");
    });

    test(`${file}: every contents entry jumps to a section on the page`, async ({ page }) => {
      await page.goto(`./${file}`);
      const targets = await page.locator(".legal-toc a").evaluateAll((links) => links.map((link) => link.getAttribute("href")!));
      expect(targets.length).toBeGreaterThan(10);
      const sections = await page.locator(".legal-body > section").evaluateAll((elements) => elements.map((element) => `#${element.id}`));
      expect(targets).toEqual(sections);
    });

    test(`${file} makes no third-party requests and keeps external links safe`, async ({ page, baseURL }) => {
      const origin = new URL(baseURL!).origin;
      const foreign: string[] = [];
      page.on("request", (request) => {
        const url = new URL(request.url());
        if (url.protocol.startsWith("http") && url.origin !== origin) foreign.push(request.url());
      });
      await page.goto(`./${file}`);
      await page.waitForLoadState("networkidle");
      expect(foreign).toEqual([]);
      const unsafe = await page.locator('a[href^="http"]').evaluateAll((links) =>
        links.filter((link) => !(link.getAttribute("rel") ?? "").split(/\s+/).includes("noopener")).map((link) => link.outerHTML),
      );
      expect(unsafe).toEqual([]);
    });

    for (const colorScheme of ["light", "dark"] as const) {
      test(`${file} has no serious or critical axe violations in ${colorScheme} mode`, async ({ page }) => {
        await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
        await page.goto(`./${file}`);
        await page.addScriptTag({ path: path.resolve("node_modules/axe-core/axe.min.js") });
        const violations = await page.evaluate(async () => {
          const axe = (window as unknown as { axe: { run: (context: Document) => Promise<{ violations: { id: string; impact: string; nodes: { target: string[] }[] }[] }> } }).axe;
          const result = await axe.run(document);
          return result.violations
            .filter((violation) => violation.impact === "serious" || violation.impact === "critical")
            .map((violation) => ({ id: violation.id, targets: violation.nodes.map((node) => node.target.join(" ")).slice(0, 5) }));
        });
        expect(violations).toEqual([]);
      });
    }

    for (const width of [360, 390, 768, 1440]) {
      test(`${file} never scrolls horizontally at ${width}px`, async ({ page }) => {
        await page.setViewportSize({ width, height: 900 });
        await page.goto(`./${file}`);
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
        expect(overflow).toBeLessThanOrEqual(0);
      });
    }
  }

  test("the privacy policy states the local-first data commitments", async ({ page }) => {
    await page.goto("./privacy.html");
    const body = page.locator(".legal-body");
    await expect(body).toContainText("There is no ThreeStrands account, backend, or relay");
    await expect(body).toContainText("does not send usage analytics, telemetry, or crash reports to us");
    await expect(body).toContainText("Google API Services User Data Policy, including the Limited Use requirements");
    await expect(body).toContainText("AI is off until you choose a provider");
    await expect(body).toContainText("Remote images in email are blocked by default");
    const deletion = body.locator("#deletion");
    await expect(deletion).toContainText("ThreeStrands revokes Google access when you remove the connection everywhere");
    await expect(deletion).toContainText("It may keep the grant active for a linked Gmail or Calendar connection, or when you keep the account on other computers");
    await expect(deletion).toContainText("Uninstalling alone leaves your data in place");
    const removeEverything = deletion.getByRole("link", { name: "Remove Everything From This Computer" });
    await expect(removeEverything).toHaveAttribute("href", "docs/privacy.html#remove-everything");
    await removeEverything.click();
    for (const system of ["macOS", "Windows", "Linux"]) {
      await expect(page.getByRole("heading", { level: 3, name: system })).toBeVisible();
    }
    await page.goBack();
    await expect(body.locator("#device")).toContainText("imported OAuth client secrets");
    await expect(body.locator("#device")).toContainText("IMAP/SMTP passwords or app passwords");
    await expect(body.locator("#device")).toContainText("Meeting recordings");
    await expect(body.locator("#device")).toContainText("Mac Contacts");
    await expect(body.locator("#ai")).toContainText("Straitly");
    await expect(body.locator("#ai")).toContainText("Inbox Assistants");
    await expect(body.locator("#scope")).toContainText("Android");
    await expect(body.locator("#connections")).toContainText("IMAP reads and synchronizes your mail and folders; SMTP submits outgoing messages");
    await expect(body.locator("#connections")).toContainText("Bridge running on your computer");
    await expect(body.locator("#connections")).toContainText("IMAP does not grant calendar or address-book access");
    await expect(body.locator("#ai")).toContainText("draft subject, written text, and optional goal shown in the preview");
    await expect(body.locator("#ai")).toContainText("Recipient fields, separately stored quoted history, and attachments are excluded");
    await expect(body.locator("#ai")).toContainText("Checks for likely compose mistakes run locally without AI");
    const sync = body.locator("#sync");
    await expect(sync).toContainText("queued sends, scheduled-send summaries, or credentials");
    await expect(sync).toContainText("Mail, drafts, queued send payloads, and credentials never sync");
    await expect(sync).toContainText("sending account, subject, chosen time and timezone, owning computer, and last reported delivery status");
    await expect(sync).toContainText("Message bodies, recipients (including Bcc), and attachments are excluded");
    await expect(sync).toContainText("other computers show a read-only summary");
    await expect(sync).toContainText("A stale summary does not establish whether delivery succeeded or failed");
    await expect(sync).toContainText("CSV and vCard exports are unencrypted");
    await expect(sync).toContainText("Recipient-suggestion suppression preferences stay on this computer");
    for (const scope of ["gmail.modify", "calendar.readonly", "calendar.events"]) {
      await expect(body.locator("code", { hasText: scope })).toHaveCount(1);
    }
    await expect(body).not.toContainText("gmail.labels");
    const microsoft = body.locator("#microsoft");
    await expect(microsoft).toContainText("Microsoft User Data");
    for (const scope of ["IMAP.AccessAsUser.All", "SMTP.Send", "Calendars.ReadWrite"]) {
      await expect(microsoft.locator("code", { hasText: scope })).toHaveCount(1);
    }
  });

  test("the terms license the app under Perimeter, reserve ownership, and retain liability protections", async ({ page }) => {
    await page.goto("./terms.html");
    const body = page.locator(".legal-body");
    const license = body.locator("#license");
    await expect(license).toContainText("ThreeStrands is source available under the PolyForm Perimeter License 1.0.1");
    await expect(body.locator("#license")).toContainText("Copyright © 2026 OpenArc LLC. All rights reserved.");
    await expect(license.getByRole("link", { name: "PolyForm Perimeter License 1.0.1" })).toHaveAttribute("href", LICENSE_URL);
    await expect(license).toContainText("You can inspect, build, use, and modify the software");
    await expect(license).toContainText("Copying and redistribution are allowed subject to the license's conditions");
    await expect(license).toContainText("prohibits providing others with a competing product built from this software, even if that product is free");
    await expect(license).toContainText("These Terms do not narrow permissions granted by the software license");
    await expect(license).not.toContainText("revocable");
    await expect(license).not.toContainText("Reverse engineer, decompile, or disassemble");
    await expect(license).not.toContainText("any purpose other than reviewing it");
    await expect(body.locator("#agreement")).toContainText("Android");
    await expect(body.locator("#responsibilities")).toContainText("Record meetings or conversations without giving any notices or obtaining any consent");
    await expect(body.locator("#ai")).toContainText("Inbox Assistants");
    await expect(body.locator("#termination")).toContainText("Termination of these Terms does not itself terminate your rights under the PolyForm Perimeter License");
    await expect(body.locator("#termination")).toContainText("including its provisions for correcting violations");
    await expect(body.locator("#general")).toContainText("Updates to these Terms do not change permissions already granted under the software license");
    await expect(body.locator("#warranty .legal-caps")).toContainText("provided “as is” and “as available”");
    await expect(body.locator("#liability .legal-caps").first()).toContainText("will not be liable for any indirect");
    await expect(body.locator("#liability")).toContainText("fifty U.S. dollars (US$50)");
    await expect(body.locator("#law")).toContainText("laws of the Commonwealth of Pennsylvania");
    await expect(body.locator("#ai")).toContainText("AI output can be inaccurate");
    await expect(body.getByRole("link", { name: "Privacy Policy" })).toHaveAttribute("href", "privacy.html");
  });

  test("every page credits OpenArc, links to the license, and makes no open-source claim", async ({ page }) => {
    for (const file of ["", ...LEGAL_PAGES.map((legal) => legal.file), "workflows.html", "docs/index.html", "changelog.html"]) {
      await page.goto(`./${file}`);
      await expect(page.locator(".footer-note")).toContainText("Made with love by OpenArc. © 2026 OpenArc LLC. All rights reserved.");
      await expect(page.locator(".footer-note").getByRole("link", { name: "OpenArc", exact: true })).toHaveAttribute(
        "href",
        "https://www.openarc.net/custom-software/create-my-product",
      );
      await expect(page.locator("footer").getByRole("link", { name: "License", exact: true })).toHaveAttribute("href", LICENSE_URL);
      const html = await page.locator("html").innerHTML();
      const licenseClaims = file === "changelog.html" ? html.replaceAll("<strong>Open Source Email</strong>", "") : html;
      expect(licenseClaims).not.toMatch(/open[- ]source/i);
    }
  });
});

const WORKFLOW_STORIES = [
  { id: "from-email-to-meeting", title: "From Email to Meeting" },
  { id: "from-meeting-to-follow-through", title: "From Meeting to Follow-Through" },
  { id: "never-lose-a-commitment", title: "Never Lose a Commitment" },
  { id: "start-your-day-with-a-plan", title: "Start Your Day with a Plan" },
  { id: "keep-a-busy-inbox-under-control", title: "Keep a Busy Inbox Under Control" },
];

test.describe("workflows", () => {
  test("the home nav links to Workflows instead of Roadmap, and the footer keeps Roadmap", async ({ page }) => {
    await page.goto("./");
    const nav = page.getByRole("navigation", { name: "Sections" });
    await expect(nav.getByRole("link", { name: "Workflows" })).toHaveAttribute("href", "workflows.html");
    await expect(nav.getByRole("link", { name: "Roadmap" })).toHaveCount(0);
    await page.locator("footer").getByRole("link", { name: "Roadmap" }).click();
    await expect(page).toHaveURL(/#roadmap$/);
    await expect(page.locator("#roadmap-title")).toBeVisible();
    await page.getByRole("navigation", { name: "Sections" }).getByRole("link", { name: "Workflows" }).click();
    await expect(page).toHaveURL(/workflows\.html$/);
    await expect(page.getByRole("link", { name: "Workflows" }).first()).toHaveAttribute("aria-current", "page");
  });

  test("each contents entry jumps to a story with screenshots and related guides", async ({ page, request }) => {
    await page.goto("./workflows.html");
    const targets = await page.locator(".legal-toc a").evaluateAll((links) => links.map((link) => link.getAttribute("href")!));
    expect(targets).toEqual(WORKFLOW_STORIES.map((story) => `#${story.id}`));
    for (const story of WORKFLOW_STORIES) {
      const section = page.locator(`#${story.id}`);
      await expect(section.getByRole("heading", { level: 2 })).toHaveText(story.title);
      const shots = section.locator(".workflow-shots picture");
      const count = await shots.count();
      expect(count, story.id).toBeGreaterThanOrEqual(2);
      expect(count, story.id).toBeLessThanOrEqual(3);
      for (let index = 0; index < count; index += 1) {
        expect(await shots.nth(index).locator("img").getAttribute("alt"), story.id).toBeTruthy();
      }
      const related = await section.locator(".workflow-related a").evaluateAll((links) => links.map((link) => (link as HTMLAnchorElement).href));
      expect(related.length, story.id).toBeGreaterThanOrEqual(2);
      for (const href of related) {
        const [file, fragment] = href.split("#");
        const response = await request.get(file!);
        expect(response.status(), href).toBe(200);
        expect(await response.text(), href).toContain(`id="${decodeURIComponent(fragment!)}"`);
      }
    }
    await scrollThrough(page);
    await expect.poll(() => page.locator(".workflow-body img").evaluateAll((images) =>
      images.filter((image) => image.getClientRects().length > 0 && (!image.complete || image.naturalWidth === 0)).length,
    )).toBe(0);
  });

  test("the Brightwater renewal threads the email, meeting, and commitment stories", async ({ page }) => {
    await page.goto("./workflows.html");
    await expect(page.locator("#from-email-to-meeting")).toContainText("Marcus Webb");
    await expect(page.locator("#from-email-to-meeting")).toContainText("Brightwater Co-op");
    await expect(page.locator("#from-email-to-meeting")).toContainText("35 seats");
    await expect(page.locator("#from-meeting-to-follow-through")).toContainText("Marcus");
    await expect(page.locator("#from-meeting-to-follow-through")).toContainText("Brightwater");
    await expect(page.locator("#never-lose-a-commitment")).toContainText("Marcus");
    await expect(page.locator("#never-lose-a-commitment")).toContainText("pricing to you by Friday");
  });

  test("is published in the sitemap with no third-party requests and safe external links", async ({ page, request, baseURL }) => {
    const sitemap = await (await request.get("./sitemap.xml")).text();
    expect(sitemap).toContain("workflows.html");
    const origin = new URL(baseURL!).origin;
    const foreign: string[] = [];
    page.on("request", (req) => {
      const url = new URL(req.url());
      if (url.protocol.startsWith("http") && url.origin !== origin) foreign.push(req.url());
    });
    await page.goto("./workflows.html");
    await scrollThrough(page);
    await page.waitForLoadState("networkidle");
    expect(foreign).toEqual([]);
    const unsafe = await page.locator('a[href^="http"]').evaluateAll((links) =>
      links.filter((link) => !(link.getAttribute("rel") ?? "").split(/\s+/).includes("noopener")).map((link) => link.outerHTML),
    );
    expect(unsafe).toEqual([]);
    await expect(page.locator(".brand-mark")).toHaveCSS("width", "32px");
    await expect(page.locator("footer").getByRole("link", { name: "Workflows" })).toHaveAttribute("aria-current", "page");
  });

  for (const colorScheme of ["light", "dark"] as const) {
    test(`has no serious or critical axe violations in ${colorScheme} mode`, async ({ page }) => {
      await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
      await page.goto("./workflows.html");
      await page.addScriptTag({ path: path.resolve("node_modules/axe-core/axe.min.js") });
      const violations = await page.evaluate(async () => {
        const axe = (window as unknown as { axe: { run: (context: Document) => Promise<{ violations: { id: string; impact: string; nodes: { target: string[] }[] }[] }> } }).axe;
        const result = await axe.run(document);
        return result.violations
          .filter((violation) => violation.impact === "serious" || violation.impact === "critical")
          .map((violation) => ({ id: violation.id, targets: violation.nodes.map((node) => node.target.join(" ")).slice(0, 5) }));
      });
      expect(violations).toEqual([]);
    });
  }

  for (const width of [360, 390, 768, 1440]) {
    test(`never scrolls horizontally at ${width}px`, async ({ page }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.goto("./workflows.html");
      await scrollThrough(page);
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      expect(overflow).toBeLessThanOrEqual(0);
    });
  }

  test("still presents every story without JavaScript", async ({ browser, baseURL }) => {
    const context = await browser.newContext({ javaScriptEnabled: false });
    const page = await context.newPage();
    await page.goto(`${baseURL}workflows.html`);
    for (const story of WORKFLOW_STORIES) {
      await expect(page.locator(`#${story.id}`).getByRole("heading", { level: 2 })).toHaveText(story.title);
    }
    expect(await page.locator(".workflow-body picture").count()).toBeGreaterThanOrEqual(10);
    await context.close();
  });
});

test.describe("docs", () => {




  test("search works from the keyboard, highlights safely, and recovers from no results", async ({ page }) => {
    await page.goto("./docs/index.html");
    const search = page.getByRole("searchbox", { name: "Search help" });
    await search.fill("backup");
    await expect(page.locator("#docs-results mark").first()).toBeVisible();
    await search.press("ArrowDown");
    await expect(page.locator("#docs-results a").first()).toBeFocused();
    await page.keyboard.press("ArrowUp");
    await expect(search).toBeFocused();
    await search.fill("zzqnomatch");
    await expect(page.locator("#docs-search-status")).toContainText("No results");
    await expect(page.locator("#docs-results").getByRole("link", { name: "Browse Troubleshooting" })).toBeVisible();
    await search.fill('<img src=x onerror="alert(1)">');
    await expect(page.locator("#docs-results img")).toHaveCount(0);
    await search.press("Escape");
    await expect(search).toHaveValue("");
    await expect(page.locator("#docs-results")).toBeHidden();
    await search.fill("delayed send");
    await search.press("Enter");
    await expect(page).toHaveURL(/docs\/compose\.html#/);
  });

  test("narrow screens retain browse and section navigation", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto("./docs/calendar.html");
    await expect(page.locator(".docs-browse")).not.toHaveAttribute("open");
    await page.locator(".docs-browse > summary").click();
    await expect(page.getByRole("navigation", { name: "Documentation", exact: true }).getByRole("link", { name: "Files", exact: true })).toBeVisible();
    await page.locator(".docs-on-page > summary").click();
    await page.getByRole("navigation", { name: "On this page", exact: true }).getByRole("link", { name: "Book Time for Tasks" }).click();
    await expect(page).toHaveURL(/#book-time-for-tasks$/);
  });

  test("static content and browse links remain usable without JavaScript", async ({ browser, baseURL }) => {
    const context = await browser.newContext({ javaScriptEnabled: false });
    const page = await context.newPage();
    await page.goto(`${baseURL}docs/index.html`);
    await expect(page.getByRole("heading", { name: "What Are You Trying to Do?" })).toBeVisible();
    await expect(page.getByRole("navigation", { name: "Documentation", exact: true }).getByRole("link", { name: "Files", exact: true })).toBeVisible();
    await context.close();
  });

  test("screenshots enlarge and restore focus", async ({ page }) => {
    await page.goto("./docs/compose.html");
    const trigger = page.getByRole("button", { name: /^Enlarge screenshot:/ }).first();
    await trigger.click();
    await expect(page.getByRole("dialog", { name: "Enlarged screenshot" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(trigger).toBeFocused();
  });

  test("section links copy with the keyboard without changing the heading or focus", async ({ page, context }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    await page.goto("./docs/notes.html");
    const heading = page.getByRole("heading", { name: "Note Details", exact: true });
    const copy = page.getByRole("button", { name: "Copy link to Note Details", exact: true });
    await expect(heading).toHaveAttribute("id", "note-details");
    await expect(heading.getByRole("button")).toHaveCount(0);
    await copy.scrollIntoViewIfNeeded();
    await copy.focus();
    await page.evaluate(() => document.fonts.ready.then(() => {}));
    const before = await heading.boundingBox();
    await copy.press("Space");
    await expect(page.locator("#docs-link-status")).toHaveText("Section link copied");
    expect(await page.evaluate(() => navigator.clipboard.readText())).toMatch(/docs\/notes.html#note-details$/);
    await expect(copy).toBeFocused();
    expect(await heading.boundingBox()).toEqual(before);
  });

  test("section links follow the fragment when clipboard access fails", async ({ page }) => {
    await page.addInitScript(() => {
      Object.defineProperty(navigator, "clipboard", { value: { writeText: async () => { throw new DOMException("Denied", "NotAllowedError"); } } });
    });
    await page.goto("./docs/notes.html");
    await page.getByRole("button", { name: "Copy link to Note Details", exact: true }).press("Enter");
    await expect(page).toHaveURL(/#note-details$/);
    await expect(page.getByRole("link", { name: "Link to Note Details", exact: true })).toBeFocused();
    await expect(page.locator("#docs-link-status")).toHaveText("Clipboard unavailable. Section link opened.");
  });

  test("section links remain usable without JavaScript", async ({ browser, baseURL }) => {
    const context = await browser.newContext({ javaScriptEnabled: false });
    const page = await context.newPage();
    await page.goto(`${baseURL}docs/notes.html`);
    await page.getByRole("link", { name: "Link to Note Details", exact: true }).press("Enter");
    await expect(page).toHaveURL(/#note-details$/);
    await context.close();
  });

  test("long section headings and their link controls fit on touch screens with enlarged text", async ({ browser, baseURL }) => {
    const context = await browser.newContext({ hasTouch: true, viewport: { width: 320, height: 800 } });
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    const page = await context.newPage();
    await page.goto(`${baseURL}docs/notes.html`);
    await page.addStyleTag({ content: "html { font-size: 200% }" });
    const heading = page.getByRole("heading", { name: "Link Mail, Contacts, Tasks, and Events", exact: true });
    const copy = page.getByRole("button", { name: "Copy link to Link Mail, Contacts, Tasks, and Events", exact: true });
    await copy.tap();
    const titleBox = (await heading.boundingBox())!;
    const controlBox = (await copy.boundingBox())!;
    expect(titleBox.x + titleBox.width).toBeLessThanOrEqual(controlBox.x);
    expect(controlBox.x + controlBox.width).toBeLessThanOrEqual(320);
    await expect(page.locator("#docs-link-status")).toHaveText("Section link copied");
    await context.close();
  });

  test("publishes discovery and fallback pages with article support links", async ({ page, request }) => {
    await page.goto("./docs/files.html");
    const canonical = (await page.locator('link[rel="canonical"]').getAttribute("href"))!;
    expect(new URL(canonical).pathname).toMatch(/docs\/files.html$/);
    const report = page.getByRole("link", { name: "Report a docs issue" });
    const url = new URL((await report.getAttribute("href"))!);
    expect(url.searchParams.get("body")).toContain("docs/files.html");
    expect((await request.get("./sitemap.xml")).status()).toBe(200);
    const sitemap = await (await request.get("./sitemap.xml")).text();
    for (const slug of DOC_SLUGS) expect(sitemap).toContain(`docs/${slug}.html`);
    expect(await (await request.get("./robots.txt")).text()).toContain("Sitemap:");
    const entraAssociation = await request.get("./.well-known/microsoft-identity-association.json");
    expect(entraAssociation.status()).toBe(200);
    expect(entraAssociation.headers()["content-type"]).toContain("application/json");
    expect(await entraAssociation.json()).toEqual({
      associatedApplications: [
        { applicationId: "7bd86433-d21f-4c5d-b246-4c395e6e1246" },
      ],
    });
    await page.goto("./404.html");
    await expect(page.getByRole("link", { name: "Browse help docs" })).toHaveAttribute("href", /docs\/index.html$/);
  });



  for (const from of ["./", "./privacy.html", "./terms.html", "./workflows.html", "./changelog.html"]) {
    test(`${from} links to the docs from the nav and the footer`, async ({ page }) => {
      await page.goto(from);
      await page.getByRole("navigation", { name: "Sections" }).getByRole("link", { name: "Docs" }).click();
      await expect(page).toHaveURL(/docs\/index\.html$/);
      await expect(page.getByRole("heading", { level: 1 })).toHaveText("ThreeStrands Docs");
      await page.goto(from);
      await page.locator("footer").getByRole("link", { name: "Docs" }).click();
      await expect(page).toHaveURL(/docs\/index\.html$/);
    });
  }

  for (const slug of DOC_SLUGS) {
    test(`docs/${slug}: title, sidebar, section links, and every internal link resolve`, async ({ page, request }) => {
      const doc = renderDoc(slug);
      await page.goto(`./docs/${slug}.html`);
      await expect(page.getByRole("heading", { level: 1 })).toHaveText(doc.title);
      await expect(page.locator(".brand-mark")).toHaveCSS("width", "32px");
      const sidebar = page.getByRole("navigation", { name: "Documentation" });
      await expect(sidebar.locator('a[aria-current="page"]')).toHaveText(doc.nav);
      const sections = await sidebar.locator(".docs-nav-sections a").evaluateAll((links) => links.map((link) => link.getAttribute("href")!));
      const headings = await page.locator(".docs-body h2").evaluateAll((elements) => elements.map((element) => `#${element.id}`));
      expect(sections).toEqual(headings);
      expect(headings.length).toBeGreaterThan(0);

      const internal = await page.locator("a[href]").evaluateAll((links) =>
        links.map((link) => (link as HTMLAnchorElement).href).filter((href) => href.startsWith(location.origin)),
      );
      const responses = new Map<string, string>();
      for (const href of new Set(internal.map((href) => href.split("#")[0]!))) {
        const response = await request.get(href);
        expect(response.status(), href).toBe(200);
        responses.set(href, await response.text());
      }
      for (const href of internal.filter((href) => href.includes("#"))) {
        const [file, fragment] = href.split("#");
        if (!fragment) continue;
        const id = decodeURIComponent(fragment);
        expect(responses.get(file!), href).toContain(`id="${id}"`);
      }
      const unsafe = await page.locator('a[href^="http"]').evaluateAll((links) =>
        links.filter((link) => !(link.getAttribute("rel") ?? "").split(/\s+/).includes("noopener")).map((link) => link.outerHTML),
      );
      expect(unsafe).toEqual([]);
    });

    test(`docs/${slug} loads every screenshot and makes no third-party requests`, async ({ page, baseURL }) => {
      const origin = new URL(baseURL!).origin;
      const foreign: string[] = [];
      page.on("request", (request) => {
        const url = new URL(request.url());
        if (url.protocol.startsWith("http") && url.origin !== origin) foreign.push(request.url());
      });
      await page.goto(`./docs/${slug}.html`);
      await scrollThrough(page);
      await page.waitForLoadState("networkidle");
      expect(foreign).toEqual([]);
      await expect.poll(() => page.locator("img").evaluateAll((images) =>
        images.filter((image) => image.getClientRects().length > 0 && (!image.complete || image.naturalWidth === 0)).length,
      )).toBe(0);
      const undescribed = await page.locator(".docs-body img").evaluateAll((images) => images.filter((image) => !image.getAttribute("alt")).length);
      expect(undescribed).toBe(0);
    });
  }

  test("documents the current compose and scheduling controls and the limits of Trust", async ({ page }) => {
    await page.goto("./docs/compose.html");
    const writing = page.locator(".docs-body");
    for (const claim of ["Import from Gmail…", "Regenerate from Signature", "Send & Archive", "Send options", "Sent and Edit as New", "Finished sends move to Sent"]) {
      await expect(writing).toContainText(claim);
    }
    await expect(writing).not.toContainText("Send & Mark Done");
    await page.goto("./docs/calendar.html");
    const calendar = page.locator(".docs-body");
    for (const claim of ["Drive Time Buffer", "Draft Reply With N Times", "works without AI", "All day"]) {
      await expect(calendar).toContainText(claim);
    }
    await page.goto("./docs/triage.html");
    const triage = page.locator(".docs-body");
    for (const claim of ["Muted Senders", "Known sender", "Be careful", "Sender checks", "not a promise that every message is safe", "never previewed", "Remote images remain blocked until you allow them"]) {
      await expect(triage).toContainText(claim);
    }
  });

  test("the shortcut reference lists exactly what the app's Keyboard Shortcuts window lists", async ({ page }) => {
    await page.goto("./docs/keyboard-shortcuts.html");
    for (const { group, entries } of shortcutGroups()) {
      const table = page.locator(`.docs-heading:has(> h2#${headingId(group)}) + table`);
      await expect(table.locator("tbody th")).toHaveText(entries.map((entry) => entry.title));
    }
    const palette = page.locator("tbody tr", { has: page.locator("th", { hasText: /^Command Palette$/ }) });
    await expect(palette.locator("kbd")).toHaveText(["⌘/Ctrl + k"]);
    const inbox = page.locator("tbody tr", { has: page.locator("th", { hasText: /^Go to Inbox$/ }) });
    await expect(inbox.locator("kbd")).toHaveText(["g", "i"]);
    await expect(inbox.locator("small")).toHaveText("then");
  });

  test("docs load their assets when hosted under a repository path", async ({ page, baseURL }) => {
    const server = new URL(baseURL!);
    const mount = "/ThreeStrands/";
    await page.route(`${server.origin}/**`, async (route) => {
      const requested = new URL(route.request().url());
      if (!requested.pathname.startsWith(mount)) return route.abort();
      const asset = new URL(requested.pathname.slice(mount.length) + requested.search, server);
      await route.fulfill({ response: await route.fetch({ url: asset.href }) });
    });
    await page.goto(`${server.origin}${mount}docs/compose.html`);
    await expect(page.locator(".brand-mark")).toHaveCSS("width", "32px");
    await page.getByRole("link", { name: "ThreeStrands home" }).click();
    await expect(page.getByRole("heading", { level: 1 })).toContainText("From Inbox to Done.");
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  for (const slug of ["index", "keyboard-shortcuts", "compose", "notes"] as const) {
    for (const colorScheme of ["light", "dark"] as const) {
      test(`docs/${slug} has no serious or critical axe violations in ${colorScheme} mode`, async ({ page }) => {
        await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
        await page.goto(`./docs/${slug}.html`);
        await page.addScriptTag({ path: path.resolve("node_modules/axe-core/axe.min.js") });
        const violations = await page.evaluate(async () => {
          const axe = (window as unknown as { axe: { run: (context: Document) => Promise<{ violations: { id: string; impact: string; nodes: { target: string[] }[] }[] }> } }).axe;
          const result = await axe.run(document);
          return result.violations
            .filter((violation) => violation.impact === "serious" || violation.impact === "critical")
            .map((violation) => ({ id: violation.id, targets: violation.nodes.map((node) => node.target.join(" ")).slice(0, 5) }));
        });
        expect(violations).toEqual([]);
      });
    }
  }
  const representativeGuides = ["index", "keyboard-shortcuts", "compose", "notes"];
  for (const slug of DOC_SLUGS) {
    const widths = representativeGuides.includes(slug) ? [360, 390, 768, 1440] : [360];
    for (const width of widths) {
      test(`docs/${slug} never scrolls horizontally at ${width}px`, async ({ page }) => {
        await page.setViewportSize({ width, height: 900 });
        await page.goto(`./docs/${slug}.html`);
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
        expect(overflow).toBeLessThanOrEqual(0);
      });
    }
  }
});

test.describe("changelog", () => {
  test("keeps keyboard shortcuts closed so release notes can wrap", async ({ page }) => {
    await page.goto("./changelog.html");
    const shortcuts = page.locator(".changelog-body kbd");
    await expect(shortcuts.filter({ hasText: /^\\$/ })).toHaveCount(2);
    const malformed = await shortcuts.evaluateAll((keys) => keys
      .filter((key) => key.children.length > 0 || key.textContent?.includes("</kbd>"))
      .map((key) => key.outerHTML));
    expect(malformed).toEqual([]);
  });

  test("lists every published section in the sidebar, each jumping to its heading", async ({ page }) => {
    const sections = publishedSections();
    expect(sections.length).toBeGreaterThan(0);
    await page.goto("./changelog.html");
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("What's New");
    const targets = await page.getByRole("navigation", { name: "Releases" }).locator("a").evaluateAll((links) => links.map((link) => link.getAttribute("href")!));
    expect(targets).toEqual(sections.map((section) => `#${sectionId(section)}`));
    const headings = await page.locator(".changelog-body h2").evaluateAll((elements) => elements.map((element) => `#${element.id}`));
    expect(headings).toEqual(targets);
  });

  for (const from of ["./", "./privacy.html", "./terms.html", "./docs/index.html", "./changelog.html"]) {
    test(`${from} links to the changelog from its footer`, async ({ page }) => {
      await page.goto(from);
      await page.locator("footer").getByRole("link", { name: "Changelog" }).click();
      await expect(page).toHaveURL(/\/changelog\.html$/);
      await expect(page.locator("footer").getByRole("link", { name: "Changelog" })).toHaveAttribute("aria-current", "page");
    });
  }

  test("the roadmap points to what has already shipped", async ({ page }) => {
    await page.goto("./");
    await page.locator("#roadmap").getByRole("link", { name: /already shipped/ }).click();
    await expect(page).toHaveURL(/\/changelog\.html$/);
  });

  test("makes no third-party requests and keeps external links safe", async ({ page, baseURL }) => {
    const origin = new URL(baseURL!).origin;
    const foreign: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url());
      if (url.protocol.startsWith("http") && url.origin !== origin) foreign.push(request.url());
    });
    await page.goto("./changelog.html");
    await page.waitForLoadState("networkidle");
    expect(foreign).toEqual([]);
    const unsafe = await page.locator('a[href^="http"]').evaluateAll((links) =>
      links.filter((link) => !(link.getAttribute("rel") ?? "").split(/\s+/).includes("noopener")).map((link) => link.outerHTML),
    );
    expect(unsafe).toEqual([]);
  });

  for (const colorScheme of ["light", "dark"] as const) {
    test(`has no serious or critical axe violations in ${colorScheme} mode`, async ({ page }) => {
      await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
      await page.goto("./changelog.html");
      await page.addScriptTag({ path: path.resolve("node_modules/axe-core/axe.min.js") });
      const violations = await page.evaluate(async () => {
        const axe = (window as unknown as { axe: { run: (context: Document) => Promise<{ violations: { id: string; impact: string; nodes: { target: string[] }[] }[] }> } }).axe;
        const result = await axe.run(document);
        return result.violations
          .filter((violation) => violation.impact === "serious" || violation.impact === "critical")
          .map((violation) => ({ id: violation.id, targets: violation.nodes.map((node) => node.target.join(" ")).slice(0, 5) }));
      });
      expect(violations).toEqual([]);
    });
  }

  for (const width of [360, 390, 768, 1440]) {
    test(`never scrolls horizontally at ${width}px`, async ({ page }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.goto("./changelog.html");
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      expect(overflow).toBeLessThanOrEqual(0);
    });
  }
});
