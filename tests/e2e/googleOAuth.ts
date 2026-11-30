import { expect, type Locator } from "@playwright/test";

/**
 * Completes the OAuth-client picker form the way a user does: import a Google
 * OAuth JSON file when no client is saved yet, then submit with the selection.
 * The demo client stages a fresh client for each import.
 */
async function submitPicker(settings: Locator, submitName: string) {
  const picker = settings.locator(".oauth-client-picker");
  await expect(picker).toBeVisible();
  if ((await picker.getByRole("radio").count()) === 0) {
    await picker.getByRole("button", { name: "Import OAuth JSON…", exact: true }).click();
    // Accept the suggested client name.
    await settings.getByRole("button", { name: "Save OAuth Client", exact: true }).click();
  }
  const submit = picker.getByRole("button", { name: submitName, exact: true });
  await expect(submit).toBeEnabled();
  await submit.click();
}

/** Mail Accounts tab: Add Account, Gmail, pick or import a client, Sign in with Google. */
export async function addGmailAccount(settings: Locator) {
  await settings.getByRole("button", { name: "Add Account" }).click();
  await settings.getByRole("button", { name: "Gmail", exact: true }).click();
  await submitPicker(settings, "Sign in with Google");
}

/** Calendar Accounts tab: open the Connect Calendar form, pick or import a client, submit. */
export async function connectCalendar(settings: Locator) {
  await settings.getByRole("button", { name: "Connect Calendar", exact: true }).click();
  await submitPicker(settings, "Connect Calendar");
}
