import { expect, test } from "@playwright/test";
import { addGmailAccount, connectCalendar } from "./googleOAuth";

test("selection formatting shortcuts prioritize clearing styles and return code to normal text", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const body = composer.getByRole("textbox", { name: "Message Body" });
  await composer.getByRole("textbox", { name: "Subject" }).fill("Formatting shortcuts");
  await body.fill("Selected words");
  await body.press("ControlOrMeta+a");
  await body.press("ControlOrMeta+b");
  await expect(body.locator("b, strong")).toHaveCount(1);
  const hints = composer.getByLabel("Formatting shortcuts");
  await expect(hints.getByText(/^Clear Formatting/)).toBeVisible();
  await expect(hints.getByText(/^Strikethrough/)).toBeHidden();
  await body.press("ControlOrMeta+Backslash");
  await expect(body.locator("b, strong")).toHaveCount(0);
  await expect(body).toHaveText("Selected words");
  await body.press("ControlOrMeta+Shift+0");
  await expect(body.locator("pre")).toHaveCount(1);
  await expect(composer.getByRole("status")).toHaveText("Draft saved");
  // Reopen the saved code block so the Normal Text undo is independent of
  // WebKit's grouping of consecutive formatBlock commands.
  await composer.getByRole("button", { name: "Save and Close Draft" }).click();
  await expect(composer).not.toBeVisible();
  await (await openFolders(page)).getByRole("button", { name: "Drafts" }).click();
  await page.getByRole("option", { name: /Formatting shortcuts/ }).click();
  await body.focus();
  await body.press("ControlOrMeta+a");
  await body.press("ControlOrMeta+0");
  await expect(body.locator("pre")).toHaveCount(0);
  await expect(body).toHaveText("Selected words");
  await body.press("ControlOrMeta+z");
  await expect(body.locator("pre")).toHaveCount(1);
  await body.press("ControlOrMeta+Shift+z");
  await expect(body.locator("pre")).toHaveCount(0);
  await expect(composer.getByRole("status")).toHaveText("Draft saved");
});

test("C opens a focused composer and autosave and polling preserve the body caret", async ({ page }) => {
  await page.clock.install();
  await page.goto("/");
  await expect(page.getByRole("button", { name: "New Message (c)" })).toBeVisible();
  await page.keyboard.press("c");
  const composer = page.getByRole("dialog", { name: "New Message" });
  await expect(composer.getByRole("textbox", { name: "To", exact: true })).toBeFocused();
  const body = composer.getByRole("textbox", { name: "Message Body" });
  await body.fill("Typed immediately after launch");
  await body.press("End");
  await page.clock.fastForward(10_000);
  await expect(body).toBeFocused();
  await expect(body).toHaveText("Typed immediately after launch");
  expect(await body.evaluate((element) => {
    const selection = window.getSelection();
    return Boolean(selection?.isCollapsed && element.contains(selection.anchorNode));
  })).toBe(true);
});

for (const mode of ["new", "reply"] as const) {
  test(`long ${mode} body grows with its text and keeps the final typed line visible`, async ({ page }) => {
    await page.goto("/");
    if (mode === "new") await page.getByRole("button", { name: "New Message (c)" }).click();
    else {
      await page.getByLabel("Message content", { exact: true }).contentFrame().locator("body").click();
      await page.keyboard.press("r");
    }
    const composer = page.getByRole("dialog", { name: mode === "new" ? "New Message" : "Reply Message" });
    const body = composer.getByRole("textbox", { name: "Message Body", exact: true });
    await body.fill("A long email paragraph.\n".repeat(80));
    await body.press("ControlOrMeta+End");
    await page.keyboard.type("The final line remains readable.");
    await expect.poll(() => body.evaluate((element) => element.scrollHeight - element.clientHeight)).toBeLessThanOrEqual(1);
    await expect.poll(() => body.evaluate((element) => {
      const selection = window.getSelection();
      if (!selection?.rangeCount) return false;
      const caret = selection.getRangeAt(0).getBoundingClientRect();
      const viewport = element.closest(".composer-content")!.getBoundingClientRect();
      return caret.height > 0 && caret.top >= viewport.top && caret.bottom <= viewport.bottom;
    })).toBe(true);
    await expect(composer.getByRole("button", { name: "Send", exact: true })).toBeInViewport({ ratio: 1 });
  });
}

test("C creates mail from the selected mailbox after switching accounts", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Mail Accounts", exact: true }).click();
  await addGmailAccount(settings);
  await page.keyboard.press("Escape");
  const rail = page.getByRole("radiogroup", { name: "Filter by account" });
  await rail.getByRole("radio", { name: "demo-2@example.com" }).click();
  await page.keyboard.press("c");
  const composer = page.getByRole("dialog", { name: "New Message" });
  await expect(composer.getByRole("combobox", { name: "Send From" })).toHaveValue("demo-2@example.com");
  await expect(composer.getByRole("combobox", { name: "Sending Address" })).toHaveCount(0);
  await expect.poll(() => page.evaluate(`import("/src/data/client.ts").then(async ({ mailClient }) => (await mailClient.listDrafts())[0]?.account)`)).toBe("demo-2@example.com");
});

async function openFolders(page: import("@playwright/test").Page) {
  await page.getByRole("button", { name: /Choose folder, current folder/ }).click();
  return page.getByRole("group", { name: "Folders" });
}

async function enableDraftReview(page: import("@playwright/test").Page) {
  await page.evaluate(() => {
    localStorage.setItem("threestrands.settings.ai.provider", "openai");
    localStorage.setItem("threestrands.settings.ai.features", JSON.stringify({ draftAssist: true }));
  });
  await page.evaluate('import("/src/aiSettings.ts").then(({ setAiApiKey }) => setAiApiKey("test-key"))');
  // Closing settings refreshes availability without reopening the draft.
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Close", exact: true }).click();
  await expect(settings).not.toBeVisible();
}

for (const name of [null, "A recipient with a very long display name that exceeds the panel width"]) {
  test(`long recipient ${name ? "names and email addresses" : "email addresses"} keep the compose panel free of a history person selector`, async ({ page }) => {
    await page.goto("/");
    await page.getByRole("button", { name: "New Message (c)" }).click();
    const composer = page.getByRole("dialog", { name: "New Message" });
    const email = "someone.with.a.long.address@a.very.long.organization.example.com";
    const otherEmail = "another.recipient.with.a.long.address@a.very.long.organization.example.com";
    const to = composer.getByRole("textbox", { name: "To", exact: true });
    await to.fill(name ? `${name} <${email}>` : email);
    await to.press(",");
    await to.fill(otherEmail);
    await to.press(",");
    await composer.getByRole("textbox", { name: "Subject" }).focus();
    const panel = page.getByRole("complementary", { name: "Compose context" });
    // The panel names the first recipient once, and a long name or address stays inside it.
    const about = panel.getByRole("region", { name: /^About / });
    await expect(about).toHaveCount(1);
    await expect(about.getByRole("heading")).toHaveText(name || email);
    expect(await panel.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true);
    await expect(panel.getByRole("group", { name: "Showing history with" })).toHaveCount(0);
    await expect(panel.getByRole("button", { name: /^Show history with / })).toHaveCount(0);
    await expect(panel.getByRole("list", { name: "Other people" })).toHaveCount(0);
    await expect(composer.getByRole("textbox", { name: "Subject" })).toBeFocused();
    await expect(composer.getByText(name || email, { exact: true })).toBeVisible();
    await expect(composer.getByText(otherEmail, { exact: true })).toBeVisible();
  });
}

