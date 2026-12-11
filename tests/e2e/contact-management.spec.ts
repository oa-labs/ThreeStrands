import { expect, test } from "@playwright/test";

test("merges saved people and suppresses suggestions while allowing an explicit recipient", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Contacts (5)" }).click();
  const contacts = page.getByRole("region", { name: "Contacts", exact: true });
  for (const [name, email] of [["Primary Person", "primary@example.com"], ["Other Person", "other@example.com"]]) {
    await contacts.getByRole("button", { name: "New Contact", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "New Contact" });
    await dialog.getByRole("textbox", { name: "Name", exact: true }).fill(name);
    const address = dialog.getByRole("textbox", { name: "Email Addresses", exact: true });
    await address.fill(email); await address.press("Enter");
    await dialog.getByRole("button", { name: "Save Contact", exact: true }).click();
    await expect(dialog).not.toBeVisible();
  }
  await contacts.getByRole("button", { name: "Select", exact: true }).click();
  await contacts.getByRole("checkbox", { name: "Select Primary Person" }).check();
  await contacts.getByRole("checkbox", { name: "Select Other Person" }).check();
  // The dialog lists whichever checked contacts the list has loaded when it
  // opens, and Merge… stays disabled until saved edits settle. Wait for both
  // before choosing, so a slow list refresh can't leave an option missing.
  await expect(contacts.getByText("2 selected")).toBeVisible();
  await contacts.getByRole("button", { name: "Merge…" }).click();
  const merge = page.getByRole("dialog", { name: "Merge Contacts" });
  const keep = merge.getByRole("combobox", { name: "Profile to Keep" });
  await expect(keep.getByRole("option")).toHaveText(["Other Person — other@example.com", "Primary Person — primary@example.com"]);
  await keep.selectOption({ label: "Primary Person — primary@example.com" });
  await merge.getByRole("button", { name: "Merge 2 contacts" }).click();
  await expect(merge).not.toBeVisible();
  await expect(contacts.getByRole("heading", { name: "Primary Person" })).toBeVisible();
  await expect(contacts.getByText("other@example.com", { exact: true })).toBeVisible();
  await expect(contacts.getByRole("button", { name: /^Other Person/ })).toHaveCount(0);

  await contacts.getByRole("button", { name: "Manage Contacts…" }).click();
  await page.getByRole("button", { name: "Manage recipient suggestions…" }).click();
  const suggestions = page.getByRole("dialog", { name: "Never suggest these addresses" });
  await suggestions.getByRole("button", { name: "Never suggest other@example.com" }).click();
  await expect(suggestions.getByRole("button", { name: "Allow suggestions for other@example.com" })).toBeVisible();
  await suggestions.getByRole("button", { name: "Close", exact: true }).click();
  await page.getByRole("button", { name: "Contacts (5)" }).click();
  await page.getByRole("button", { name: "New Message (c)" }).click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const to = composer.getByRole("textbox", { name: "To", exact: true });
  // A surviving address remains suggested, exercising the merged profile.
  await to.fill("primary");
  await expect(composer.getByRole("option").filter({ hasText: "primary@example.com" })).toBeVisible();
  await to.fill("other");
  await expect(composer.getByRole("option").filter({ hasText: "other@example.com" })).not.toBeVisible();
  await to.fill("other@example.com");
  // The existing explicit “Pin … as a contact” action can remain available.
  await to.press("Escape");
  await to.press("Enter");
  await expect(composer.getByRole("button", { name: "Remove other@example.com" })).toBeVisible();
});

test("Enter edits a contact, Mod+Enter saves, and k moves on afterwards", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Contacts (5)" }).click();
  const contacts = page.getByRole("region", { name: "Contacts", exact: true });
  await contacts.getByRole("button", { name: "New Contact", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "New Contact" });
  await dialog.getByRole("textbox", { name: "Name", exact: true }).fill("Keyboard Person");
  const address = dialog.getByRole("textbox", { name: "Email Addresses", exact: true });
  await address.fill("keyboard-person@example.com"); await address.press("Enter");
  await dialog.getByRole("button", { name: "Save Contact", exact: true }).click();
  await expect(dialog).not.toBeVisible();
  // Read mode: no live name field, and the new contact's row is focused.
  await expect(contacts.getByRole("textbox", { name: "Name", exact: true })).toHaveCount(0);
  const row = contacts.getByRole("button", { name: /Keyboard Person/ });
  await expect(row).toBeFocused();
  await row.press("Enter");
  const name = contacts.getByRole("textbox", { name: "Name", exact: true });
  await expect(name).toBeFocused();
  await name.fill("Renamed Person");
  await name.press("ControlOrMeta+Enter");
  await expect(contacts.getByRole("heading", { name: "Renamed Person" })).toBeVisible();
  await expect(contacts.getByRole("textbox", { name: "Name", exact: true })).toHaveCount(0);
  // Single-key navigation works again after leaving edit mode. The new
  // contact sorts last, so move up.
  const renamed = contacts.getByRole("button", { name: /Renamed Person/ });
  await expect(renamed).toHaveAttribute("aria-pressed", "true");
  await page.keyboard.press("k");
  await expect(renamed).toHaveAttribute("aria-pressed", "false");
});

test("leaving Contacts with unsaved edits keeps them, and Escape then asks to discard", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Contacts (5)" }).click();
  const contacts = page.getByRole("region", { name: "Contacts", exact: true });
  await contacts.getByRole("button", { name: "New Contact", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "New Contact" });
  await dialog.getByRole("textbox", { name: "Name", exact: true }).fill("Unsaved Person");
  const address = dialog.getByRole("textbox", { name: "Email Addresses", exact: true });
  await address.fill("unsaved-person@example.com"); await address.press("Enter");
  await dialog.getByRole("button", { name: "Save Contact", exact: true }).click();
  await expect(dialog).not.toBeVisible();
  const row = contacts.getByRole("button", { name: /Unsaved Person/ });
  await expect(row).toBeFocused();
  await row.press("Enter");
  const name = contacts.getByRole("textbox", { name: "Name", exact: true });
  await expect(name).toBeFocused();
  await name.fill("Unsaved Rename");
  // Digit keys would type into the focused field, so leave with the sidebar
  // buttons; either way Contacts unmounts while the edit is dirty.
  await page.getByRole("button", { name: "Notes (4)" }).click();
  await page.getByRole("button", { name: "Contacts (5)" }).click();
  const restored = contacts.getByRole("textbox", { name: "Name", exact: true });
  await expect(restored).toHaveValue("Unsaved Rename");
  await expect(contacts.getByText("Unsaved changes", { exact: true })).toBeVisible();
  await restored.click();
  await restored.press("Escape");
  await expect(contacts.getByText("Discard unsaved changes?")).toBeVisible();
  await contacts.getByRole("button", { name: "Discard" }).click();
  await expect(contacts.getByRole("heading", { name: "Unsaved Person" })).toBeVisible();
  await expect(contacts.getByRole("textbox", { name: "Name", exact: true })).toHaveCount(0);
});
