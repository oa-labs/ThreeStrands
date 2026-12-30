// Browser-free checks for the Workflows page (site/workflows.html): the five
// anchored stories, their existing screenshot scenes, and their related-guide
// links. The Playwright site suite covers the built page itself.
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, test } from "vitest";
import { DOC_SLUGS, renderDoc } from "./docs";

const siteRoot = path.dirname(fileURLToPath(import.meta.url));
const page = readFileSync(path.join(siteRoot, "workflows.html"), "utf8");

const STORIES = [
  { id: "from-email-to-meeting", title: "From Email to Meeting" },
  { id: "from-meeting-to-follow-through", title: "From Meeting to Follow-Through" },
  { id: "never-lose-a-commitment", title: "Never Lose a Commitment" },
  { id: "start-your-day-with-a-plan", title: "Start Your Day with a Plan" },
  { id: "keep-a-busy-inbox-under-control", title: "Keep a Busy Inbox Under Control" },
];

/** The HTML from one story's opening tag to the next story's (or the article's end). */
function storyHtml(id: string) {
  const start = page.indexOf(`<section id="${id}"`);
  expect(start, id).toBeGreaterThanOrEqual(0);
  const rest = page.slice(start + 1);
  const next = rest.indexOf('<section id="');
  const articleEnd = rest.indexOf("</article>");
  const end = next === -1 || (articleEnd !== -1 && articleEnd < next) ? articleEnd : next;
  return end === -1 ? rest : rest.slice(0, end);
}

describe("workflows page", () => {
  test("publishes the five anchored stories in order, linked from the contents", () => {
    const toc = [...page.matchAll(/<a href="#([\w-]+)">/g)].map((match) => match[1]);
    expect(toc).toEqual(STORIES.map((story) => story.id));
    for (const story of STORIES) {
      expect(storyHtml(story.id), story.id).toContain(`>${story.title}</h2>`);
    }
  });

  test("each story shows two or three existing, described screenshot scenes", () => {
    for (const story of STORIES) {
      const html = storyHtml(story.id);
      const shots = [...html.matchAll(/<ts-shot\b([^>]*)><\/ts-shot>/g)];
      expect(shots.length, story.id).toBeGreaterThanOrEqual(2);
      expect(shots.length, story.id).toBeLessThanOrEqual(3);
      for (const [, attrs] of shots) {
        if (attrs === undefined) throw new Error(`expected attributes for ${story.id}`);
        const scene = /scene="([\w-]+)"/.exec(attrs)?.[1];
        const alt = /alt="([^"]+)"/.exec(attrs)?.[1];
        expect(scene, story.id).toBeTruthy();
        expect(alt, `${story.id} ${scene}`).toBeTruthy();
        expect(existsSync(path.join(siteRoot, "src/assets/screenshots/light", `${scene}-1440.webp`)), scene).toBe(true);
        expect(existsSync(path.join(siteRoot, "src/assets/screenshots/dark", `${scene}-1440.webp`)), scene).toBe(true);
      }
    }
  });

  test("related-guide links resolve to real docs sections", () => {
    const docs = new Map(DOC_SLUGS.map((slug) => [slug, renderDoc(slug)]));
    for (const story of STORIES) {
      const links = [...storyHtml(story.id).matchAll(/<a href="docs\/([\w-]+)\.html#([\w-]+)">/g)];
      expect(links.length, story.id).toBeGreaterThanOrEqual(2);
      for (const [, slug, anchor] of links) {
        const doc = docs.get(slug as typeof DOC_SLUGS[number]);
        expect(doc, slug).toBeDefined();
        expect(doc!.html, `${slug}#${anchor}`).toContain(`id="${anchor}"`);
      }
    }
  });

  test("the Brightwater renewal story threads through the first three stories", () => {
    for (const story of STORIES.slice(0, 3)) {
      const html = storyHtml(story.id);
      expect(html, story.id).toMatch(/Brightwater|Marcus/);
    }
    expect(page).toContain("35 seats");
    expect(page).toContain("Marcus Webb");
  });

  test("the home nav links to Workflows and the home footer keeps Roadmap", () => {
    const home = readFileSync(path.join(siteRoot, "index.html"), "utf8");
    const nav = /<nav class="nav-links"[^>]*>([\s\S]*?)<\/nav>/.exec(home)?.[1] ?? "";
    expect(nav).toContain('href="workflows.html">Workflows</a>');
    expect(nav).not.toContain("Roadmap");
    const footer = /<footer[\s\S]*?<\/footer>/.exec(home)?.[0] ?? "";
    expect(footer).toContain('href="#roadmap">Roadmap</a>');
    expect(page).toContain('<a href="workflows.html" aria-current="page">Workflows</a>');
  });

  test("Vite builds the page and the sitemap lists it", () => {
    const config = readFileSync(path.join(siteRoot, "vite.config.ts"), "utf8");
    expect(config).toContain('workflows: path.join(siteRoot, "workflows.html")');
    expect(config).toContain('"workflows.html"');
  });
});