test("reviews a new email in the composer, applies and undoes without sending, and saves the original", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "New Message (c)" }).click();
  await enableDraftReview(page);
  const composer = page.getByRole("dialog", { name: "New Message" });
  const panel = page.getByRole("region", { name: "Draft Review" });
  const body = composer.getByRole("textbox", { name: "Message Body" });
  await composer.getByRole("textbox", { name: "To", exact: true }).fill("client@example.com");
  await composer.getByRole("textbox", { name: "Subject" }).fill("An introduction");
  await body.fill("I help teams improve their workflow.");
  // One click reviews the draft; a goal is only for reviewing again.
  await composer.getByRole("button", { name: "Review", exact: true }).click();
  await expect(panel.getByRole("heading", { name: "Draft Review", exact: true })).toBeVisible();
  await expect(panel.getByRole("button", { name: "Apply Revision" })).toBeVisible();
  await expect(body).toHaveText("I help teams improve their workflow.");
  await panel.getByText("What was sent to", { exact: false }).click();
  await expect(panel.locator("details pre")).toHaveText("I help teams improve their workflow.");
  await panel.getByRole("textbox", { name: /Add a goal for this email/ }).fill("Get an introductory call");
  await panel.getByRole("button", { name: "Review Again" }).click();
  await expect(panel.getByText("Goal: Get an introductory call")).toBeAttached();
  await panel.getByRole("button", { name: "Apply Revision" }).click();
  await expect(body).toContainText("Would you be open to a brief conversation?");
  await expect(composer.getByRole("textbox", { name: "Subject" })).toBeFocused();
  await expect(body).toBeInViewport();
  await expect(composer.getByRole("button", { name: "Send", exact: true })).toBeInViewport();
  await expect(panel.getByRole("button", { name: "Review Again" })).toBeHidden();
  await panel.getByRole("button", { name: "Show Review" }).click();
  await expect(panel.getByRole("button", { name: "Review Again" })).toBeVisible();
  await panel.getByRole("button", { name: "Hide Review" }).click();
  await expect(composer.getByRole("status").filter({ hasText: "Draft saved" })).toHaveText("Draft saved");
  await panel.getByRole("button", { name: "Undo Revision" }).click();
  await expect(body).toHaveText("I help teams improve their workflow.");
  await composer.getByRole("button", { name: "Save and Close Draft" }).click();
  await (await openFolders(page)).getByRole("button", { name: /Drafts/ }).click();
  await page.getByRole("option", { name: /An introduction/ }).click();
  await expect(body).toHaveText("I help teams improve their workflow.");
  // A reopened draft starts with Draft Review closed and no goal.
  await expect(panel).toHaveCount(0);
  await composer.getByRole("button", { name: "Review", exact: true }).click();
  await expect(panel.getByRole("textbox", { name: /Add a goal for this email/ })).toHaveValue("");
});

for (const height of [600, 900]) {
  test(`inline reply keeps Send visible throughout draft review (${height}px)`, async ({ page }) => {
    await page.setViewportSize({ width: 1280, height });
    await page.goto("/");
    await enableDraftReview(page);
    await page.getByLabel("Message content", { exact: true }).contentFrame().locator("body").click();
    await page.keyboard.press("r");
    const reply = page.getByRole("dialog", { name: "Reply Message" });
    const body = reply.getByRole("textbox", { name: "Message Body" });
    await body.fill("Please let me know what you think.\n".repeat(60));
    await reply.getByRole("button", { name: "Review", exact: true }).click();
    const panel = reply.getByRole("region", { name: "Draft Review" });
    await expect(panel.getByRole("button", { name: "Apply Revision" })).toBeVisible();
    const send = reply.getByRole("button", { name: "Send", exact: true });
    await expect(send).toBeInViewport({ ratio: 1 });
    await panel.getByRole("button", { name: "Apply Revision" }).click();
    await expect(reply.getByRole("textbox", { name: "Subject" })).toBeFocused();
    await expect(body).toBeInViewport();
    expect(await body.evaluate((element) => element.scrollTop)).toBe(0);
    await expect(panel.getByRole("button", { name: "Review Again" })).toBeHidden();
    await expect(send).toBeInViewport({ ratio: 1 });
    await panel.getByRole("button", { name: "Show Review" }).click();
    await expect(panel.getByRole("button", { name: "Review Again" })).toBeVisible();
    await expect(send).toBeInViewport({ ratio: 1 });
    await page.setViewportSize({ width: 1000, height: height - 100 });
    await expect(send).toBeInViewport({ ratio: 1 });
  });
}

test("draft review protects changes made after requesting feedback", async ({ page }) => {
  await page.goto("/");
  await enableDraftReview(page);
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const panel = page.getByRole("region", { name: "Draft Review" });
  const body = composer.getByRole("textbox", { name: "Message Body" });
  await body.fill("Let me know your thoughts.");
  await composer.getByRole("button", { name: "Review", exact: true }).click();
  await expect(panel.getByRole("button", { name: "Apply Revision" })).toBeVisible();
  await body.fill("Keep this newer wording.");
  await panel.getByRole("button", { name: "Apply Revision" }).click();
  await expect(panel.getByRole("alert")).toContainText("Your draft changed");
  await expect(body).toHaveText("Keep this newer wording.");
});

test("saves an offline draft, restores after reload, sends once, and undoes", async ({ page, context }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  await context.setOffline(true);
  await composer.getByRole("textbox", { name: "To", exact: true }).fill("friend@example.com");
  await composer.getByRole("textbox", { name: "Subject" }).fill("Offline draft");
  await composer.getByRole("textbox", { name: "Message Body" }).fill("Hello j k e r a f — these are text, not inbox actions.");
  await expect(composer.getByRole("status")).toHaveText("Draft saved");
  await composer.getByRole("button", { name: "Save and Close Draft" }).click();
  await context.setOffline(false);
  await page.reload();
  const folders = await openFolders(page);
  await expect(folders.getByRole("button", { name: "Drafts" })).toContainText("1");
  await folders.getByRole("button", { name: "Drafts" }).click();
  await page.getByRole("option", { name: /Offline draft/ }).click();
  await expect(composer.getByRole("textbox", { name: "Message Body" })).toHaveText("Hello j k e r a f — these are text, not inbox actions.");
  await page.keyboard.press("ControlOrMeta+Enter");
  await expect(composer).not.toBeVisible();
  await page.getByRole("button", { name: "Undo Send", exact: true }).click();
  await expect(composer.getByRole("textbox", { name: "Subject" })).toHaveValue("Offline draft");
  await expect((await openFolders(page)).getByRole("button", { name: "Outbox" }).locator(".folder-menu-meta > span")).toHaveCount(0);
});

for (const paste of [
  { subject: "Pasted link", text: "https://example.com/docs", expected: "Read the docs", linkedText: "Read the docs" },
  { subject: "Pasted text", text: '<img src=x onerror=alert(1)> https://example.com/docs', expected: '<img src=x onerror=alert(1)> https://example.com/docs', linkedText: "https://example.com/docs" },
]) {
  test(`${paste.subject} supports undo and redo and survives autosave and reopening`, async ({ page }) => {
    await page.goto("/");
    await page.getByRole("button", { name: "New Message (c)" }).click();
    const composer = page.getByRole("dialog", { name: "New Message" });
    const body = composer.getByRole("textbox", { name: "Message Body" });
    await composer.getByRole("textbox", { name: "Subject" }).fill(paste.subject);
    await body.fill("Read the docs");
    await body.press("ControlOrMeta+a");
    // Supply clipboard data without relying on the host clipboard. The editor
    // still executes the real browser editing command and uses its undo stack.
    await body.evaluate((editor, text) => {
      const clipboardData = new DataTransfer();
      clipboardData.setData("text/plain", text);
      editor.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
    }, paste.text);
    await expect(body).toHaveText(paste.expected);
    await expect(body.locator("a")).toHaveAttribute("href", "https://example.com/docs");
    await expect(body.locator("a")).toHaveText(paste.linkedText);
    await expect(body.locator("img, script")).toHaveCount(0);
    await expect(composer.getByRole("status")).toHaveText("Draft saved");

    await body.press("ControlOrMeta+z");
    await expect(body).toHaveText("Read the docs");
    await expect(body.locator("a")).toHaveCount(0);
    await body.press("ControlOrMeta+Shift+z");
    await expect(body).toHaveText(paste.expected);
    await expect(body.locator("a")).toHaveAttribute("href", "https://example.com/docs");
    await expect(composer.getByRole("status")).toHaveText("Draft saved");

    await composer.getByRole("button", { name: "Save and Close Draft" }).click();
    await expect(composer).not.toBeVisible();
    await page.reload();
    await (await openFolders(page)).getByRole("button", { name: "Drafts" }).click();
    await page.getByRole("option", { name: new RegExp(paste.subject) }).click();
    await expect(body).toHaveText(paste.expected);
    await expect(body.locator("a")).toHaveAttribute("href", "https://example.com/docs");
    await expect(body.locator("img, script")).toHaveCount(0);
  });
}

test("Markdown paste supports undo and redo and survives draft reopening", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const body = composer.getByRole("textbox", { name: "Message Body" });
  await composer.getByRole("textbox", { name: "Subject" }).fill("Markdown clipboard");
  await body.fill("Replace this selection");
  const reopen = async () => {
    await composer.getByRole("button", { name: "Save and Close Draft" }).click();
    await expect(composer).not.toBeVisible();
    await page.reload();
    await (await openFolders(page)).getByRole("button", { name: "Drafts" }).click();
    await page.getByRole("option", { name: /Markdown clipboard/ }).click();
  };
  await reopen();
  await body.focus();
  await body.press("ControlOrMeta+a");
  await body.evaluate((editor) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", "**Packing guide**\nBring these supplies:\n\n- Tape\n- Labels");
    editor.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  });
  const expectFormatting = async () => {
    await expect(body.locator("strong, b")).toHaveText("Packing guide");
    await expect(body.locator("ul > li")).toHaveText(["Tape", "Labels"]);
  };
  await expectFormatting();
  await body.press("ControlOrMeta+z");
  await expect(body).toHaveText("Replace this selection");
  await body.press("ControlOrMeta+Shift+z");
  await expectFormatting();
  await expect(composer.getByRole("status")).toHaveText("Draft saved");

  await reopen();
  await expectFormatting();
});

