import { expect, type Page } from "@playwright/test";

export const threadOptions = (page: Page) => page.getByRole("listbox").getByRole("option");

export async function mountInboxVista(page: Page, scene: number, hour = "17") {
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
