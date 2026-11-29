import { test, expect } from "@playwright/test";

// Delegated Tasks ("Delegate Work…") were replaced by standing Inbox Assistants in the Agents workspace.
// This keeps the original journey: start from a conversation, work in Agents, leave and return without
// losing state, and finish by reviewing the result in Mail.
test("runs an Inbox Assistant, keeps its suggestion across views, and opens the reply draft for review from Mail", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("option", { name: /Welcome to ThreeStrands/ }).click();
  // Mail no longer offers "Delegate Work…"; the assistants live in the Agents workspace.
  await expect(page.getByRole("button", { name: "Delegate Work…", exact: true })).toHaveCount(0);
  await page.getByRole("button", { name: /^Agents \(\d+\)/ }).click();
  const workspace = page.getByRole("region", { name: "Inbox Assistants" });
  await expect(workspace).toBeVisible();
  await expect(workspace.getByRole("heading", { name: "No pending suggestions" })).toBeVisible();

  const aging = workspace.getByRole("article", { name: "Aging Reply Drafter" });
  await aging.getByRole("button", { name: "Run Aging Reply Drafter now" }).click();
  const suggestion = workspace.getByRole("article", { name: "Welcome to ThreeStrands" });
  await expect(suggestion.getByRole("button", { name: "Review Draft" })).toBeVisible();

  // The suggestion survives leaving Agents and coming back.
  await page.getByRole("button", { name: /^Inbox/ }).first().click();
  await page.getByRole("button", { name: /^Agents \(\d+\)/ }).click();
  await expect(workspace.getByRole("article", { name: "Welcome to ThreeStrands" })).toBeVisible();

  // The same suggestion is offered in Mail's context panel and opens a pre-filled reply for review.
  await page.getByRole("button", { name: /^Inbox/ }).first().click();
  await page.getByRole("option", { name: /Welcome to ThreeStrands/ }).click();
  const banner = page.getByRole("region", { name: "Inbox Assistant Suggestions" });
  await banner.getByRole("button", { name: "Review Draft" }).click();
  const composer = page.getByRole("dialog", { name: "Reply Message" });
  await expect(composer.getByRole("textbox", { name: "Message Body" })).toContainText("Welcome to ThreeStrands");
});