test("Markdown paste turns a table into an editable table that survives draft reopening", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const body = composer.getByRole("textbox", { name: "Message Body" });
  await composer.getByRole("textbox", { name: "Subject" }).fill("Markdown table");
  await body.focus();
  await body.evaluate((editor) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", "| # | Epic | Hours |\n|---|------|------:|\n| 1 | **Mapping** | 6–12 |\n| 2 | API client | 12–20 |\n");
    editor.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  });
  const table = body.locator("table");
  const expectTable = async (firstEpic: string) => {
    await expect(table.locator("th")).toHaveText(["#", "Epic", "Hours"]);
    await expect(table.locator("tbody tr").first().locator("td")).toHaveText(["1", firstEpic, "6–12"]);
    await expect(table.locator("strong, b")).toHaveText(firstEpic);
    await expect(table.locator("td").nth(2)).toHaveCSS("text-align", "right");
  };
  await expectTable("Mapping");

  // Cell text is editable in place.
  await table.locator("strong, b").click();
  // End does not move to the line end in macOS WebKit; place the caret directly.
  await table.locator("strong, b").evaluate((bold) => window.getSelection()?.collapse(bold.firstChild, bold.textContent?.length ?? 0));
  await page.keyboard.type(" plan");
  await expectTable("Mapping plan");
  await expect(composer.getByRole("status")).toHaveText("Draft saved");

  await composer.getByRole("button", { name: "Save and Close Draft" }).click();
  await expect(composer).not.toBeVisible();
  await page.reload();
  await (await openFolders(page)).getByRole("button", { name: "Drafts" }).click();
  await page.getByRole("option", { name: /Markdown table/ }).click();
  await expectTable("Mapping plan");
});

test("Markdown paste keeps a copied rendered table", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const body = composer.getByRole("textbox", { name: "Message Body" });
  await composer.getByRole("textbox", { name: "Subject" }).fill("Copied rendered table");
  await body.focus();
  await body.evaluate((editor) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", "#\tEpic\tHours\n1\tHierarchy\t6–12\n");
    clipboardData.setData("text/html", '<p>From a chat</p><table><thead><tr><th>#</th><th>Epic</th><th align="right">Hours</th></tr></thead><tbody><tr><td>1</td><td><strong>Hierarchy</strong></td><td style="text-align: right">6–12</td></tr></tbody></table>');
    editor.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  });
  const table = body.locator("table");
  const expectTable = async () => {
    await expect(table.locator("th")).toHaveText(["#", "Epic", "Hours"]);
    await expect(table.locator("tbody tr").first().locator("td")).toHaveText(["1", "Hierarchy", "6–12"]);
    await expect(table.locator("strong, b")).toHaveText("Hierarchy");
    await expect(table.locator("th").nth(2)).toHaveCSS("text-align", "right");
    await expect(table.locator("td").nth(2)).toHaveCSS("text-align", "right");
  };
  await expectTable();
  await expect(body).toContainText("From a chat");
  await expect(composer.getByRole("status")).toHaveText("Draft saved");

  await composer.getByRole("button", { name: "Save and Close Draft" }).click();
  await expect(composer).not.toBeVisible();
  await page.reload();
  await (await openFolders(page)).getByRole("button", { name: "Drafts" }).click();
  await page.getByRole("option", { name: /Copied rendered table/ }).click();
  await expectTable();
});

test("Notes Markdown paste keeps one blank line between paragraphs", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
  const markdown = "## 9. Packing guide\n\nQuestion: Are the labels ready?\n\nResponse: They are ready.\n";
  await page.evaluate(`import("/src/data/client.ts").then(({ mailClient }) => mailClient.createNote("Clipboard spacing", ${JSON.stringify(markdown)}))`);
  await page.getByRole("button", { name: "Notes (4)", exact: true }).click();
  const notes = page.getByRole("region", { name: "Notes" });
  await notes.getByRole("button", { name: /^Clipboard spacing/ }).click();
  const note = notes.getByRole("textbox", { name: "Note text" });
  await note.press("ControlOrMeta+a");
  await note.press("ControlOrMeta+a");
  const copied = await note.evaluate((editor) => {
    const clipboardData = new DataTransfer();
    editor.dispatchEvent(new ClipboardEvent("copy", { clipboardData, bubbles: true, cancelable: true }));
    return { text: clipboardData.getData("text/plain"), html: clipboardData.getData("text/html") };
  });
  expect(copied.text).toBe(markdown.trimEnd());
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const body = composer.getByRole("textbox", { name: "Message Body" });
  await composer.getByRole("textbox", { name: "Subject" }).fill("Note clipboard spacing");
  await body.focus();
  await body.evaluate((editor, copied) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", copied.text);
    clipboardData.setData("text/html", copied.html);
    editor.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  }, copied);
  const expected = "9. Packing guide\n\nQuestion: Are the labels ready?\n\nResponse: They are ready.";
  expect(await body.innerText()).toBe(expected);
  await expect(body.locator("strong, b")).toHaveText("9. Packing guide");
  await expect(composer.getByRole("status")).toHaveText("Draft saved");

  await composer.getByRole("button", { name: "Save and Close Draft" }).click();
  await expect(composer).toBeHidden();
  await (await openFolders(page)).getByRole("button", { name: "Drafts" }).click();
  await page.getByRole("option", { name: /Note clipboard spacing/ }).click();
  expect(await body.innerText()).toBe(expected);
});

test("a reply keeps pasted indentation after clicking Send", async ({ page }) => {
  await page.clock.install();
  await page.goto("/");
  await page.getByLabel("Message content", { exact: true }).contentFrame().locator("body").click();
  await page.keyboard.press("r");
  const reply = page.getByRole("dialog", { name: "Reply Message" });
  const body = reply.getByRole("textbox", { name: "Message Body" });
  await body.focus();
  await body.evaluate((editor) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", "- Materials\n  - Paper\n    - Recycled stock");
    editor.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  });
  await reply.getByRole("button", { name: "Send", exact: true }).click();
  await expect(reply).not.toBeVisible();

  await (await openFolders(page)).getByRole("button", { name: "Outbox" }).click();
  const reader = page.getByRole("region", { name: "Outgoing message" });
  const message = reader.getByLabel("Message content", { exact: true }).contentFrame().locator("body");
  await expect.poll(async () => (await message.innerText()).replaceAll("\u00a0", " ").split("\n").slice(0, 3))
    .toEqual(["- Materials", "  - Paper", "    - Recycled stock"]);
});

test("paste without formatting replaces text, supports undo and redo, and survives reopening", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto("/");
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const body = composer.getByRole("textbox", { name: "Message Body" });
  await composer.getByRole("textbox", { name: "Subject" }).fill("Plain clipboard paste");
  await body.fill("Replace this selection");
  await body.press("ControlOrMeta+a");
  const text = '<b>Literal text</b>\nhttps://example.com';
  await page.evaluate(async (text) => {
    await navigator.clipboard.write([new ClipboardItem({
      "text/plain": new Blob([text], { type: "text/plain" }),
      "text/html": new Blob(['<b>Formatted clipboard</b><a href="https://example.com">Link</a>'], { type: "text/html" }),
    })]);
  }, text);
  await body.press("ControlOrMeta+Shift+v");
  await expect(body).toHaveText(text.replace("\n", ""));
  await expect(body.locator("b, a, img, script")).toHaveCount(0);
  await expect(body.locator("br")).toHaveCount(1);
  await expect(composer.getByRole("status")).toHaveText("Draft saved");
  await body.press("ControlOrMeta+z");
  await expect(body).toHaveText("Replace this selection");
  await body.press("ControlOrMeta+Shift+z");
  await expect(body).toHaveText(text.replace("\n", ""));
  await expect(composer.getByRole("status")).toHaveText("Draft saved");
  await composer.getByRole("button", { name: "Save and Close Draft" }).click();
  await expect(composer).not.toBeVisible();
  await page.reload();
  await (await openFolders(page)).getByRole("button", { name: "Drafts" }).click();
  await page.getByRole("option", { name: /Plain clipboard paste/ }).click();
  await expect(body).toHaveText(text.replace("\n", ""));
  await expect(body.locator("b, a, img, script")).toHaveCount(0);
});

