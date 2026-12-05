import { expect, type Locator } from "@playwright/test";

/**
 * Completes the OAuth-client picker form the way a user does: import a Google
 * OAuth JSON file when no client is saved yet, then submit with the selection.
 * The demo client stages a fresh client for each import.
 */
async function submitPicker(container: Locator, submitName: string | RegExp) {
  const picker = container.locator(".oauth-client-picker");
  await expect(picker).toBeVisible();
  if ((await picker.getByRole("radio").count()) === 0) {
    await picker.getByRole("button", { name: "Import Setup File…", exact: true }).click();
    // Accept the suggested client name.
    await container.getByRole("button", { name: "Save Setup", exact: true }).click();
  }
  const submit = picker.getByRole("button", { name: submitName, exact: true });
  await expect(submit).toBeEnabled();
  await submit.click();
}

/** Completes the mail sign-in picker in Settings or on the welcome screen. */
export async function signInWithGoogle(container: Locator) {
  await submitPicker(container, /^Sign in with Google$/i);
}

/** Mail Accounts tab: Add Account, Gmail, pick or import a client, Sign in with Google. */
export async function addGmailAccount(settings: Locator) {
  await settings.getByRole("button", { name: "Add Account" }).click();
  await settings.getByRole("button", { name: "Gmail", exact: true }).click();
  await signInWithGoogle(settings);
}

/** Calendar Accounts tab: open the Connect Calendar form, pick or import a client, submit. */
export async function connectCalendar(settings: Locator) {
  await settings.getByRole("button", { name: "Connect Calendar", exact: true }).click();
  await submitPicker(settings, "Connect Calendar");
}
