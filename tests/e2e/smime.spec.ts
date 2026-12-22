import { expect, test } from "@playwright/test";

test("S/MIME signing on Bridge needs an explicit unsigned draft choice", async ({ page }) => {
  await page.goto("/");
  const create = page.getByRole("button", { name: "New Message (c)" });
  await expect(create).toBeVisible();
  await page.evaluate(async () => {
    const clientPath = "/src/data/client.ts";
    const { mailClient } = await import(clientPath);
    mailClient.getSigningPreferences = async (accountId: string, address: string) => ({
      accountId, address, signByDefault: true, certificateFingerprint: null, signingRoute: "protonBridge",
    });
  });
  await create.click();
  const composer = page.getByRole("dialog", { name: "New Message" });
  const sign = composer.getByRole("button", { name: "Sign Message", exact: true });
  await expect(sign).toBeDisabled();
  await expect(sign).toHaveAccessibleDescription(/Proton Mail Bridge/);
  await expect(sign).toHaveAttribute("aria-pressed", "true");
  await composer.getByRole("button", { name: /Turn Off Signing/ }).click();
  await expect(sign).toHaveAttribute("aria-pressed", "false");
  await expect(sign).toBeDisabled();
  await expect(composer.getByRole("button", { name: "Send", exact: true })).toBeVisible();
});

test("a signed message from a connected account offers an explicit signature check", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("complementary", { name: "Conversation context" })).toBeVisible();
  await page.evaluate(async () => {
    const resources = performance.getEntriesByType("resource");
    const reactPath = resources.find((entry) => new URL(entry.name).pathname.endsWith("/react.js"))!.name;
    const domPath = resources.find((entry) => new URL(entry.name).pathname.endsWith("/react-dom_client.js"))!.name;
    const cardPath = "/src/MessageCard.tsx";
    const clientPath = "/src/data/client.ts";
    const [{ default: React }, { default: ReactDOM }, { MessageCard }, { mailClient }] = await Promise.all([
      import(reactPath), import(domPath), import(cardPath), import(clientPath),
    ]);
    const fixture = document.createElement("div");
    Object.assign(fixture.style, { position: "fixed", top: "30px", left: "20px", width: "640px", zIndex: "1" });
    document.body.prepend(fixture);
    const email = "sender@example.org";
    const message = {
      id: "signed-message", threadId: "signed-thread", sender: email,
      recipients: [], attachments: [], bodyHtml: "", bodyText: "Project summary", sentAt: new Date().toISOString(),
    };
    let checked = false;
    mailClient.checkMessageTrust = async () => { checked = true; };
    mailClient.cachedMessageTrust = async () => ({
      fromDomain: "example.org", authentication: null, replyTo: null, smime: { kind: "detachedSigned", status: checked ? "trusted" : "notChecked" },
    });
    const noop = () => {};
    ReactDOM.createRoot(fixture).render(React.createElement(MessageCard, {
      message, subject: "Summary", bulk: false, index: 0, isLatest: true, isExpanded: true, isActive: true,
      accounts: [{ email }], loadRemoteImages: false, theme: "light", fontScale: 1, fontFamily: "system",
      onActivate: noop, onToggle: noop, onRegisterNode: noop, onImageClick: noop, onNotice: noop,
    }));
  });
  const badge = page.getByRole("button", { name: /S\/MIME signed, not checked/ });
  await expect(badge).toBeVisible();
  await badge.press("Enter");
  const check = page.getByRole("group", { name: "Sender details: S/MIME not checked" })
    .getByRole("button", { name: "Check Sender Signatures" });
  await expect(check).toBeVisible();
  await check.click();
  await expect(page.getByRole("button", { name: "S/MIME verified. View certificate" })).toBeVisible();
  await expect(badge).toHaveCount(0);
});