test("reply shortcuts keep inbox actions out of the composer and forwarding starts unaddressed", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
  await page.getByLabel("Message content", { exact: true }).contentFrame().locator("body").click();
  await page.keyboard.press("r");
  const reply = page.getByRole("dialog", { name: "Reply Message" });
  await expect(reply).toBeVisible();
  await expect(page.getByRole("region", { name: "Conversation" }).getByRole("dialog", { name: "Reply Message" })).toBeVisible();
  await expect(reply.locator("xpath=parent::*")).toHaveClass(/message-stack/);
  await expect(reply.getByRole("button", { name: "Remove ThreeStrands" })).toBeVisible();
  const replyBody = reply.getByRole("textbox", { name: "Message Body" });
  await expect(replyBody).toHaveCSS("outline-style", "none");
  await expect(replyBody).toHaveCSS("padding-top", "12px");
  await replyBody.pressSequentially("jkeraf");
  await reply.getByRole("button", { name: "Attach Files" }).focus();
  await page.keyboard.press("e");
  await page.keyboard.press("Escape");
  await expect(reply).not.toBeVisible();
  await expect(page.getByRole("heading", { name: "3 conversations" })).toBeVisible();

  await page.getByLabel("Message content", { exact: true }).contentFrame().locator("body").click();
  await page.keyboard.press("a");
  const replyAll = page.getByRole("dialog", { name: "Reply Message" });
  await expect(replyAll.getByRole("heading", { name: "Reply All" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(replyAll).not.toBeVisible();

  await page.getByRole("button", { name: "Forward" }).click();
  const forward = page.getByRole("dialog", { name: "Forward Message" });
  await expect(forward.getByRole("textbox", { name: "To", exact: true })).toHaveValue("");
  await expect(forward.getByRole("textbox", { name: "Subject" })).toHaveValue("Fwd: Welcome to ThreeStrands");
});

test("HTML forwarding preserves formatting and blocked images after reopening, sending, and undo", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Forward", exact: true }).click();
  const composer = page.getByRole("dialog", { name: "Forward Message" });
  const preview = composer.getByRole("region", { name: "Forwarded message" });
  const frame = preview.getByLabel("Message content", { exact: true }).contentFrame();
  await expect(frame.locator("strong")).toHaveText("ThreeStrands");
  await expect(frame.locator("img")).not.toHaveAttribute("src");
  await expect(preview.getByRole("button", { name: "Load images" })).toBeVisible();
  const body = composer.getByRole("textbox", { name: "Message Body" });
  await expect(body).toBeEmpty();
  await body.fill("Please see the original message below.");
  await composer.getByRole("textbox", { name: "To", exact: true }).fill("friend@example.com");
  await composer.getByRole("button", { name: "Save and Close Draft" }).click();
  await page.reload();
  await (await openFolders(page)).getByRole("button", { name: "Drafts" }).click();
  await page.getByRole("option", { name: /Fwd: Welcome to ThreeStrands/ }).click();
  await expect(body).toHaveText("Please see the original message below.");
  await expect(frame.locator("strong")).toHaveText("ThreeStrands");
  await expect(frame.locator("img")).not.toHaveAttribute("src");
  await composer.getByRole("button", { name: "Send", exact: true }).click();
  await expect(composer).not.toBeVisible();
  await page.getByRole("button", { name: "Undo Send", exact: true }).click();
  await expect(body).toHaveText("Please see the original message below.");
  await expect(frame.locator("strong")).toHaveText("ThreeStrands");
  await expect(frame.locator("img")).not.toHaveAttribute("src");
});

for (const [key, heading] of [["r", "Reply"], ["a", "Reply All"], ["f", "Forward"], [null, "Reply"], [null, "Reply All"], [null, "Forward"]] as const) {
  test(`${key ?? `${heading} icon`} quotes only selected email text`, async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
    const body = page.getByLabel("Message content", { exact: true }).contentFrame().locator("body");
    await body.click();
    const selected = await body.evaluate((element) => {
      const walker = element.ownerDocument.createTreeWalker(element, NodeFilter.SHOW_TEXT);
      let node: Node | null;
      while ((node = walker.nextNode()) && !node.textContent?.trim()) { /* find visible text */ }
      if (!node) throw new Error("Message has no text to select");
      const range = element.ownerDocument.createRange();
      range.setStart(node, 0);
      range.setEnd(node, Math.min(12, node.textContent!.length));
      const selection = element.ownerDocument.defaultView!.getSelection()!;
      selection.removeAllRanges();
      selection.addRange(range);
      return selection.toString().trim();
    });
    if (key) await page.keyboard.press(key);
    else await page.getByRole("button", { name: heading, exact: true }).click();

    const reply = page.getByRole("dialog", { name: heading === "Forward" ? "Forward Message" : "Reply Message" });
    await expect(reply.getByRole("heading", { name: heading, exact: true })).toBeVisible();
    const editor = reply.getByRole("textbox", { name: "Message Body" });
    await expect(editor).toHaveText("");
    if (heading === "Forward") {
      const forwarded = reply.getByRole("region", { name: "Forwarded message" }).getByLabel("Message content", { exact: true }).contentFrame();
      await expect(forwarded.locator("blockquote")).toHaveText(selected);
      await expect(forwarded.locator("body")).not.toContainText("A keyboard-first inbox that keeps your mail on this device.");
      await reply.getByRole("button", { name: "Save and Close Draft" }).click();
      await (await openFolders(page)).getByRole("button", { name: /Drafts/ }).click();
      await page.getByRole("option", { name: /Fwd: Welcome to ThreeStrands/ }).click();
      await expect(forwarded.locator("blockquote")).toHaveText(selected);
      return;
    }
    await expect(editor).toBeFocused();
    const quoted = reply.locator('[aria-label="Quoted Text"]');
    await expect(quoted).toBeVisible();
    await expect(quoted.locator('blockquote[type="cite"]')).toContainText(selected);
    await expect(quoted).not.toContainText("A keyboard-first inbox that keeps your mail on this device.");
  });
}

for (const mailbox of ["Inbox", "Work"] as const) {
  test(`switching ${mailbox} conversations preserves reply all, resumes it in the thread, and supports g then d`, async ({ page }) => {
    await page.goto("/");
    if (mailbox === "Work") {
      await page.getByRole("button", { name: "Add Split Inbox", exact: true }).click();
      const settings = page.getByRole("dialog", { name: "Settings" });
      await settings.getByRole("textbox", { name: "Split Inbox Name" }).fill("Work");
      await settings.getByRole("combobox", { name: "Match By" }).selectOption("pattern");
      await settings.getByRole("textbox", { name: "Address Pattern" }).fill("t");
      await settings.getByRole("button", { name: "Add Split Inbox", exact: true }).click();
      await expect(settings.getByRole("textbox", { name: "Split Inbox Name" })).toHaveValue("");
      await settings.getByRole("button", { name: "Close", exact: true }).click();
      await page.getByRole("radio", { name: /^demo@example.com/ }).click();
      await page.getByRole("tab", { name: "Work" }).click();
    }
    await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
    await page.getByLabel("Message content", { exact: true }).contentFrame().locator("body").click();
    await page.keyboard.press("a");
    const reply = page.getByRole("dialog", { name: "Reply Message" });
    await expect(reply.getByRole("heading", { name: "Reply All" })).toBeVisible();
    await reply.getByRole("textbox", { name: "Message Body" }).fill("Keep this reply all draft");
    const list = page.getByRole("listbox", { name: mailbox });
    await list.getByRole("option", { name: /Phase 1: read and triage/ }).click();
    await expect(reply).toHaveCount(0);
    await expect(page.getByRole("region", { name: "Conversation" }).getByRole("heading", { name: "Phase 1: read and triage" })).toBeVisible();
    await list.getByRole("option", { name: /Welcome to ThreeStrands/ }).click();
    await page.getByRole("button", { name: "Resume Draft" }).click();
    await expect(reply.getByRole("textbox", { name: "Message Body" })).toHaveText("Keep this reply all draft");
    await list.getByRole("option", { name: /Phase 1: read and triage/ }).click();
    await expect(reply).toHaveCount(0);
    await page.keyboard.press("g");
    await page.keyboard.press("d");
    await page.getByRole("listbox", { name: "Drafts" }).getByRole("option", { name: /Welcome to ThreeStrands/ }).click();
    await expect(reply.getByRole("textbox", { name: "Message Body" })).toHaveText("Keep this reply all draft");
  });
}

for (const mode of ["new", "replyAll"] as const) {
  test(`standalone ${mode} fills the writing area down to its tools`, async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 1200 });
    await page.goto("/");
    await page.getByRole("heading", { name: "Welcome to ThreeStrands" }).waitFor();
    if (mode === "new") await page.getByRole("button", { name: "New Message (c)" }).click();
    else {
      await page.getByLabel("Message content", { exact: true }).contentFrame().locator("body").click();
      await page.keyboard.press("a");
    }
    const composer = page.getByRole("dialog", { name: mode === "new" ? "New Message" : "Reply Message" });
    await composer.getByRole("textbox", { name: "Message Body" }).fill("A short draft");
    if (mode === "replyAll") {
      await composer.getByRole("button", { name: "Save and Close Draft" }).click();
      await (await openFolders(page)).getByRole("button", { name: /Drafts/ }).click();
      await page.getByRole("option", { name: /Welcome to ThreeStrands/ }).click();
    }
    await expect.poll(() => composer.evaluate((element) => {
      const content = element.querySelector(".composer-content")!;
      const children = [...content.children].filter((child) => child.getBoundingClientRect().height > 0);
      const last = children.at(-1)!.getBoundingClientRect();
      return Math.abs(content.getBoundingClientRect().bottom - last.bottom);
    })).toBeLessThanOrEqual(1);
    await expect(composer.getByRole("button", { name: "Send", exact: true })).toBeInViewport({ ratio: 1 });
  });
}

