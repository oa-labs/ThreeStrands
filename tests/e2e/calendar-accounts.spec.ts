import { expect, test } from "@playwright/test";

test("connects a Microsoft calendar with an organization Entra client, changes its client, and disconnects", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings", exact: true });
  await settings.getByRole("button", { name: "Calendar Accounts", exact: true }).click();
  await expect(settings.getByRole("heading", { name: "Connected Calendars" })).toBeVisible();

  await settings.getByRole("button", { name: "Connect Microsoft Calendar", exact: true }).click();
  const panel = settings.locator(".account-setup-panel");
  await expect(panel.getByRole("radio", { name: /Built-in Microsoft Sign-In/ })).toHaveCount(0);
  await panel.getByRole("button", { name: "Add Microsoft Entra Client…", exact: true }).click();
  await panel.getByLabel("Client ID", { exact: true }).fill("11111111-2222-3333-4444-555555555555");
  await panel.getByLabel("Display Name", { exact: true }).fill("Contoso Entra");
  await panel.getByRole("button", { name: "Save Client", exact: true }).click();
  await expect(panel.getByRole("radio", { name: /Contoso Entra/ })).toBeChecked();

  await panel.getByRole("button", { name: "Connect Microsoft Calendar", exact: true }).click();
  const card = settings.getByRole("listitem").filter({ has: page.getByTitle("demo-outlook@outlook.com") });
  await expect(card.getByText("Microsoft Calendar")).toBeVisible();
  await expect(card.getByText(/Uses Contoso Entra/)).toBeVisible();
  await expect(card.getByRole("checkbox", { name: "Calendar (Primary)", exact: true })).toBeChecked();

  const moreActions = card.getByRole("button", { name: "More actions for demo-outlook@outlook.com", exact: true });
  await moreActions.click();
  await page.getByRole("menuitem", { name: "Change Microsoft Entra Client…", exact: true }).click();
  await expect(card.getByRole("radio", { name: /Contoso Entra/ })).toBeChecked();
  await card.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(moreActions).toBeFocused();

  await moreActions.click();
  await page.getByRole("menuitem", { name: "Disconnect…", exact: true }).click();
  const confirmation = card.getByRole("group", { name: "Disconnect calendar account confirmation" });
  await expect(confirmation).toContainText("Nothing is deleted from Microsoft Calendar.");
  await confirmation.getByRole("button", { name: "Disconnect Account", exact: true }).click();
  await expect(settings.getByTitle("demo-outlook@outlook.com")).toHaveCount(0);
});
