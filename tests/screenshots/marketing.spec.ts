import path from "node:path";
import { expect, test, type Page } from "@playwright/test";

/**
 * Captures marketing screenshots of the browser preview running the
 * fictional showcase dataset (`src/data/showcaseDataset.ts`). Run with
 * `pnpm screenshots`; images land in `artifacts/screenshots/<theme>/`.
 *
 * SCREENSHOT_DIR overrides the output folder and SCREENSHOT_NOW (any
 * `Date`-parseable string) overrides the frozen clock, which defaults to a
 * Tuesday mid-morning so the inbox, today's schedule, and week view are full.
 */
const outputDir = process.env.SCREENSHOT_DIR ?? path.join("artifacts", "screenshots");
const frozenNow = new Date(process.env.SCREENSHOT_NOW ?? "2026-09-22T10:24:00-07:00");

const signature = {
  id: "showcase-signature", name: "Harborlight",
  html: '<p><strong>Maya Chen</strong><br>Product Lead · Harborlight<br><a href="https://harborlight.example">harborlight.example</a></p>',
  text: "Maya Chen\nProduct Lead · Harborlight\nharborlight.example",
};

async function openSettings(page: Page, section: string) {
  await page.getByRole("button", { name: /^Settings/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings", exact: true });
  await settings.getByRole("button", { name: section, exact: true }).click();
  return settings;
}

type Scene = { name: string; capture: (page: Page) => Promise<void> };

async function waitForMessage(page: Page) {
  const frame = page.getByLabel("Message content", { exact: true });
  await expect(frame).toBeVisible();
  await expect.poll(() => frame.evaluate((element) => (element as HTMLIFrameElement).contentDocument?.body?.textContent?.trim().length ?? 0)).toBeGreaterThan(0);
}

async function openThread(page: Page, subject: RegExp) {
  await page.getByRole("option", { name: subject }).click();
  await expect(page.getByRole("heading", { name: subject })).toBeVisible();
  await waitForMessage(page);
}

/** Thumbnails load after the message renders; the capture must not race them. */
async function waitForThumbnail(page: Page, filename: string) {
  await expect(page.getByRole("button", { name: `Open ${filename}`, exact: true }).locator("img.attachment-thumbnail")).toBeVisible();
}

/** Browser-only demo key: no credentials or provider requests are involved. */
async function configureDemoAi(page: Page, areas: string[]) {
  const settings = await openSettings(page, "Providers");
  await settings.getByRole("button", { name: "Configure OpenAI", exact: true }).click();
  const openai = settings.getByRole("listitem").filter({ has: page.getByText("OpenAI", { exact: true }) });
  await openai.getByLabel("API Key", { exact: true }).fill("fictional-showcase-key");
  await openai.getByRole("button", { name: "Save Key", exact: true }).click();
  await expect(openai.getByText("API key saved", { exact: true })).toBeVisible();
  // The Providers page links to Settings & Models, as the sidebar entry does.
  await settings.getByRole("button", { name: "Settings & Models", exact: true }).first().click();
  await settings.getByRole("combobox", { name: "Provider", exact: true }).selectOption("openai");
  // Areas start on with a provider, so each scene shows only the ones it names.
  for (const area of ["Reading", "Writing", "Contacts"]) {
    await settings.getByRole("checkbox", { name: area, exact: true }).setChecked(areas.includes(area));
  }
  await page.keyboard.press("Escape");
  await expect(settings).toBeHidden();
}

async function prepareRenewal(page: Page) {
  await page.keyboard.press("2");
  const week = page.getByRole("region", { name: "Calendar week", exact: true });
  await week.getByRole("button", { name: /^Brightwater renewal call/ }).first().click();
  const context = page.getByRole("complementary", { name: "Meeting context", exact: true });
  await context.getByRole("button", { name: "Prepare", exact: true }).click();
  const preparation = page.getByRole("region", { name: "Preparation for Brightwater renewal call", exact: true });
  await expect(preparation).toHaveAttribute("aria-busy", "false");
  await expect(preparation).toContainText("interested in the analytics add-on");
  return preparation;
}

const scenes: Scene[] = [
  {
    name: "offered-dates",
    capture: async (page) => {
      await configureDemoAi(page, ["Writing"]);
      await page.evaluate(async () => {
        const path = "/src/data/client.ts";
        const { mailClient } = await import(/* @vite-ignore */ path) as typeof import("../../src/data/client");
        const read = mailClient.getThread.bind(mailClient);
        const find = mailClient.findTimes.bind(mailClient);
        const dates = [1, 2, 3];
        // Keep both the message and the simulated extraction in the same local week.
        const days = dates.map((day) => {
          const date = new Date();
          date.setDate(date.getDate() + day);
          return {
            sourceText: date.toLocaleDateString("en-US", { month: "short", day: "numeric" }),
            localDate: date.toLocaleDateString("sv-SE"), localStart: null, durationMinutes: null, timeZone: null,
          };
        });
        mailClient.getThread = async (...args) => {
          const result = await read(...args);
          const message = result.messages.at(-1);
          if (message && args[0] === "move-1on1") {
            message.bodyText = "Hi Maya, could we move our 1:1? I can do " + days.map(d => d.sourceText).join(", ") + ". Which day works for you?";
            message.bodyHtml = "<p>" + message.bodyText + "</p>";
          }
          return result;
        };
        mailClient.findTimes = async (...args) => ({
          ...await find(...args), proposedTimes: days, reason: "Daniel offered three dates.",
        });
      });
      await openThread(page, /Can we move our 1:1/);
      await page.getByRole("button", { name: "Find Times", exact: true }).click();
      const times = page.getByRole("region", { name: "Proposed times" });
      await expect(times.getByRole("checkbox")).toHaveCount(3);
      await expect(times.getByRole("button", { name: "Check Again" })).toBeEnabled();
    },
  },
  {
    name: "smime",
    capture: async (page) => {
      await page.evaluate(async () => {
        const path = "/src/data/client.ts";
        const { mailClient } = await import(/* @vite-ignore */ path) as typeof import("../../src/data/client");
        // Simulate the native verdict for this fictional signed message only.
        mailClient.messageTrust = async () => ({
          fromDomain: "harborlight.example", replyTo: null, authentication: null,
          smime: {
            kind: "detachedSigned", status: "trusted", digestAlgorithm: "SHA-256",
            signatureAlgorithm: "RSASSA-PKCS1-v1_5", signingTime: new Date().toISOString(),
            verifiedAt: new Date().toISOString(),
            certificate: {
              subject: "CN=Theo Alvarez", issuer: "CN=Harborlight Mail CA",
              sanEmails: ["theo@harborlight.example"], notBefore: "2026-01-01T00:00:00Z",
              notAfter: "2027-01-01T00:00:00Z", sha256Fingerprint: "ab".repeat(32),
            },
          },
        });
      });
      await openThread(page, /Design crit: onboarding flow v3/);
      await page.getByRole("button", { name: "S/MIME verified. View certificate" }).click();
      const certificate = page.getByRole("dialog", { name: "Signing Certificate" });
      await expect(certificate).toContainText("Harborlight Mail CA");
      await certificate.getByRole("button", { name: "Close" }).click();
      await expect(page.getByRole("button", { name: "S/MIME verified. View certificate" })).toBeVisible();
    },
  },

  {
    name: "approval",
    capture: async (page) => {
      await openThread(page, /Contract renewal — Brightwater Co-op/);
      await page.evaluate(async () => {
        const entry = "/tests/screenshots/approval.tsx";
        (await import(/* @vite-ignore */ entry)).showApproval();
      });
      const dialog = page.getByRole("dialog", { name: "Send approval" });
      await expect(dialog.getByRole("button", { name: "Send", exact: true })).toBeEnabled();
      await expect(dialog).toContainText("35 seats");
    },
  },
  {
    name: "published",
    capture: async (page) => {
      await page.keyboard.press("4");
      const notes = page.getByRole("region", { name: "Notes", exact: true });
      await notes.getByRole("list", { name: "Notes", exact: true }).getByRole("button", { name: /^Q4 launch/ }).click();
      await expect(notes.getByRole("textbox", { name: "Title", exact: true })).toHaveValue("Q4 launch");
      // Pair the editor with the actual publishing renderer, without uploading a note.
      await page.evaluate(async () => {
        const clientPath = "/src/data/client.ts";
        const renderer = "/src/notePublishing.ts";
        const { mailClient } = await import(/* @vite-ignore */ clientPath);
        const { renderPublishedNoteBody } = await import(/* @vite-ignore */ renderer);
        const note = await mailClient.getNote((await mailClient.findNoteByTitle("Q4 launch")).id);
        const preview = document.createElement("aside");
        preview.style.cssText = "position:fixed;right:22px;top:100px;z-index:9999;width:420px;padding:36px;border-radius:16px;background:#fff;color:#1d1a3d;box-shadow:0 15px 60px #18133140;font:17px/1.6 system-ui";
        preview.innerHTML = "<small>PUBLIC COPY</small><h1>Q4 launch</h1>" + renderPublishedNoteBody(note.body);
        document.body.append(preview);
      });
      await expect(page.locator("aside").filter({ hasText: "PUBLIC COPY" })).toContainText("Sign-off deck");
    },
  },
  {
    name: "profiles",
    capture: async (page) => {
      const settings = await openSettings(page, "Providers");
      await page.evaluate(() => {
        const profiles = ["Harborlight", "Personal"].map((name, i) => ({
          id: name, name, path: "/Users/maya/Profiles/" + name, isActive: !i, isOpen: true,
          isDefault: !i, isBuiltinDefault: false, createdAt: new Date().toISOString(), lastUsedAt: null,
          mailAccounts: [i ? "maya.chen@example.com" : "maya@harborlight.example"], calendarAccounts: [],
        }));
        Object.assign(window, { __TAURI_INTERNALS__: {
          invoke: async (command: string) => command === "profiles_snapshot" ? {
            activeProfileId: profiles[0].id, activeProfileName: profiles[0].name, activeDataDir: profiles[0].path,
            defaultProfileId: profiles[0].id, isCustomDir: true, profiles,
          } : null,
        } });
      });
      await settings.getByRole("button", { name: "App Profiles", exact: true }).click();
      await expect(settings.getByText(/Open now/).first()).toBeVisible();
    },
  },
  {
    name: "unanswered",
    capture: async (page) => {
      await configureDemoAi(page, ["Reading", "Writing"]);
      await page.keyboard.press("7");
      const name = "Unanswered Sent Follow-Up";
      const card = page.getByRole("article", { name, exact: true });
      await card.getByRole("switch").click();
      await card.getByRole("button", { name: `Run ${name} now` }).click();
      await page.getByRole("option", { name: /Pilot kickoff/ }).click();
      await expect(page.getByRole("button", { name: /Review Follow-Up/i })).toBeVisible();
    },
  },
  {
    name: "android",
    capture: async (page) => {
      // Render two instances of the mobile frontend with a fictional native bridge.
      await page.route("**/mobile-preview", async (route) => {
        const html = await (await page.request.get("/")).text();
        const preamble = html.match(/<script type="module">[^]*?<\/script>/)?.[0] ?? "";
        await route.fulfill({ contentType: "text/html", body: `<!doctype html>${preamble}
          <div id="root"></div><script type="module" src="/apps/mobile/main.tsx"></script>` });
      });
      await page.addInitScript(() => {
        const tasks = ["Send Marcus pricing for 35 seats", "Invite five pilot participants", "Review the onboarding flow", "Book a room for the design crit"];
        const notes = [["Brightwater renewal", "Marcus is considering an annual plan for 35 seats."], ["Q4 launch", "Start in North America. EU and APAC follow two days later."], ["Design crit", "Test the invitation step with five new teams."], ["Team standup", "Review the pilot on Thursday."]];
        Object.assign(window, { __TAURI_INTERNALS__: {
          invoke: async (cmd: string) => {
            if (cmd === "mobile_tasks") return { standalone: tasks.map((title, i) => ({
              id: String(i), title, status: "open", source: "standalone", kind: "action",
            })), fromNotes: [] };
            if (cmd === "mobile_notes") return notes.map(([title, preview], i) => ({
              id: String(i), title, preview, dailyDate: null, updatedAt: new Date().toISOString(),
            }));
            return null;
          },
        } });
      });
      await page.evaluate(() => {
        const grid = document.createElement("div");
        grid.style.cssText = "position:fixed;inset:0;z-index:99999;background:linear-gradient(125deg,#333183,#9f8bcb);display:flex;align-items:center;justify-content:center;gap:64px";
        for (const title of ["Notes", "Tasks"]) {
          const frame = document.createElement("iframe");
          frame.title = title;
          frame.src = "/mobile-preview";
          frame.style.cssText = "width:390px;height:800px;border:8px solid #161330;border-radius:35px";
          grid.append(frame);
        }
        // Illustrate the native widget next to the two live app views.
        const widget = document.createElement("section");
        widget.style.cssText = "width:350px;border-radius:26px;background:#faf9ff;color:#1d1a3d;padding:28px;font:19px/1.55 system-ui";
        widget.innerHTML = `<strong>Tasks <span style="float:right">＋</span></strong>
          <p>○&emsp;Send Marcus pricing for 35 seats</p><p>○&emsp;Invite five pilot participants</p>
          <p>○&emsp;Review the onboarding flow</p><small>Open ThreeStrands</small>`;
        grid.append(widget);
        document.body.append(grid);
      });
      for (const title of ["Notes", "Tasks"]) {
        const frame = page.frameLocator(`iframe[title="${title}"]`);
        await frame.getByRole("navigation").getByRole("button", { name: title }).click();
        await expect(frame.getByText(title === "Notes" ? "Brightwater renewal" : "Invite five pilot participants")).toBeVisible();
      }
    },
  },

  {
    name: "newsletter",
    capture: async (page) => {
      await openThread(page, /The Weekend Reader — Issue 112/);
      const context = page.getByRole("complementary", { name: "Conversation context", exact: true });
      await context.getByRole("button", { name: "Sender actions" }).click();
      for (const name of ["Unsubscribe", "Archive 2 conversations in Inbox", "Mute…", "New Split…"]) {
        await expect(page.getByRole("menuitem", { name, exact: true })).toBeVisible();
      }
      await expect(context.getByText("The Weekend Reader — Issue 111", { exact: true })).toBeVisible();
    },
  },
  {
    name: "trust",
    capture: async (page) => {
      await page.keyboard.press("g");
      await page.keyboard.press("a");
      await openThread(page, /Please confirm your billing details/);
      await page.getByRole("button", { name: /^Be careful:/ }).click();
      const trust = page.getByRole("group", { name: "Sender details: Be careful", exact: true });
      await expect(trust.getByRole("button", { name: "Show link", exact: true }).first()).toBeVisible();
      await trust.getByRole("button", { name: /^Details/ }).click();
      await expect(trust.getByText(/cloudline-payments.example/).first()).toBeVisible();
    },
  },
  {
    name: "inbox-zero",
    capture: async (page) => {
      await waitForMessage(page);
      // Clear only this isolated browser's fictional inbox using ordinary triage.
      const conversations = page.getByRole("option");
      while (await conversations.count()) {
        await conversations.first().click();
        await page.keyboard.press("e");
      }
      await expect(page.getByText("Inbox zero", { exact: true })).toBeVisible();
      const context = page.getByRole("complementary", { name: "Conversation context", exact: true });
      await expect(context.getByRole("heading", { name: "What's next", exact: true })).toBeVisible();
      await expect(context.getByRole("button", { name: "Open Today", exact: true })).toBeVisible();
      await page.getByRole("button", { name: "Dismiss", exact: true }).click();
    },
  },
  {
    name: "find-times",
    capture: async (page) => {
      await configureDemoAi(page, ["Writing"]);
      await openThread(page, /Contract renewal — Brightwater Co-op/);
      await page.getByRole("button", { name: "Find Times", exact: true }).click();
      const availability = page.getByRole("region", { name: "Availability", exact: true });
      await expect(availability.getByText("The conversation asks to meet next week.", { exact: true })).toBeVisible();
      await expect(availability.getByRole("button", { name: /^Draft Reply With \d+ Windows?$/ })).toBeEnabled();
      await expect(availability.getByRole("group", { name: "Open times", exact: true }).getByRole("checkbox", { checked: true }).first()).toBeVisible();
    },
  },
  {
    name: "signatures",
    capture: async (page) => {
      const settings = await openSettings(page, "Signatures");
      await settings.getByRole("button", { name: "Edit", exact: true }).click();
      const editor = page.getByRole("dialog", { name: "Edit Signature", exact: true });
      await expect(editor.getByRole("textbox", { name: "Plain Text", exact: true })).toHaveValue(signature.text);
      await expect(editor.getByRole("textbox", { name: "Signature Content", exact: true })).toContainText("Maya Chen");
      await editor.getByRole("button", { name: "Save", exact: true }).scrollIntoViewIfNeeded();
      await expect(editor.getByRole("button", { name: "Save", exact: true })).toBeInViewport();
      await expect(editor.getByRole("textbox", { name: "Name", exact: true })).toBeInViewport();
    },
  },
  {
    name: "inbox",
    capture: async (page) => {
      await openThread(page, /Q4 launch plan — final review/);
      await waitForThumbnail(page, "regional-rollout.png");
    },
  },
  {
    name: "split-inbox",
    capture: async (page) => {
      await page.getByRole("radio", { name: /^Maya Chen/ }).first().click();
      await page.getByRole("tab", { name: /Notifications/ }).click();
      await openThread(page, /PR #482: Faster thread search/);
    },
  },
  {
    name: "html-email",
    capture: async (page) => {
      await openThread(page, /Your flight to Lisbon is confirmed/);
    },
  },
  {
    name: "reply",
    capture: async (page) => {
      await configureDemoAi(page, ["Writing"]);
      await openThread(page, /Q4 launch plan — final review/);
      await waitForThumbnail(page, "regional-rollout.png");
      await page.getByLabel("Message content", { exact: true }).contentFrame().locator("body").click();
      await page.keyboard.press("r");
      const reply = page.getByRole("dialog", { name: "Reply Message" });
      await expect(reply).toBeVisible();
      await reply.getByRole("textbox", { name: "Message Body", exact: true }).fill("Staging by region sounds right to me — see you Thursday.");
      await expect(reply.getByRole("textbox", { name: "Message Signature", exact: true })).toContainText("Maya Chen");
      await reply.getByRole("button", { name: "Send", exact: true }).scrollIntoViewIfNeeded();
      await expect(reply.getByRole("button", { name: "Review", exact: true })).toBeVisible();
    },
  },
  {
    name: "command-palette",
    capture: async (page) => {
      await waitForMessage(page);
      await page.keyboard.press("ControlOrMeta+k");
      await expect(page.getByRole("dialog", { name: "Command Palette" })).toBeVisible();
    },
  },
  {
    name: "today-schedule",
    capture: async (page) => {
      await waitForMessage(page);
      await page.keyboard.press("t");
      await expect(page.getByText("Team standup").first()).toBeVisible();
    },
  },
  {
    name: "today",
    capture: async (page) => {
      await waitForMessage(page);
      await page.keyboard.press("0");
      const today = page.getByRole("region", { name: "Today", exact: true });
      await expect(today.getByRole("group", { name: "Day view", exact: true }).getByText("Team standup").first()).toBeVisible();
      await expect(today.getByRole("region", { name: "Planning Inbox", exact: true }).getByText("Send Marcus pricing for 35 seats", { exact: true })).toBeVisible();
    },
  },
  {
    name: "meeting-prep",
    capture: async (page) => {
      await prepareRenewal(page);
    },
  },
  {
    name: "follow-through",
    capture: async (page) => {
      const preparation = await prepareRenewal(page);
      await preparation.getByRole("button", { name: "Review Follow-through" }).click();
      const dialog = page.getByRole("dialog", { name: "Review Follow-through" });
      await dialog.getByRole("button", { name: "Add Decision" }).click();
      await dialog.getByLabel("Item 1", { exact: true }).fill("Renew the annual plan for 35 seats.");
      await dialog.getByRole("button", { name: "Add Action" }).click();
      await dialog.getByLabel("Item 2", { exact: true }).fill("Marcus will confirm the billing contact.");
      await dialog.getByLabel("Kind of Item 2").selectOption({ label: "Waiting On" });
      await dialog.getByRole("button", { name: "Add Action" }).click();
      await dialog.getByLabel("Item 3", { exact: true }).fill("Send the updated quote to Marcus.");
      await expect(dialog.getByRole("button", { name: "Save Follow-through" })).toBeEnabled();
    },
  },
  {
    name: "calendar-week",
    capture: async (page) => {
      await page.keyboard.press("2");
      await expect(page.getByRole("region", { name: "Calendar week" }).getByText("Q4 launch plan sign-off")).toBeVisible();
      await expect(page.getByRole("region", { name: "Open tasks", exact: true }).getByText("Send Marcus pricing for 35 seats", { exact: true })).toBeVisible();
    },
  },
  {
    name: "calendar-create",
    capture: async (page) => {
      await page.keyboard.press("2");
      await page.getByRole("button", { name: "New Event…", exact: true }).click();
      const event = page.getByRole("dialog", { name: "New Event", exact: true });
      await event.getByLabel("Title", { exact: true }).fill("Brightwater renewal call");
      await event.getByLabel("Invite People", { exact: true }).fill("marcus@brightwater.example");
      await event.getByLabel("Location", { exact: true }).fill("Video call");
      await expect(event.getByLabel("All Day", { exact: true })).toBeVisible();
      await event.getByLabel("Description", { exact: true }).fill("Review annual pricing for 35 seats and discuss the analytics add-on.");
      await expect(event.getByRole("button", { name: "Create Event", exact: true })).toBeEnabled();
      await expect(event.getByRole("combobox", { name: "Calendar", exact: true })).not.toHaveValue("");
    },
  },
  {
    name: "thread-assist",
    capture: async (page) => {
      await configureDemoAi(page, ["Reading"]);
      await openThread(page, /Contract renewal — Brightwater Co-op/);
      const brief = page.getByRole("region", { name: "Brief", exact: true });
      const suggestions = page.getByRole("region", { name: "Suggestions", exact: true });
      await page.getByRole("button", { name: "Get Brief", exact: true }).click();
      await expect(suggestions.getByText("Send Marcus pricing for 35 seats", { exact: true })).toBeVisible();
      await suggestions.getByText("From the email", { exact: true }).click();
      await expect(suggestions.locator("blockquote")).toBeVisible();
      await suggestions.getByRole("button", { name: "Add Task…", exact: true }).scrollIntoViewIfNeeded();
      await expect(suggestions.locator("blockquote")).toBeInViewport();
      await expect(suggestions.locator("blockquote")).toContainText("Could you send over updated pricing for 35 seats");
      await expect(brief.getByText("Brightwater is renewing its annual plan and needs pricing for 35 seats.", { exact: true })).toBeVisible();
    },
  },
  {
    name: "thread-chat",
    capture: async (page) => {
      await configureDemoAi(page, ["Reading"]);
      await openThread(page, /Q4 launch plan — final review/);
      await waitForThumbnail(page, "regional-rollout.png");
      await page.keyboard.press("q");
      const chat = page.getByRole("region", { name: "Ask about this conversation", exact: true });
      const question = chat.getByRole("textbox", { name: "Ask About This Conversation", exact: true });
      await question.fill("@Q4");
      await chat.getByRole("option", { name: /Q4-launch-plan-v7.pdf/ }).click();
      await question.press("End");
      await question.pressSequentially(" What changed in onboarding and how will we roll it out?");
      await chat.getByRole("checkbox", { name: "Search other mail", exact: true }).check();
      await chat.getByRole("combobox", { name: "Mail search scope" }).selectOption("all");
      await chat.getByRole("button", { name: "Ask", exact: true }).click();
      await expect(chat.getByRole("log")).toContainText("EU and APAC following 48 hours later");
      // Submitting can return the dock to read mode; reopen it to show shared files.
      const prompt = chat.getByRole("button", { name: "Ask about this conversation…", exact: true });
      if (await prompt.isVisible()) await prompt.click();
      await chat.getByRole("log").evaluate((element) => { element.scrollTop = 0; });
      await chat.getByRole("navigation", { name: "Sources" }).scrollIntoViewIfNeeded();
      await expect(chat.getByRole("navigation", { name: "Sources" })).toBeInViewport();
      await expect(chat.getByRole("list", { name: "Attachments shared with AI" })).toBeInViewport();
      await expect(chat.getByRole("log")).toContainText("Shared Q4-launch-plan-v7.pdf");
    },
  },
  {
    name: "inbox-assistants",
    capture: async (page) => {
      await configureDemoAi(page, ["Reading", "Writing"]);
      await page.keyboard.press("7");
      const workspace = page.getByRole("region", { name: "Inbox Assistants", exact: true });
      await expect(workspace).toBeVisible();
      for (const name of ["Stale Reads Summarizer", "Aging Reply Drafter", "Sender Hygiene Advisor"]) {
        const card = workspace.getByRole("article", { name, exact: true });
        await card.getByRole("switch", { name: `Enable ${name}`, exact: true }).click();
        await card.getByRole("button", { name: `Run ${name} now`, exact: true }).click();
      }
      const suggestions = workspace.getByRole("listbox", { name: "Inbox suggestions", exact: true });
      await expect(suggestions.getByRole("option").first()).toBeVisible();
    },
  },
  {
    name: "meeting-recording",
    capture: async (page) => {
      const settings = await openSettings(page, "Recording & Menu Bar");
      await settings.getByRole("checkbox", { name: "Record Meetings", exact: true }).check();
      await page.keyboard.press("Escape");
      await expect(settings).toBeHidden();
      await page.keyboard.press("2");
      const week = page.getByRole("region", { name: "Calendar week", exact: true });
      await week.getByRole("button", { name: /^Design crit: onboarding v3/ }).first().click();
      const context = page.getByRole("complementary", { name: "Meeting context", exact: true });
      await context.getByRole("button", { name: "Record", exact: true }).click();
      const indicator = page.getByRole("group", { name: "Recording", exact: true });
      const notice = page.getByRole("dialog", { name: "Recording Meetings", exact: true });
      await expect(notice.or(indicator)).toBeVisible();
      if (await notice.isVisible()) await notice.getByRole("button", { name: "Start Recording", exact: true }).click();
      await expect(indicator).toBeVisible();
      // The frozen clock would show a recording at 0:00; move it into the meeting.
      await page.clock.setFixedTime(new Date(frozenNow.getTime() + (12 * 60 + 34) * 1000));
      await indicator.getByRole("button", { name: /^Recording/ }).click();
      const controls = page.getByRole("region", { name: "Recording Controls", exact: true });
      await expect(controls.getByRole("timer", { name: "Recording time", exact: true })).toHaveText("12:34");
      await expect(controls.getByRole("button", { name: "Stop Recording", exact: true })).toBeVisible();
    },
  },
  {
    name: "tasks",
    capture: async (page) => {
      await page.keyboard.press("3");
      await expect(page.getByText("Sign off on the Q4 launch plan").first()).toBeVisible();
      await expect(page.getByText("Prepare the team retrospective agenda", { exact: true })).toBeVisible();
    },
  },
  {
    name: "goals",
    capture: async (page) => {
      await page.keyboard.press("3");
      const goals = page.getByRole("complementary", { name: "Goals" });
      // The Goals panel opens from the Tasks header.
      if (!(await goals.isVisible())) await page.getByRole("button", { name: "Goals", exact: true }).click();
      await goals.getByRole("button", { name: /^Ship onboarding v3 with the Q4 launch/ }).click();
      await expect(page.getByText("Sign off on the Q4 launch plan").first()).toBeVisible();
      await expect(page.getByText("Send Marcus pricing for 35 seats", { exact: true })).toBeHidden();
    },
  },
  {
    name: "contacts",
    capture: async (page) => {
      await page.keyboard.press("5");
      await expect(page.getByRole("heading", { name: "Priya Natarajan" })).toBeVisible();
      await expect(page.getByRole("heading", { name: "Recent emails" })).toBeVisible();
      await expect(page.getByText("priya.natarajan@harborlight.example", { exact: true })).toBeVisible();
    },
  },
  {
    name: "files",
    capture: async (page) => {
      // Supply the native preview response with the actual bundled image.
      // The browser demo has no Quick Look; no app behavior is changed.
      await page.evaluate(async () => {
        const modulePath = "/src/data/client.ts";
        const { mailClient } = await import(/* @vite-ignore */ modulePath);
        mailClient.filePreview = async (messageId: string, attachmentId: string) => {
          if (attachmentId !== "regional-rollout") return null;
          return mailClient.fetchAttachmentImage(messageId, attachmentId);
        };
      });
      await page.keyboard.press("6");
      const files = page.getByRole("region", { name: "Files", exact: true });
      await expect(files).toBeVisible();
      const attachments = files.getByRole("list", { name: "File list" });
      const plan = attachments.getByRole("listitem").filter({ hasText: "regional-rollout.png" });
      await expect(plan).toBeVisible();
      await expect(attachments.getByText("onboarding-v3-flows.png", { exact: true })).toBeVisible();
      await plan.getByRole("button", { name: "Star regional-rollout.png", exact: true }).click();
      await expect(plan.getByRole("button", { name: "Unstar regional-rollout.png", exact: true })).toBeVisible();
      await plan.locator(".file-list-select").click();
      const context = files.getByRole("complementary", { name: "File context" });
      await expect(context.getByRole("heading", { name: "regional-rollout.png", exact: true })).toBeVisible();
      await expect(context.locator(".file-detail-preview img")).toBeVisible();
      await expect(context.getByRole("button", { name: /Q4 launch plan — final review/ })).toBeVisible();
    },
  },
  {
    name: "notes",
    capture: async (page) => {
      await page.keyboard.press("4");
      const notes = page.getByRole("region", { name: "Notes", exact: true });
      await expect(notes.getByRole("button", { name: /^Today/ })).toHaveAttribute("aria-current", "true");
      await expect(notes.getByRole("textbox", { name: "Note text", exact: true })).toContainText("Launch week starts Thursday");
      await expect(notes.getByRole("textbox", { name: "Note text", exact: true })).toContainText("Team standup");
      const context = page.getByRole("complementary", { name: "Note context", exact: true });
      await expect(context.getByRole("button", { name: "Jump to Today", exact: true })).toBeVisible();
      await expect(context.getByText("Brightwater renewal call").first()).toBeVisible();
    },
  },
  {
    name: "notes-linked",
    capture: async (page) => {
      await page.keyboard.press("4");
      const notes = page.getByRole("region", { name: "Notes", exact: true });
      await notes.getByRole("list", { name: "Notes", exact: true }).getByRole("button", { name: /^Q4 launch/ }).click();
      await expect(notes.getByRole("textbox", { name: "Title", exact: true })).toHaveValue("Q4 launch");
      const backlinks = page.getByRole("complementary", { name: "Note context", exact: true }).getByRole("region", { name: /Backlinks/ });
      await expect(backlinks.getByRole("button", { name: /^(Monday|Tuesday), September 2[12], 2026 |^Roadmap sync / })).toHaveCount(3);
      await expect(backlinks).toContainText("Keep the afternoon clear for the Q4 launch checklist.");
    },
  },
  {
    name: "notes-meeting",
    capture: async (page) => {
      await page.keyboard.press("2");
      const week = page.getByRole("region", { name: "Calendar week", exact: true });
      await week.getByRole("button", { name: /^1:1 Daniel \/ Maya/ }).click();
      const context = page.getByRole("complementary", { name: "Meeting context", exact: true });
      await expect(context.getByRole("button", { name: "Add Note", exact: true })).toBeVisible();
      const series = context.getByRole("region", { name: /Series notes/ });
      await expect(series.getByRole("button", { name: /2026-09-18/ })).toBeVisible();
      await expect(series).toContainText("met with Daniel Kim for 1:1 Daniel / Maya");
      // Related mail and files load after the panel opens; don't capture the loading line.
      await expect(context.getByText("Finding related information…", { exact: true })).toBeHidden();
    },
  },
  {
    name: "saved-search",
    capture: async (page) => {
      // Saved searches are device-local; seed one as Save Search would store it.
      await page.evaluate(() => {
        localStorage.setItem("threestrands.savedSearches", JSON.stringify({ version: 1, searches: [
          { id: "showcase-launch", name: "Launch", query: "launch", accountId: "maya@harborlight.example", inboxOnly: false, messageFilters: [] },
        ] }));
      });
      await page.reload();
      await page.getByRole("radio", { name: /^Maya Chen/ }).first().click();
      await page.getByRole("tab", { name: "Launch", exact: true }).click();
      const results = page.getByRole("listbox", { name: "Launch", exact: true });
      await expect(results.getByRole("option", { name: /Q4 launch plan — final review/ })).toBeVisible();
      await expect(page.getByRole("textbox", { name: "Search Mail", exact: true })).toHaveValue("launch");
    },
  },
];

for (const theme of ["light", "dark"] as const) {
  test.describe(`${theme} theme`, () => {
    test.use({ colorScheme: theme });

    for (const scene of scenes) {
      test(scene.name, async ({ page, baseURL }) => {
        const foreignRequests: string[] = [];
        const origin = new URL(baseURL!).origin;
        await page.route("**/*", async (route) => {
          const url = new URL(route.request().url());
          if (url.protocol.startsWith("http") && url.origin !== origin) {
            foreignRequests.push(url.href);
            await route.abort();
          } else await route.continue();
        });
        await page.clock.setFixedTime(frozenNow);
        await page.addInitScript((value) => {
          try {
            localStorage.setItem("threestrands.theme", value);
          } catch {
            // The emulated color scheme still selects the theme.
          }
        }, theme);
        await page.addInitScript((value) => {
          const account = "maya@harborlight.example";
          localStorage.setItem("threestrands.demoSignatures", JSON.stringify({
            signatures: [value],
            defaults: [{ id: JSON.stringify([account, ""]), account, address: "", newSignatureId: value.id, replySignatureId: value.id }],
          }));
        }, signature);
        await page.goto("/");
        await expect(page.getByRole("heading", { name: /\d+ conversations?/ })).toBeVisible();

        await scene.capture(page);

        // Fonts and decoded images must settle before the reproducible capture.
        for (const frame of page.frames()) {
          await frame.evaluate(async () => {
            await document.fonts.ready;
            await Promise.all([...document.images].filter((image) => image.src).map((image) => image.decode()));
          });
        }
        expect(foreignRequests).toEqual([]);
        await expect(page.locator("vite-error-overlay")).toHaveCount(0);

        // Park the pointer so no hover tooltip or row highlight leaks into the shot.
        const viewport = page.viewportSize()!;
        await page.mouse.move(viewport.width - 1, viewport.height - 1);
        await page.screenshot({
          path: path.join(outputDir, theme, `${scene.name}.png`),
          animations: "disabled",
          caret: "hide",
        });
      });
    }
  });
}