for (const width of [900, 1280]) {
  test(`Reply Assist opens in the viewport over a long reply and Escape returns to compose (${width}px)`, async ({ page }) => {
    await page.setViewportSize({ width, height: 600 });
    await page.goto("/");
    await page.evaluate(() => {
      localStorage.setItem("threestrands.settings.ai.provider", "openai");
      localStorage.setItem("threestrands.settings.ai.features", JSON.stringify({ draftAssist: true, summarize: false, actionExtraction: false }));
    });
    // The app reads AI settings at startup (and again when Settings closes), as Draft Reply is offered only when it's on.
    await page.reload();
    await page.evaluate('import("/src/aiSettings.ts").then(({ setAiApiKey }) => setAiApiKey("test-key"))');
    await page.getByLabel("Message content", { exact: true }).contentFrame().locator("body").click();
    await page.keyboard.press("r");
    const reply = page.getByRole("dialog", { name: "Reply Message" });
    const editor = reply.getByRole("textbox", { name: "Message Body" });
    await editor.fill("A long quoted thread.\n".repeat(80));
    const tools = reply.getByRole("group", { name: "Writing tools" });
    const draftReply = tools.getByRole("button", { name: "Draft Reply", exact: true });
    await expect(draftReply).toHaveAttribute("title", /Draft a reply with AI/);
    await expect(draftReply.locator("kbd")).toHaveCount(0);
    await tools.scrollIntoViewIfNeeded();
    await expect(tools.getByRole("combobox", { name: "Signature" })).toHaveCount(0);
    await expect(draftReply).toBeInViewport();
    const review = tools.getByRole("button", { name: "Review", exact: true });
    await expect(review).toBeInViewport();
    const alignment = await tools.evaluate((element) => {
      const row = element.parentElement!;
      const buttons = Array.from(element.querySelectorAll("button"));
      const ai = buttons[0].getBoundingClientRect();
      const review = buttons.at(-1)!.getBoundingClientRect();
      const toggle = row.querySelector(".compose-quote-toggle")!.getBoundingClientRect();
      const composer = element.closest(".composer")!;
      const trashButton = composer.querySelector('[aria-label="Discard Draft"]')!;
      const trash = trashButton.getBoundingClientRect();
      const trashIcon = trashButton.querySelector("svg")!.getBoundingClientRect();
      const attach = composer.querySelector('[aria-label="Attach Files"]')!.getBoundingClientRect();
      const saved = composer.querySelector('[role="status"]')!.getBoundingClientRect();
      return {
        scrollWidth: row.scrollWidth, clientWidth: row.clientWidth,
        aiCenter: ai.y + ai.height / 2, reviewCenter: review.y + review.height / 2, toggleCenter: toggle.y + toggle.height / 2,
        reviewRight: review.right, trashIconRight: trashIcon.right,
        trashWidth: trash.width, trashHeight: trash.height, attachWidth: attach.width, attachHeight: attach.height,
        savedRight: saved.right, trashLeft: trash.left, trashRight: trash.right, composerRight: composer.getBoundingClientRect().right,
        toolsBorder: getComputedStyle(element).borderTopWidth, rowBorder: getComputedStyle(row).borderTopWidth,
        toolsBottom: element.getBoundingClientRect().bottom, footerTop: trash.top,
      };
    });
    expect(alignment.scrollWidth).toBeLessThanOrEqual(alignment.clientWidth);
    expect(Math.abs(alignment.reviewRight - alignment.trashIconRight)).toBeLessThan(1);
    expect(alignment.trashWidth).toBe(alignment.attachWidth);
    expect(alignment.trashHeight).toBe(alignment.attachHeight);
    expect(alignment.savedRight).toBeLessThanOrEqual(alignment.trashLeft);
    expect(alignment.trashRight).toBeLessThan(alignment.composerRight);
    if (width === 1280) {
      expect(Math.abs(alignment.aiCenter - alignment.toggleCenter)).toBeLessThan(1);
      expect(Math.abs(alignment.reviewCenter - alignment.toggleCenter)).toBeLessThan(1);
    }
    expect(alignment.toolsBorder).toBe("0px");
    expect(alignment.rowBorder).toBe("0px");
    expect(alignment.toolsBottom).toBeLessThanOrEqual(alignment.footerTop);

    await editor.press("ControlOrMeta+j");

    const assist = page.getByRole("dialog", { name: "Reply Assist" });
    await expect(assist).toBeInViewport({ ratio: 1 });
    await expect(assist.getByRole("textbox", { name: "Optional Short Instruction" })).toBeFocused();
    const box = await assist.boundingBox();
    expect(box).not.toBeNull();
    expect(Math.abs(box!.y + box!.height / 2 - 300)).toBeLessThan(24);

    await page.keyboard.press("Escape");
    await expect(assist).not.toBeVisible();
    await expect(reply).toBeVisible();
    await expect(editor).toBeFocused();
  });
}

test("reply send options support keyboard navigation and send-and-archive without losing draft edits", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
  await page.getByLabel("Message content", { exact: true }).contentFrame().locator("body").click();
  await page.keyboard.press("r");
  const reply = page.getByRole("dialog", { name: "Reply Message" });
  const body = reply.getByRole("textbox", { name: "Message Body" });
  await body.fill("Thanks for the introduction.");
  const trigger = reply.getByRole("button", { name: "Send Options" });
  await trigger.focus();
  await trigger.press("ArrowDown");
  const menu = reply.getByRole("menu", { name: "Send Options" });
  const later = menu.getByRole("menuitem", { name: "Send Later…" });
  const archive = menu.getByRole("menuitem", { name: "Send & Archive" });
  await expect(later).toBeFocused();
  await page.keyboard.press("End");
  await expect(archive).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(menu).not.toBeVisible();
  await expect(trigger).toBeFocused();
  await expect(body).toHaveText("Thanks for the introduction.");
  await trigger.click();
  await page.keyboard.press("Tab");
  await expect(menu).not.toBeVisible();
  await expect(reply.getByRole("button", { name: "Attach Files" })).toBeFocused();
  await trigger.click();
  await expect(archive).toBeInViewport({ ratio: 1 });
  const menuFits = await menu.evaluate((element) => {
    const menuBox = element.getBoundingClientRect();
    const composerBox = element.closest(".composer")!.getBoundingClientRect();
    return menuBox.left >= composerBox.left && menuBox.right <= composerBox.right && element.scrollWidth <= element.clientWidth;
  });
  expect(menuFits).toBe(true);
  await later.focus();
  await page.keyboard.press("ControlOrMeta+Shift+Enter");
  await expect(reply).not.toBeVisible();
  await expect(page.getByRole("listbox").getByRole("option").filter({ hasText: "Welcome to ThreeStrands" })).toHaveCount(0);
  await page.getByRole("button", { name: "Undo Send", exact: true }).click();
  await expect(body).toHaveText("Thanks for the introduction.");
});

test("removing an added reply recipient keeps the original recipient", async ({ page }) => {
  await page.goto("/");
  await page.getByLabel("Message content", { exact: true }).contentFrame().locator("body").click();
  await page.keyboard.press("r");
  const reply = page.getByRole("dialog", { name: "Reply Message" });
  const to = reply.getByRole("textbox", { name: "To", exact: true });

  await to.fill("added@example.com");
  await to.press("Enter");
  await reply.getByRole("button", { name: "Remove added@example.com" }).click();

  await expect(reply.getByRole("button", { name: "Remove ThreeStrands" })).toBeVisible();
  await expect(reply.getByRole("button", { name: "Remove added@example.com" })).toHaveCount(0);
});

test("Superhuman formatting shortcuts edit rich compose content and appear in help", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const body = composer.getByRole("textbox", { name: "Message Body" });

  await body.fill("Bold text");
  await body.press("ControlOrMeta+a");
  await body.press("ControlOrMeta+b");
  await expect(body.locator("b, strong")).toHaveText("Bold text");

  await body.fill("Italic text");
  await body.press("ControlOrMeta+a");
  await body.press("ControlOrMeta+i");
  await expect(body.locator("i, em")).toHaveText("Italic text");

  await body.fill("Underlined text");
  await body.press("ControlOrMeta+a");
  await body.press("ControlOrMeta+u");
  await expect(body.locator("u")).toHaveText("Underlined text");

  await body.fill("ThreeStrands");
  await body.press("ControlOrMeta+a");
  await body.press("ControlOrMeta+k");
  const linkDialog = page.getByRole("dialog", { name: "Insert Link" });
  await linkDialog.getByRole("textbox", { name: "Link URL" }).fill("threestrands.local");
  await linkDialog.getByRole("button", { name: "Insert Link" }).click();
  await expect(linkDialog).toHaveCount(0);
  await expect(body.locator("a")).toHaveAttribute("href", "https://threestrands.local");
  await expect(body.locator("a")).toHaveText("ThreeStrands");

  await body.fill("One");
  await body.press("ControlOrMeta+a");
  await body.press("ControlOrMeta+Shift+7");
  await expect(body.locator("ol > li")).toHaveText("One");

  await body.fill("Quoted");
  await body.press("ControlOrMeta+a");
  await body.press("ControlOrMeta+Shift+9");
  await expect(body.locator("blockquote")).toHaveText("Quoted");

  await body.fill("const answer = 42;");
  await body.press("ControlOrMeta+a");
  await body.press("ControlOrMeta+Shift+0");
  await expect(body.locator("pre")).toHaveText("const answer = 42;");
  await body.press("ControlOrMeta+Shift+0");
  await expect(body.locator("pre")).toHaveCount(0);


  await composer.getByRole("button", { name: "Save and Close Draft" }).click();
  await page.keyboard.press("Shift+/");
  const help = page.getByRole("dialog", { name: "Keyboard Shortcuts" });
  await expect(help.getByText("Bold", { exact: true })).toBeVisible();
  await expect(help.getByText("Hyperlink", { exact: true })).toBeVisible();
  await expect(help.getByText("Decrease Indent", { exact: true })).toBeVisible();
  await expect(help.getByText("Code Block", { exact: true })).toBeVisible();
});

for (const { width, lists, codeBlock } of [
  { width: 1920, lists: ["Bulleted List", "Numbered List"], codeBlock: true },
  { width: 1600, lists: [], codeBlock: true },
  { width: 1500, lists: [], codeBlock: false },
]) {
  test(`selection hints show ${lists.join(" and ") || "no list formats"} to stay on one line at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    await page.goto("/");
    await page.getByRole("button", { name: "New Message (c)" }).click();
    const body = page.getByRole("dialog", { name: "New Message" }).getByRole("textbox", { name: "Message Body" });
    await body.fill("Some text");
    await body.press("ControlOrMeta+a");
    const hints = page.getByLabel("Formatting shortcuts");
    for (const title of ["Bold", "Italics", "Clear Formatting", "Hyperlink", "Normal Text"]) await expect(hints.getByText(title)).toBeVisible();
    await expect(hints.getByText("Code Block")).toBeVisible({ visible: codeBlock });
    await expect(hints.getByText("Strikethrough")).toBeHidden();
    for (const title of ["Bulleted List", "Numbered List"]) await expect(hints.getByText(title)).toBeVisible({ visible: lists.includes(title) });
    const rows = await hints.evaluate((element) => new Set(Array.from(element.children)
      .filter((hint) => getComputedStyle(hint).display !== "none")
      .map((hint) => Math.round(hint.getBoundingClientRect().top))).size);
    expect(rows).toBe(1);
  });
}

test("typing a code fence starts a code block and Enter on its empty last line leaves it", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const body = page.getByRole("dialog", { name: "New Message" }).getByRole("textbox", { name: "Message Body" });

  await body.fill("Before");
  await body.press("End");
  await body.press("Enter");
  await body.pressSequentially("```");
  await body.press("Enter");
  await body.pressSequentially("if (ready) {");
  await body.press("Enter");
  await body.pressSequentially("  go();");
  await body.press("Enter");
  await body.press("Enter");
  await body.pressSequentially("After");
  await expect(body.locator("pre")).toHaveCount(1);
  expect(await body.locator("pre").evaluate((pre) => pre.innerText.replace(/\n$/, ""))).toBe("if (ready) {\n  go();");
  expect(await body.evaluate((editor) => editor.innerText.trim())).toBe("Before\nif (ready) {\n  go();\nAfter");
});

test("attachment selection and removal survive autosave; invalid recipients keep the draft", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  await composer.getByRole("textbox", { name: "Subject" }).fill("Files");
  const picker = page.waitForEvent("filechooser");
  await composer.getByRole("textbox", { name: "Subject" }).press("ControlOrMeta+Shift+a");
  await (await picker).setFiles({ name: "résumé.txt", mimeType: "text/plain", buffer: Buffer.from("attachment bytes") });
  await expect(composer.getByText("résumé.txt", { exact: false })).toBeVisible();
  await expect(composer.getByRole("list", { name: "Attachments" })).toBeInViewport();
  await composer.getByRole("button", { name: "Remove résumé.txt" }).click();
  await expect(composer.getByText("résumé.txt", { exact: false })).not.toBeVisible();
  await composer.getByRole("button", { name: "Send", exact: true }).click();
  await expect(composer.getByRole("alert")).toContainText("Add at least one recipient");
  await expect(composer).toBeVisible();
});

test("a new message opens as the conversation pane instead of a modal window", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const reader = page.getByRole("region", { name: "Conversation" });
  const composer = page.getByRole("dialog", { name: "New Message" });
  await expect(reader.getByRole("dialog", { name: "New Message" })).toBeVisible();
  await expect(composer.locator("xpath=parent::*")).toHaveClass(/draft-message-stack/);
  await expect(reader.getByRole("heading", { name: "Welcome to ThreeStrands" })).toHaveCount(0);
  await expect(composer).not.toHaveAttribute("aria-modal", "true");
});

test("the command palette can send from a composer and the outbox records simulated delivery", async ({ page }) => {
  await page.clock.install();
  await page.goto("/");
  await page.getByRole("button", { name: "New Message (c)" }).click();
  await page.getByRole("textbox", { name: "To", exact: true }).fill("friend@example.com");
  await page.getByRole("textbox", { name: "Subject" }).fill("Palette send");
  await page.keyboard.press("ControlOrMeta+k");
  await page.getByRole("textbox", { name: "Filter Commands" }).fill("Send draft");
  await page.getByRole("button", { name: /Send Draft/ }).click();
  await expect(page.getByRole("dialog", { name: "New Message" })).not.toBeVisible();
  await (await openFolders(page)).getByRole("button", { name: "Outbox" }).click();
  await expect(page.getByRole("listbox", { name: "Outbox" })).toContainText("Undo available");
  // The Outbox reads like any folder: the selected send opens in the reader.
  const reader = page.getByRole("region", { name: "Outgoing message" });
  await expect(reader.getByRole("heading", { name: "Palette send" })).toBeVisible();
  await expect(reader).toContainText("From demo@example.com");
  await expect(reader.getByRole("button", { name: "Undo Send", exact: true })).toBeVisible();
  // Once delivered, the message leaves the Outbox; Sent is where it lives.
  await page.clock.fastForward(11000);
  await (await openFolders(page)).getByRole("button", { name: "Outbox" }).click();
  await expect(page.getByRole("listbox", { name: "Outbox" })).toContainText("No outgoing messages.");
  await expect(page.getByRole("region", { name: "Outgoing message" })).toHaveCount(0);
});

test("Sent is a folder in the folder menu and on g then s", async ({ page }) => {
  await page.goto("/");
  await (await openFolders(page)).getByRole("button", { name: /Sent/ }).click();
  await expect(page.getByRole("button", { name: "Choose folder, current folder Sent" })).toBeVisible();
  await expect(page.getByRole("listbox", { name: "Sent" })).toBeVisible();
  await page.keyboard.press("g");
  await page.keyboard.press("i");
  await expect(page.getByRole("button", { name: "Choose folder, current folder Inbox" })).toBeVisible();
  await page.keyboard.press("g");
  await page.keyboard.press("s");
  await expect(page.getByRole("listbox", { name: "Sent" })).toBeVisible();
});

for (const [from, to] of [["To", "Cc"], ["To", "Bcc"], ["Cc", "To"], ["Cc", "Bcc"], ["Bcc", "To"], ["Bcc", "Cc"]]) {
  test(`a recipient badge moves from ${from} into ${to}`, async ({ page }) => {
    await page.goto("/");
    await page.getByRole("button", { name: "New Message (c)" }).click();
    const composer = page.getByRole("dialog", { name: "New Message" });
    await composer.getByRole("button", { name: "To", exact: true }).click();
    const sourceInput = composer.getByRole("textbox", { name: from, exact: true });
    const targetInput = composer.getByRole("textbox", { name: to, exact: true });
    await sourceInput.fill('"Doe, Jane" <friend@example.com>');
    await sourceInput.press("Enter");
    const source = sourceInput.locator("xpath=../..");
    const target = targetInput.locator("xpath=../..");
    await source.locator(".recipient-chip").dragTo(targetInput);
    await expect(source.locator(".recipient-chip")).toHaveCount(0);
    await expect(target.locator(".recipient-chip", { hasText: "Doe, Jane" })).toHaveCount(1);
    await expect(targetInput).toHaveValue("");
    // A label is also a drop target, including the To toggle button.
    await target.locator(".recipient-chip").dragTo(source.locator(":scope > label, :scope > button"));
    await expect(source.locator(".recipient-chip", { hasText: "Doe, Jane" })).toHaveCount(1);
    await expect(target.locator(".recipient-chip")).toHaveCount(0);
  });
}

for (const theme of ["light", "dark"] as const) {
  test(`composer fits a small window in ${theme} mode`, async ({ page }, testInfo) => {
    await page.emulateMedia({ colorScheme: theme });
    await page.setViewportSize({ width: 900, height: 600 });
    await page.goto("/");
    await page.getByRole("button", { name: "New Message (c)" }).click();
    await page.getByRole("textbox", { name: "To", exact: true }).fill("Jane <jane@example.com>");
    await page.getByRole("textbox", { name: "Subject" }).fill("A quick update");
    await page.getByRole("textbox", { name: "Message Body" }).fill("Hi Jane,\n\nI've attached my notes from today. Let me know what you think.\n\nThanks!");
    await page.getByRole("button", { name: "To", exact: true }).click();
    await expect(page.getByRole("button", { name: "Send", exact: true })).toBeInViewport();
    await expect(page.getByRole("button", { name: "Save and Close Draft" })).toBeInViewport();
    await expect(page.getByRole("dialog").getByRole("status")).toHaveText("Draft saved");
    await page.screenshot({ path: testInfo.outputPath(`composer-${theme}.png`) });
  });
}

test("a mailto link in a message starts a prefilled draft in ThreeStrands", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
  const frame = page.getByLabel("Message content", { exact: true }).contentFrame();
  await frame.locator("body").evaluate((body) => {
    const link = body.ownerDocument.createElement("a");
    link.href = "mailto:jane@example.com?cc=alex@example.com&subject=Quarterly%20plan&body=Hi%20Jane%2C%0D%0ASee%20below.&attach=%2Fetc%2Fpasswd";
    link.textContent = "Write to Jane";
    body.append(link);
  });

  await frame.getByRole("link", { name: "Write to Jane" }).click();

  const composer = page.getByRole("dialog", { name: "New Message" });
  await expect(composer.getByRole("button", { name: "Remove jane@example.com" })).toBeVisible();
  await expect(composer.getByRole("button", { name: "Remove alex@example.com" })).toBeVisible();
  await expect(composer.getByRole("textbox", { name: "Subject" })).toHaveValue("Quarterly plan");
  await expect(composer.getByRole("textbox", { name: "Message Body" })).toContainText("Hi Jane,");
  await expect(composer.getByRole("textbox", { name: "Message Body" })).toContainText("See below.");
  await expect(composer.getByRole("button", { name: /^Remove .*passwd/ })).toHaveCount(0);
});

test("scheduled send survives reload, reschedules, and requires confirmation after a missed time", async ({ page }) => {
  await page.clock.install({ time: new Date("2026-10-10T12:00:00Z") });
  await page.goto("/");
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  await composer.getByRole("textbox", { name: "To", exact: true }).fill("test@example.com");
  await composer.getByRole("textbox", { name: "Subject" }).fill("A scheduled email");
  await composer.getByRole("textbox", { name: "Message Body" }).fill("Preserved scheduled content");
  await composer.getByRole("button", { name: "Send Options" }).click();
  await expect(composer.getByRole("menuitem")).toHaveCount(1);
  await expect(composer.getByRole("menuitem", { name: "Send Later…", exact: true })).toHaveAttribute("aria-keyshortcuts", "Meta+Shift+L Control+Shift+L");
  await composer.getByRole("menuitem", { name: "Send Later…" }).click();
  const picker = page.getByRole("dialog", { name: "Send Later" });
  await expect(picker).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(picker).not.toBeVisible();
  await expect(composer.getByRole("textbox", { name: "Message Body" })).toHaveText("Preserved scheduled content");
  expect(await page.evaluate(() => JSON.parse(localStorage.getItem("threestrands.demoCorrespondence")!).outbox)).toHaveLength(0);
  await page.keyboard.press("ControlOrMeta+Shift+L");
  await expect(picker).toBeVisible();
  await picker.getByLabel("Schedule timezone").fill("UTC");
  await picker.getByLabel("Scheduled date and time").fill("2026-10-11T09:00");
  await picker.getByRole("button", { name: "Send Later" }).click();
  await expect(composer).not.toBeVisible();
  await page.reload();
  await (await openFolders(page)).getByRole("button", { name: /Outbox/ }).click();
  const item = page.getByRole("option").filter({ hasText: "A scheduled email" });
  await expect(item).toContainText("scheduled");
  await item.click();
  const detail = page.getByRole("region", { name: "Outgoing message" });
  await expect(detail.getByLabel("Message content", { exact: true }).contentFrame().locator("body")).toContainText("Preserved scheduled content");
  await detail.getByRole("button", { name: "Reschedule", exact: true }).click();
  const reschedule = page.getByRole("dialog", { name: "Reschedule Email" });
  await reschedule.getByLabel("Scheduled date and time").fill("2026-10-12T09:00");
  await reschedule.getByRole("button", { name: "Reschedule" }).click();
  await page.clock.setSystemTime(new Date("2026-10-12T09:01:01Z"));
  await page.reload();
  await (await openFolders(page)).getByRole("button", { name: /Outbox/ }).click();
  await expect(item).toContainText("Scheduled time missed");
  await expect(detail).toContainText("Scheduled time missed");
  await expect(detail.getByRole("button", { name: "Send now", exact: true })).toBeVisible();
  await detail.getByRole("button", { name: "Send now", exact: true }).click();
  await detail.getByRole("button", { name: "Undo Send", exact: true }).click();
  await expect(composer.getByRole("textbox", { name: "Message Body" })).toHaveText("Preserved scheduled content");
});

test("peer scheduled visibility cannot send or restore message content", async ({ page }) => {
  await page.addInitScript(() => {
    localStorage.setItem("threestrands.demoCorrespondence", JSON.stringify({ drafts: [], outbox: [], summaries: [{
      operationId: "peer-job", ownerInstallationId: "peer-owner", ownerSyncDeviceId: null,
      ownerNameAtCreation: "MacBook", account: "me@example.com", subject: "Peer scheduled email",
      scheduledAt: 1, timeZone: "UTC", state: "scheduled", blockedReason: null,
      reportRevision: 1, statusChangedAt: 1,
    }] }));
  });
  await page.goto("/");
  await (await openFolders(page)).getByRole("button", { name: /Outbox/ }).click();
  const item = page.getByRole("option").filter({ hasText: "Peer scheduled email" });
  await expect(item).toContainText("Awaiting an update from MacBook");
  await expect(item).not.toContainText("@example.com>");
  const detail = page.getByRole("region", { name: "Outgoing message" });
  await expect(detail).toContainText("Scheduled time passed; awaiting an update from MacBook");
  await expect(detail).toContainText("Manage on MacBook");
  await expect(detail.getByRole("button")).toHaveCount(0);
});

test("the composer uses one From picker for a multi-identity account and records the choice", async ({ page }) => {
  await page.goto("/");
  // Make the demo account report two sending identities, using the existing
  // demo mail client (no new mock framework) — the browser-preview account is
  // normally single-identity, which hides the picker.
  await page.evaluate(`import("/src/data/client.ts").then(({ mailClient }) => {
    mailClient.listIdentities = async () => [
      { address: "demo@example.com" },
      { address: "work@example.com", displayName: "Work" },
    ];
    window.__lastSetFrom = undefined;
    mailClient.setDraftFrom = async (id, from) => {
      window.__lastSetFrom = from;
      const drafts = await mailClient.listDrafts();
      const draft = drafts.find((d) => d.id === id) ?? drafts[0];
      return { ...draft, from, revision: draft.revision + 1 };
    };
  })`);
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const picker = composer.getByRole("combobox", { name: "Send From" });
  await expect(picker).toBeVisible();
  // Native <option>s are not "visible" while the select is closed; assert the
  // option exists and that selecting it drives the backend call instead.
  await expect(picker.locator("option")).toHaveCount(2);
  await picker.selectOption("identity:work@example.com");
  // The chosen identity reached setDraftFrom.
  await expect.poll(() => page.evaluate(() => (window as unknown as { __lastSetFrom?: string }).__lastSetFrom)).toBe("work@example.com");
});


for (const noNotice of [false, true]) {
  test(`Find Times at 9:55 ${noNotice ? "allows a 10 a.m. window with no minimum notice" : "gives one hour of notice by default"}`, async ({ page }) => {
    await page.clock.setFixedTime(new Date("2026-12-09T14:55:00Z"));
    await page.goto("/");
    await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
    const settings = page.getByRole("dialog", { name: "Settings" });
    await settings.getByRole("button", { name: "Profiles", exact: true }).click();
    const notice = settings.getByRole("combobox", { name: "Minimum Notice" });
    await expect(notice).toHaveValue("60");
    if (noNotice) await notice.selectOption("0");
    await settings.getByRole("button", { name: "Calendar Accounts", exact: true }).click();
    await connectCalendar(settings);
    await settings.getByRole("button", { name: "Close", exact: true }).click();

    await page.getByRole("button", { name: "New Message (c)" }).click();
    const composer = page.getByRole("dialog", { name: "New Message" });
    await composer.getByRole("textbox", { name: "To", exact: true }).fill("client@outside.org");
    await composer.getByRole("textbox", { name: "Subject" }).fill("Find a time together");
    const availability = page.getByRole("complementary", { name: "Compose context" }).getByRole("region", { name: "Availability" });
    await availability.getByRole("button", { name: "Find Times", exact: true }).click();
    await expect(availability.getByRole("checkbox", { name: new RegExp(`Include Wed, Dec 9.*${noNotice ? "10" : "11"}:00`) })).toBeChecked();
    if (!noNotice) await expect(availability.getByRole("checkbox", { name: /Include Wed, Dec 9.*10:00/ })).toHaveCount(0);
  });
}

test("Find Times includes selected coworkers and marks their inaccessible calendars", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Calendar Accounts", exact: true }).click();
  await connectCalendar(settings);
  await settings.getByRole("button", { name: "Close", exact: true }).click();
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const to = composer.getByRole("textbox", { name: "To", exact: true });
  await to.fill("coworker@example.com");
  await to.press(",");
  await to.fill("client@outside.org");
  await to.press(",");
  await composer.getByRole("textbox", { name: "Subject" }).fill("Find a time together");
  const availability = page.getByRole("complementary", { name: "Compose context" }).getByRole("region", { name: "Availability" });
  await availability.getByRole("button", { name: "Find Times", exact: true }).click();
  await expect(availability.getByRole("button", { name: "Flexible Windows" })).toHaveAttribute("aria-pressed", "true");
  await expect(availability.getByRole("button", { name: /^Insert \d+ Windows?$/ })).toBeEnabled();
  const coworker = availability.getByRole("checkbox", { name: "coworker@example.com" });
  await expect(coworker).not.toBeChecked();
  await expect(availability.getByRole("group", { name: "Include coworkers" }).getByRole("checkbox")).toHaveCount(1);
  await coworker.check();
  await expect(availability.getByRole("note")).toContainText("Couldn’t check coworker@example.com");
  await availability.getByRole("button", { name: "Mornings", exact: true }).click();
  await expect(coworker).toBeChecked();
  await expect(availability.getByRole("note")).toContainText("Couldn’t check coworker@example.com");
  await expect(availability.getByRole("button", { name: /^Insert \d+ Windows?$/ })).toBeDisabled();
  await availability.getByRole("button", { name: "Specific Times" }).click();
  await expect(availability.getByRole("button", { name: /^Insert \d+ Times?$/ })).toBeEnabled();
  await coworker.uncheck();
  await expect(availability.getByRole("note")).toHaveCount(0);
});


test("availability calendars are independent of visibility and update an open Find Times search", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Calendar Accounts", exact: true }).click();
  await connectCalendar(settings);
  const shown = settings.getByRole("group", { name: "Calendars shown in the sidebar" });
  await settings.getByRole("button", { name: "Calendars used for availability" }).click();
  const availability = settings.getByRole("group", { name: "Calendars used for availability" });
  await expect(availability.getByRole("checkbox")).toBeChecked();
  await availability.getByRole("checkbox").uncheck();
  await expect(shown.getByRole("checkbox")).toBeChecked();
  await settings.getByRole("button", { name: "Close", exact: true }).click();
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  await composer.getByRole("textbox", { name: "To", exact: true }).fill("client@outside.org");
  await composer.getByRole("textbox", { name: "Subject" }).fill("Pick a time");
  const times = page.getByRole("complementary", { name: "Compose context" }).getByRole("region", { name: "Availability" });
  await times.getByRole("button", { name: "Find Times", exact: true }).click();
  await expect(times.getByRole("note")).toContainText("No calendar could be checked");
  await times.getByRole("button", { name: "Calendar Settings", exact: true }).click();
  await settings.getByRole("button", { name: "Calendars used for availability" }).click();
  await availability.getByRole("checkbox").check();
  await expect(shown.getByRole("checkbox")).toBeChecked();
  await settings.getByRole("button", { name: "Close", exact: true }).click();
  await expect(times.getByRole("note")).toHaveCount(0);
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  await settings.getByRole("button", { name: "Calendars used for availability" }).click();
  await expect(availability.getByRole("checkbox")).toBeChecked();
});

for (const action of ["Reply All", "Forward"] as const) {
  test(`a sent local reply offers ${action} before its server copy arrives`, async ({ page }) => {
    await page.addInitScript(() => {
      localStorage.setItem("threestrands.demoCorrespondence", JSON.stringify({ drafts: [], outbox: [{
        id: "local-sent-reply", state: "sent", deadline: Date.now(), error: null,
        draft: {
          id: "local-sent-draft", revision: 1, account: "demo@example.com", mode: "replyAll",
          sourceId: "welcome-message", threadId: "welcome", replyId: "welcome@example.com", references: [],
          to: "Jane <jane@example.com>, Brian <brian@example.com>", cc: "team@example.com", bcc: "",
          subject: "Welcome to ThreeStrands", body: "Thanks, everyone", bodyHtml: "<p>Thanks, everyone</p>",
          attachments: [], updatedAt: Date.now(),
        },
      }] }));
    });
    await page.goto("/");
    const card = page.locator('[data-message-id="outbox-local-sent-reply"]');
    await expect(card.getByRole("button", { name: "Reply All", exact: true })).toBeVisible();
    await expect(card.getByRole("button", { name: "Forward", exact: true })).toBeVisible();
    await card.getByRole("button", { name: action, exact: true }).click();
    const composer = page.getByRole("dialog", { name: action === "Forward" ? "Forward Message" : "Reply Message", exact: true });
    await expect(composer).toBeVisible();
    if (action === "Reply All") {
      await expect(composer.getByRole("button", { name: "Remove Jane", exact: true })).toBeVisible();
      await expect(composer.getByRole("button", { name: "Remove Brian", exact: true })).toBeVisible();
      await expect(composer.getByRole("button", { name: "Remove team@example.com", exact: true })).toBeVisible();
    } else {
      await expect(composer.getByRole("textbox", { name: "To", exact: true })).toHaveValue("");
    }
    if (action === "Forward") {
      await expect(composer.getByRole("region", { name: "Forwarded message" }).getByLabel("Message content", { exact: true }).contentFrame().locator("body")).toContainText("Thanks, everyone");
    } else {
      await composer.getByRole("button", { name: "Show Quoted Text" }).click();
      await expect(composer.locator('[aria-label="Quoted Text"]')).toContainText("Thanks, everyone");
    }
  });
}

test("co-recipient suggestions appear after a selection and add people only when chosen", async ({ page }) => {
  await page.goto("/");
  await page.evaluate(`import("/src/data/client.ts").then(({ mailClient }) => {
    const contact = (email, displayName, relatedTo = []) => ({ email, displayName, relatedTo, sentCount: 2, receivedCount: 0, lastInteractedAt: "", pinned: false });
    mailClient.listContactSuggestions = async (account, query, limit, context) => {
      const suggestions = context?.seeds.includes("alice@example.com")
        ? [contact("bob@example.com", "Bob", ["alice@example.com"])]
        : query.startsWith("ali") ? [contact("alice@example.com", "Alice")] : [];
      return suggestions.filter((item) => !context?.excluded.includes(item.email));
    };
  })`);
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const to = composer.getByRole("textbox", { name: "To", exact: true });
  await to.fill("ali");
  await composer.getByRole("option", { name: /Alice/ }).click();
  await expect(composer.getByRole("button", { name: "Remove Alice", exact: true })).toBeVisible();
  await expect(composer.getByRole("option", { name: /Bob/ })).toContainText("Often emailed with alice@example.com");
  await expect(composer.getByRole("button", { name: "Remove Bob", exact: true })).toHaveCount(0);
  await to.press("Escape");
  await expect(composer.getByRole("listbox", { name: "To suggestions" })).toHaveCount(0);
  await to.blur(); await to.focus();
  await composer.getByRole("option", { name: /Bob/ }).click();
  await expect(composer.getByRole("button", { name: "Remove Bob", exact: true })).toBeVisible();
  await expect(composer.getByRole("button", { name: "Remove Alice", exact: true })).toBeVisible();
  await expect(composer.getByRole("textbox", { name: "Subject" })).toHaveValue("");
});
