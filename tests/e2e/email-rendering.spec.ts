import { expect, test, type Page } from "@playwright/test";
import { emailRenderingFixtures } from "../../src/test/emailRenderingFixtures";
import { composite, contrastRatio, parseComputedColor } from "../../src/emailTextColors";
import { EMAIL_IMAGE_LIMITS, EMAIL_TEXT_COLORS } from "../../src/emailRenderingPolicy";

async function openRenderingFixture(page: Page, url: string) {
  // Parent load includes every dependent frame/resource and is not the
  // renderer's readiness contract. Wait for the actual initialized content.
  await page.goto(url, { waitUntil: "domcontentloaded" });
  const content = page.getByTestId("message-body");
  await expect(content).toHaveCount(1);
  if (await content.evaluate((element) => element.tagName === "IFRAME")) {
    await expect(content.contentFrame().locator("[data-email-root]")).toBeAttached();
    // handleLoad sets this trusted attribute before initializing measurement
    // and interaction. An initial about:blank frame cannot satisfy both checks.
    await expect(content.contentFrame().locator("body")).toHaveAttribute("data-tone", "default");
  }
  await expect(content).toBeVisible();
}

test.describe("email rendering fixtures", () => {
  test("message readiness does not depend on an unrelated parent resource finishing", async ({ page }) => {
    let release!: () => void;
    const resourceReleased = new Promise<void>((resolve) => { release = resolve; });
    let requested!: () => void;
    const resourceRequested = new Promise<void>((resolve) => { requested = resolve; });
    await page.route("**/tests/pending-resource.png", async (route) => {
      requested();
      await resourceReleased;
      await route.fulfill({ status: 204, body: "" });
    });
    await page.route("**/tests/email-rendering.html?**", async (route) => {
      const response = await route.fetch();
      const html = (await response.text()).replace("</body>", '<img hidden alt="" src="/tests/pending-resource.png"></body>');
      await route.fulfill({ response, body: html });
    });
    try {
      await openRenderingFixture(page, "/tests/email-rendering.html?theme=dark&fixture=flowFooterBeforeQuote&prior=earlierFlowReport");
      await resourceRequested;
      expect(await page.evaluate(() => document.readyState)).toBe("interactive");
      const body = page.locator("iframe.message-body").contentFrame().locator("body");
      await expect(body).toHaveAttribute("data-tone", "default");
      await expect(body.getByText("456 Demonstration Avenue", { exact: false })).toBeVisible();
      await expect(page.getByRole("button", { name: "Show quoted content" })).toBeVisible();
    } finally {
      release();
    }
    await page.waitForLoadState("load");
  });

  for (const fixture of ["wideNestedNewsletter", "wideFixedFlow"]) {
    test(`${fixture} fits the reader on load and pane resize without clipping`, async ({ page }) => {
      await openRenderingFixture(page, `/tests/email-rendering.html?fixture=${fixture}&zoom=100`);
      const frame = page.locator("iframe.message-body");
      const content = frame.contentFrame();
      const link = content.getByRole("link", { name: "Right edge details" });
      for (const zoom of [100, 125, 150, 200, 50, 100]) {
        await page.getByRole("combobox", { name: "Email zoom", exact: true }).selectOption(String(zoom));
        for (const width of [1200, 700, 390, 1200]) {
          await page.setViewportSize({ width, height: 900 });
          await expect.poll(() => frame.evaluate((element) => {
            const root = (element as HTMLIFrameElement).contentDocument!.documentElement;
            return root.scrollWidth - root.clientWidth;
          })).toBeLessThanOrEqual(0);
          await expect.poll(async () => {
            const frameBox = (await frame.boundingBox())!;
            const linkBox = (await link.boundingBox())!;
            return linkBox.x >= frameBox.x
              && linkBox.x + linkBox.width <= frameBox.x + frameBox.width + 1
              && linkBox.y + linkBox.height <= frameBox.y + frameBox.height + 1;
          }).toBe(true);
        }
      }
      if (fixture === "wideNestedNewsletter") {
        await page.getByRole("button", { name: "Load images", exact: true }).click();
        await expect(content.getByAltText("Newsletter banner")).toHaveAttribute("src", /^data:/);
        await expect.poll(() => frame.evaluate((element) => {
          const root = (element as HTMLIFrameElement).contentDocument!.documentElement;
          return root.scrollWidth - root.clientWidth;
        })).toBeLessThanOrEqual(0);
      }
      await page.getByRole("combobox", { name: "Email zoom", exact: true }).selectOption("150");
      // Increasing the reading preference must not enlarge a fixed layout
      // beyond the pane. This also checks the native app's WebKit engine.
      await expect.poll(() => frame.evaluate((element) => {
        const root = (element as HTMLIFrameElement).contentDocument!.documentElement;
        return root.scrollWidth - root.clientWidth;
      })).toBeLessThanOrEqual(0);
      await page.getByRole("combobox", { name: "Email zoom", exact: true }).selectOption("100");
      await expect.poll(() => frame.evaluate((element) => {
        const root = (element as HTMLIFrameElement).contentDocument!.documentElement;
        return root.scrollWidth - root.clientWidth;
      })).toBeLessThanOrEqual(0);
    });
  }

  for (const fixture of ["gradientTable", "gradientFlow"]) {
    test(`${fixture} keeps generated backgrounds and readable sender text`, async ({ page }) => {
      await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&fixture=${fixture}`);
      const heading = page.locator("iframe.message-body").contentFrame().getByRole("heading", { name: "Gradient headline" });
      await expect(heading).toBeVisible();
      const paint = await heading.evaluate((element) => {
        const view = element.ownerDocument.defaultView!;
        const images: string[] = [];
        for (let parent: Element | null = element; parent; parent = parent.parentElement) {
          const image = view.getComputedStyle(parent).backgroundImage;
          if (image !== "none") images.push(image);
        }
        return { images, color: view.getComputedStyle(element).color };
      });
      expect(paint.images.join(" ")).toContain(fixture === "gradientTable" ? "linear-gradient(" : "radial-gradient(");
      expect(paint.color).toBe(fixture === "gradientTable" ? "rgb(254, 254, 254)" : "rgb(255, 255, 255)");
      expect(paint.images.join(" ")).not.toContain("url(");
    });
  }

  for (const fixture of ["zoomTable", "zoomFlow"]) {
    for (const theme of ["light", "dark"]) {
      for (const width of [390, 1200]) {
        test(`${fixture} zoom scales text, images, spacing, and fold placement in ${theme} at ${width}px`, async ({ page }) => {
          await page.setViewportSize({ width, height: 900 });
          await openRenderingFixture(page, `/tests/email-rendering.html?theme=${theme}&fixture=${fixture}&zoom=100&images`);
          const frame = page.locator("iframe.message-body");
          const body = frame.contentFrame().locator("body");
          const image = frame.contentFrame().getByAltText("Zoom icon");
          await expect(image).toHaveAttribute("src", /^data:/);
          const originalDocument = await frame.evaluateHandle((element) => (element as HTMLIFrameElement).contentDocument!);
          const originalSrcdoc = await frame.getAttribute("srcdoc");
          const measure = () => body.evaluate((element) => {
            const doc = element.ownerDocument;
            const date = doc.querySelector("span")!;
            const range = doc.createRange();
            range.selectNodeContents(date);
            const text = range.getBoundingClientRect();
            const link = doc.querySelector("a")!.getBoundingClientRect();
            // Measure one word so permitted line wrapping in a narrow table
            // does not look like a change to text magnification.
            range.setEnd(date.firstChild!, 3);
            return { textWidth: range.getBoundingClientRect().width, gap: link.left - text.right, height: element.getBoundingClientRect().height };
          });
          const baseline = await measure();
          const layoutWidth = await body.locator("table, .zoom-row").first().evaluate((element) => element.getBoundingClientRect().width);
          expect(baseline.gap).toBeGreaterThan(0);
          const control = page.getByRole("combobox", { name: "Email zoom" });
          const controlBox = (await control.boundingBox())!;
          const selected = await body.getByText("Oct 24, 2026", { exact: true }).evaluate((element) => {
            const range = element.ownerDocument.createRange();
            range.selectNodeContents(element);
            element.ownerDocument.getSelection()!.addRange(range);
            return element.ownerDocument.getSelection()!.toString();
          });
          for (const zoom of [125, 200, 50, 100]) {
            await control.selectOption(String(zoom));
            await expect.poll(() => frame.evaluate((element) => {
              const root = (element as HTMLIFrameElement).contentDocument!.documentElement;
              return root.scrollWidth - root.clientWidth;
            })).toBeLessThanOrEqual(0);
            const effectiveZoom = await body.evaluate((element) => Number(element.style.zoom));
            expect(effectiveZoom).toBeLessThanOrEqual(zoom / 100);
            const availableWidth = (await frame.boundingBox())!.width;
            expect(effectiveZoom).toBeGreaterThanOrEqual(Math.min(zoom / 100, availableWidth / layoutWidth) - 0.01);
            if (width === 1200) expect(effectiveZoom).toBeCloseTo(zoom / 100, 2);
            const metrics = await measure();
            // A static font avoids system optical-size changes; allow a
            // pixel for WebKit's integer text-rectangle rounding.
            expect(Math.abs(metrics.textWidth - baseline.textWidth * effectiveZoom)).toBeLessThanOrEqual(1);
            // The flow gap and table-cell padding are both authored as 16px.
            // Table columns may redistribute spare width when constrained.
            expect(metrics.gap).toBeGreaterThanOrEqual(16 * effectiveZoom - 0.01);
            if (fixture === "zoomFlow") expect(metrics.gap).toBeCloseTo(baseline.gap * effectiveZoom, 0);
            expect((await image.boundingBox())!.width).toBeCloseTo(24 * effectiveZoom, 0);
            await expect.poll(async () => (await frame.boundingBox())!.height).toBeGreaterThanOrEqual(Math.floor(metrics.height));
            await expect.poll(async () => (await frame.boundingBox())!.height).toBeLessThanOrEqual(Math.ceil(metrics.height) + 1);
            const markerTop = await frame.contentFrame().locator("[data-quoted-history-fold]").evaluate((element) => element.getBoundingClientRect().top);
            const toggle = page.getByRole("button", { name: "Show quoted content" });
            const margin = await toggle.evaluate((element) => parseFloat(getComputedStyle(element).marginTop));
            await expect.poll(async () => (await toggle.boundingBox())!.y - (await frame.boundingBox())!.y - margin).toBe(Math.round(markerTop));
            expect((await control.boundingBox())!.height).toBe(controlBox.height);
            expect(await frame.getAttribute("srcdoc")).toBe(originalSrcdoc);
            expect(await frame.evaluate((element, original) => (element as HTMLIFrameElement).contentDocument === original, originalDocument)).toBe(true);
            expect(await body.evaluate((element) => element.ownerDocument.getSelection()!.toString())).toBe(selected);
          }
          await page.getByRole("button", { name: "Show quoted content" }).click();
          await expect(body).toContainText("Earlier quoted message.");
          await control.selectOption("150");
          await expect(body).toContainText("Earlier quoted message.");
          await page.getByRole("button", { name: "Hide quoted content" }).click();
          await expect(body).not.toContainText("Earlier quoted message.");
          await originalDocument.dispose();
        });
      }
    }
  }

  for (const plain of [false, true]) {
    test(`email zoom combines with the font floor for ${plain ? "plain" : "HTML"} text`, async ({ page }) => {
      await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&fixture=smallTextFlow&zoom=125&minimumFontSize=18${plain ? "&plain" : ""}`);
      const text = plain ? page.getByTestId("message-body").locator("[data-email-plain-content]") : page.locator("iframe.message-body").contentFrame().locator(".small-copy");
      await expect(text).toHaveCSS("font-size", "18px");
      const width = () => text.evaluate((element) => {
        const range = element.ownerDocument.createRange();
        range.setStart(element.firstChild!, 0);
        range.setEnd(element.firstChild!, 3);
        return range.getBoundingClientRect().width;
      });
      const enlarged = await width();
      await page.getByRole("combobox", { name: "Email zoom" }).selectOption("100");
      expect(Math.abs(enlarged - (await width()) * 1.25)).toBeLessThanOrEqual(2);
      await expect(text).toHaveCSS("font-size", "18px");
      await page.getByRole("combobox", { name: "Minimum email font size" }).selectOption("0");
      await expect(text).toHaveCSS("font-size", plain ? "15px" : "10px");
    });
  }

  for (const fixture of ["notification", "transactional"]) {
    test(`${fixture} changes read styling without reloading or losing selection`, async ({ page }) => {
      await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&fixture=${fixture}&tone`);
      const frame = page.locator("iframe.message-body");
      const body = frame.contentFrame().locator("body");
      await expect(body).toHaveAttribute("data-tone", "default");
      const originalDocument = await frame.evaluateHandle((element) => (element as HTMLIFrameElement).contentDocument!);
      const originalSrcdoc = await frame.getAttribute("srcdoc");
      const selectedText = await frame.evaluate((element) => {
        const doc = (element as HTMLIFrameElement).contentDocument!;
        const range = doc.createRange();
        range.selectNodeContents(doc.querySelector("[data-email-root]")!);
        doc.getSelection()!.addRange(range);
        return doc.getSelection()!.toString();
      });
      expect(selectedText.length).toBeGreaterThan(0);

      for (const { tone, color } of [
        { tone: "muted", color: "rgb(98, 98, 115)" },
        { tone: "current", color: "rgb(36, 36, 44)" },
        { tone: "default", color: "rgb(53, 53, 65)" },
      ]) {
        await page.getByRole("combobox", { name: "Message tone" }).selectOption(tone);
        await expect(body).toHaveAttribute("data-tone", tone);
        await expect(body).toHaveCSS("color", color);
        expect(await frame.getAttribute("srcdoc")).toBe(originalSrcdoc);
        expect(await frame.evaluate((element, original) => (element as HTMLIFrameElement).contentDocument === original, originalDocument)).toBe(true);
        expect(await frame.evaluate((element) => (element as HTMLIFrameElement).contentDocument!.getSelection()!.toString())).toBe(selectedText);
      }
      await originalDocument.dispose();
    });
  }

  for (const fixture of ["lowContrastSignatureFlow", "lowContrastTableCard"]) {
    for (const theme of ["light", "dark"]) {
      test(`${fixture} text colors meet the contrast floor and switch modes in place in ${theme}`, async ({ page }) => {
        await openRenderingFixture(page, `/tests/email-rendering.html?theme=${theme}&fixture=${fixture}&textColors`);
        const frame = page.locator("iframe.message-body");
        const root = frame.contentFrame().locator("[data-email-root]");
        await expect(root).toContainText(fixture === "lowContrastTableCard" ? "white card" : "Example Lab");
        const originalSrcdoc = await frame.getAttribute("srcdoc");
        // Each visible text element's color over the backgrounds stacked beneath it.
        const measure = () => root.evaluate((element) => {
          const view = element.ownerDocument.defaultView!;
          const canvas = view.getComputedStyle(element.ownerDocument.documentElement).getPropertyValue("--canvas");
          return Array.from(element.querySelectorAll<HTMLElement>("*"))
            .filter((node) => Array.from(node.childNodes).some((child) => child.nodeType === Node.TEXT_NODE && child.textContent?.trim()))
            .map((node) => {
              const layers: string[] = [];
              for (let current: Element | null = node; current; current = current.parentElement) layers.push(view.getComputedStyle(current).backgroundColor);
              return { text: node.textContent!.trim(), color: view.getComputedStyle(node).color, layers, canvas };
            });
        });
        const contrastOf = (sample: Awaited<ReturnType<typeof measure>>[number]) => {
          const background = sample.layers.reduceRight((under, layer) => composite(parseComputedColor(layer)!, under), parseComputedColor(sample.canvas)!);
          return contrastRatio(composite(parseComputedColor(sample.color)!, background), background);
        };
        const isFiller = (text: string) => text === "preview filler";

        // Improve Contrast: every visible text element is readable, sender
        // colors that already were are kept, and deliberately hidden text stays hidden.
        const samples = await measure();
        expect(samples.length).toBeGreaterThanOrEqual(4);
        for (const sample of samples) {
          if (isFiller(sample.text)) expect(sample.color).toBe("rgb(255, 255, 255)");
          else expect(contrastOf(sample), sample.text).toBeGreaterThanOrEqual(EMAIL_TEXT_COLORS.minContrastRatio);
        }
        if (fixture === "lowContrastTableCard") {
          await expect(root.getByText("Blue on the sender's white card")).toHaveCSS("color", "rgb(0, 0, 238)");
        }

        const control = page.getByRole("combobox", { name: "Email text colors" });
        await control.selectOption("sender");
        const blue = fixture === "lowContrastTableCard" ? root.getByText("Blue on the sender's white card") : root.locator("font");
        await expect(blue).toHaveCSS("color", "rgb(0, 0, 238)");
        await expect(root.getByText(fixture === "lowContrastTableCard" ? "Text written for a white page." : "Sample Person")).toHaveCSS(
          "color", fixture === "lowContrastTableCard" ? "rgb(51, 51, 51)" : "rgb(119, 119, 119)");

        await control.selectOption("app");
        for (const sample of await measure()) {
          if (!isFiller(sample.text)) expect(contrastOf(sample), sample.text).toBeGreaterThanOrEqual(EMAIL_TEXT_COLORS.minContrastRatio);
        }
        if (fixture === "lowContrastTableCard") await expect(root.locator("td[bgcolor]")).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
        expect(await frame.getAttribute("srcdoc")).toBe(originalSrcdoc);
      });
    }
  }

  test("plain text respects the floor and keeps a larger app font scale", async ({ page }) => {
    await openRenderingFixture(page, "/tests/email-rendering.html?theme=light&fixture=smallTextFlow&minimumFontSize=18&plain");
    const body = page.getByTestId("message-body");
    await expect(body).toHaveCSS("font-size", "18px");
    await page.evaluate(() => document.documentElement.style.setProperty("--font-scale", "1.4"));
    await expect(body).toHaveCSS("font-size", "21px");
    await page.getByRole("combobox", { name: "Minimum email font size" }).selectOption("22");
    await expect(body).toHaveCSS("font-size", "22px");
    await page.getByRole("combobox", { name: "Minimum email font size" }).selectOption("0");
    await expect(body).toHaveCSS("font-size", "21px");
  });

  for (const fixture of ["smallTextTable", "smallTextFlow"]) {
    test(`${fixture} enforces a reversible font floor across styles and responsive layout`, async ({ page }) => {
      await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&fixture=${fixture}&minimumFontSize=18`);
      const frame = page.locator("iframe.message-body");
      const sizes = () => frame.evaluate((element) => {
        const doc = (element as HTMLIFrameElement).contentDocument!;
        return Array.from(doc.body.querySelectorAll("*"))
          .filter((node) => Array.from(node.childNodes).some((child) => child.nodeType === Node.TEXT_NODE && child.textContent?.trim()))
          .map((node) => parseFloat(doc.defaultView!.getComputedStyle(node).fontSize));
      });
      await expect.poll(async () => (await sizes()).every((size) => size >= 18)).toBe(true);
      const heading = fixture === "smallTextTable" ? "span[style*='2.8em']" : "h1";
      // The inline style is rewritten when enabled, so select by text instead.
      const headingText = fixture === "smallTextTable" ? "Large relative heading" : "Large heading";
      await expect(frame.contentFrame().getByText(headingText, { exact: true })).toHaveCSS("font-size", "28px");
      if (fixture === "smallTextTable") {
        await expect(frame.contentFrame().locator("table")).toHaveCSS("border-spacing", "4px");
        await expect(frame.contentFrame().locator("td").first()).toHaveCSS("line-height", "21.6px");
        await expect(frame.contentFrame().locator("td").last()).toHaveCSS("font-size", "0px");
      } else {
        await expect(frame.contentFrame().getByText("Hidden copy")).toBeHidden();
      }
      await page.getByRole("combobox", { name: "Minimum email font size" }).selectOption("22");
      await expect.poll(async () => (await sizes()).every((size) => size >= 22)).toBe(true);
      await expect(frame.contentFrame().getByText(headingText, { exact: true })).toHaveCSS("font-size", "28px");
      await page.setViewportSize({ width: 390, height: 900 });
      await expect.poll(async () => (await sizes()).every((size) => size >= 22)).toBe(true);
      await page.getByRole("combobox", { name: "Minimum email font size" }).selectOption("0");
      await expect.poll(async () => (await sizes()).some((size) => size < 18)).toBe(true);
      await expect(frame.contentFrame().locator(heading)).toHaveCSS("font-size", "28px");
      if (fixture === "smallTextFlow") await expect(frame.contentFrame().locator(".small-copy")).toHaveCSS("font-size", "8px");
    });
  }

  for (const theme of ["light", "dark"]) {
    for (const { fixture, prior, address, notice, quoted } of [
      { fixture: "repeatedTableFooter", prior: "earlierTableReport", address: "123 Example Street", notice: "please unsubscribe", quoted: false },
      { fixture: "repeatedFlowFooter", prior: "earlierFlowReport", address: "456 Demonstration Avenue", notice: "unsubscribe from future updates", quoted: false },
      { fixture: "tableFooterWithEmptyQuote", prior: "earlierTableReport", address: "123 Example Street", notice: "please unsubscribe", quoted: false },
      { fixture: "flowFooterWithEmptyQuote", prior: "earlierFlowReport", address: "456 Demonstration Avenue", notice: "unsubscribe from future updates", quoted: false },
      { fixture: "tableFooterBeforeQuote", prior: "earlierTableReport", address: "123 Example Street", notice: "please unsubscribe", quoted: true },
      { fixture: "flowFooterBeforeQuote", prior: "earlierFlowReport", address: "456 Demonstration Avenue", notice: "unsubscribe from future updates", quoted: true },
    ]) {
      for (const width of [390, 1200]) {
        test(`${fixture} remains complete in a conversation in ${theme} mode at ${width}px`, async ({ page }) => {
          await page.setViewportSize({ width, height: 900 });
          await openRenderingFixture(page, `/tests/email-rendering.html?theme=${theme}&fixture=${fixture}&prior=${prior}`);
          const frame = page.locator("iframe.message-body");
          const body = frame.contentFrame().locator("body");
          const addressText = body.getByText(address, { exact: false });
          const noticeText = body.getByText(notice, { exact: false });
          await expect(addressText).toBeVisible();
          await expect(noticeText).toBeVisible();
          const toggle = page.getByRole("button", { name: "Show quoted content" });
          if (quoted) await expect(toggle).toBeVisible();
          else await expect(toggle).toHaveCount(0);
          const logo = body.locator("img").first();
          // The address stays beside the logo, and the entire notice fits
          // inside the frame rather than leaving a truncated footer.
          const logoBox = (await logo.boundingBox())!;
          const addressBox = (await addressText.boundingBox())!;
          expect(addressBox.x).toBeGreaterThanOrEqual(logoBox.x + logoBox.width);
          const frameBox = (await frame.boundingBox())!;
          const noticeBox = (await noticeText.boundingBox())!;
          expect(noticeBox.y + noticeBox.height).toBeLessThanOrEqual(frameBox.y + frameBox.height);
          if (quoted) {
            await expect(body).not.toContainText("Earlier quoted message.");
            await toggle.click();
            await expect(body).toContainText("Earlier quoted message.");
            await expect(addressText).toBeVisible();
            await page.getByRole("button", { name: "Hide quoted content" }).click();
            await expect(body).not.toContainText("Earlier quoted message.");
            await expect(addressText).toBeVisible();
            await expect(noticeText).toBeVisible();
          }
        });
      }
    }

    for (const fixture of ["notification", "transactional"]) {
      for (const width of [390, 1200]) {
        test(`${fixture} stays contained in ${theme} mode at ${width}px`, async ({ page }) => {
          await page.setViewportSize({ width, height: 900 });
          await openRenderingFixture(page, `/tests/email-rendering.html?theme=${theme}&fixture=${fixture}`);
          const frame = page.locator("iframe.message-body");
          await expect(frame).toBeVisible();
          await expect.poll(() => frame.evaluate((element) => (element as HTMLIFrameElement).contentDocument?.body?.textContent?.trim().length ?? 0)).toBeGreaterThan(0);
          const expectedWidth = Math.min(width - 48, 760);
          await expect(frame).toHaveCSS("width", `${expectedWidth}px`);
          const box = await frame.boundingBox();
          expect(box?.height ?? 0).toBeGreaterThan(0);
          const overflow = await frame.evaluate((element) => {
            const root = (element as HTMLIFrameElement).contentDocument!.documentElement;
            return { scrollWidth: root.scrollWidth, clientWidth: root.clientWidth };
          });
          expect(overflow.scrollWidth).toBeLessThanOrEqual(overflow.clientWidth);
          await expect(page).toHaveScreenshot(`email-${fixture}-${theme}-${width}.png`, { animations: "disabled" });
        });
      }
    }
  }

  for (const { fixture, alt, imageWidth, imageHeight } of [
    { fixture: "iconCalloutFlexTable", alt: "info", imageWidth: 18, imageHeight: 18 },
    { fixture: "iconCalloutTable", alt: "note", imageWidth: 24, imageHeight: 24 },
    { fixture: "heightOnlyIconTable", alt: "mail", imageWidth: 20, imageHeight: 20 },
    { fixture: "heightOnlyIconFlex", alt: "notice", imageWidth: 40, imageHeight: 20 },
    { fixture: "declaredLogoHeaderTable", alt: "header logo", imageWidth: 101, imageHeight: 37 },
  ]) {
    for (const theme of ["light", "dark"]) {
      for (const width of [390, 1200]) {
        test(`${fixture} keeps its declared icon size beside wrapping text in ${theme} at ${width}px`, async ({ page }) => {
          await page.setViewportSize({ width, height: 900 });
          await openRenderingFixture(page, `/tests/email-rendering.html?theme=${theme}&images&fixture=${fixture}`);
          const content = page.locator("iframe.message-body").contentFrame();
          const icon = content.getByAltText(alt);
          await expect(icon).toHaveAttribute("src", /^data:image\//);
          await expect.poll(async () => (await icon.boundingBox())?.width).toBe(imageWidth);
          expect((await icon.boundingBox())!.height).toBe(imageHeight);
          if (fixture === "heightOnlyIconFlex") {
            for (const { name, cap } of [{ name: "inline cap", cap: 10 }, { name: "stylesheet cap", cap: 12 }]) {
              await expect.poll(async () => (await content.getByAltText(name).boundingBox())?.width).toBe(cap);
            }
          }
        });
      }
    }
  }

  test("legacy dimension attributes lay out exactly as the unsanitized HTML does", async ({ page, browser }) => {
    const measure = (root: Document) => Array.from(root.querySelectorAll("table, td"), (element) => {
      const style = root.defaultView!.getComputedStyle(element);
      return `${element.tagName} ${style.width}x${style.height} pad ${style.paddingLeft} spacing ${style.borderSpacing}`;
    });
    const reference = await browser.newPage();
    await reference.setContent(`<!doctype html><body style="margin:0">${emailRenderingFixtures.legacyDimensionAttributes}</body>`);
    const expected = await reference.evaluate(`(${measure.toString()})(document)`) as string[];
    await reference.close();

    await openRenderingFixture(page, "/tests/email-rendering.html?theme=light&fixture=legacyDimensionAttributes");
    const frame = page.locator("iframe.message-body");
    await expect(frame.contentFrame().locator("td").first()).toBeAttached();
    const messageFrame = (await (await frame.elementHandle())!.contentFrame())!;
    const actual = await messageFrame.evaluate(`(${measure.toString()})(document)`) as string[];

    expect(actual).toHaveLength(expected.length);
    expect(actual).toEqual(expected);
  });

  for (const fixture of ["backgroundIconLinks", "backgroundPanelLonghands"] as const) {
    test(`${fixture} places and scales its background image as the unsanitized HTML does`, async ({ page, browser }) => {
      const measure = (root: Document) => Array.from(root.body.querySelectorAll("*"), (element) => {
        const style = root.defaultView!.getComputedStyle(element);
        if (style.backgroundImage === "none") return null;
        return `${element.tagName} ${style.width}x${style.height} size ${style.backgroundSize} position ${style.backgroundPosition} repeat ${style.backgroundRepeat} origin ${style.backgroundOrigin} clip ${style.backgroundClip}`;
      }).filter(Boolean);
      const reference = await browser.newPage();
      await reference.setContent(`<!doctype html><body style="margin:0">${emailRenderingFixtures[fixture]}</body>`);
      const expected = await reference.evaluate(`(${measure.toString()})(document)`) as string[];
      await reference.close();
      expect(expected.length).toBeGreaterThan(0);

      await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&images&fixture=${fixture}`);
      const frame = page.locator("iframe.message-body");
      const messageFrame = (await (await frame.elementHandle())!.contentFrame())!;
      await expect.poll(() => messageFrame.evaluate(() => document.querySelectorAll("[data-blocked-src]").length)).toBe(0);
      await expect.poll(() => messageFrame.evaluate(`(${measure.toString()})(document)`)).toEqual(expected);
    });
  }

  for (const { fixture, alt, columnWidth, link } of [
    { fixture: "pxGutterFixedHeader", alt: "logo", columnWidth: 20, link: "Account" },
    { fixture: "pxIconColumnFixedTable", alt: "status", columnWidth: 56, link: "Open summary" },
  ]) {
    test(`${fixture} keeps px-suffixed column widths in a fixed-layout table`, async ({ page }) => {
      await page.setViewportSize({ width: 1200, height: 900 });
      await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&images&fixture=${fixture}`);
      const frame = page.locator("iframe.message-body");
      const content = frame.contentFrame();
      await expect(content.getByAltText(alt)).toHaveAttribute("src", /^data:image\//);
      const pxColumn = content.locator("td[width]").first();
      await expect.poll(async () => (await pxColumn.boundingBox())?.width).toBe(columnWidth);
      const frameBox = (await frame.boundingBox())!;
      const linkBox = (await content.getByRole("link", { name: link }).boundingBox())!;
      expect(linkBox.x + linkBox.width).toBeLessThanOrEqual(frameBox.x + frameBox.width);
      const overflow = await frame.evaluate((element) => {
        const root = (element as HTMLIFrameElement).contentDocument!.documentElement;
        return root.scrollWidth - root.clientWidth;
      });
      expect(overflow).toBeLessThanOrEqual(0);
    });
  }

  for (const { fixture, width } of [
    { fixture: "centeredHybridColumn", width: 600 },
    { fixture: "centeredStyledTable", width: 480 },
    { fixture: "centerWrappedTable", width: 480 },
    { fixture: "centerWrappedInline", width: 320 },
  ] as const) {
    test(`${fixture} centers its column in a wide pane and fills a narrow one`, async ({ page }) => {
      const gaps = () => page.locator("iframe.message-body").contentFrame().locator(".centered").evaluate((element) => {
        const box = element.getBoundingClientRect();
        const parent = element.parentElement!.getBoundingClientRect();
        return { width: Math.round(box.width), left: Math.round(box.left - parent.left), right: Math.round(parent.right - box.right) };
      });
      await page.setViewportSize({ width: 1400, height: 900 });
      await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&fixture=${fixture}`);
      await expect.poll(async () => (await gaps()).width).toBe(width);
      const wide = await gaps();
      expect(wide.left).toBeGreaterThan(0);
      expect(Math.abs(wide.left - wide.right)).toBeLessThanOrEqual(1);

      if (fixture === "centeredHybridColumn") {
        // max-width, not width: a pane narrower than the column fills it.
        await page.setViewportSize({ width: 390, height: 900 });
        await expect.poll(async () => (await gaps()).left).toBe(0);
        expect((await gaps()).right).toBe(0);
      }
    });
  }

  for (const { fixture, columnWidths, text } of [
    { fixture: "colWidthZeroWidthTable", columnWidths: [158, 601, 150], text: "300 USD" },
    { fixture: "colgroupWidthFixedTable", columnWidths: [160, 80, 240], text: "Ships next week" },
  ]) {
    test(`${fixture} sizes its columns from <col>/<colgroup> widths`, async ({ page }) => {
      await page.setViewportSize({ width: 1400, height: 900 });
      await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&fixture=${fixture}`);
      const content = page.locator("iframe.message-body").contentFrame();
      const cells = content.locator("tr").first().locator("td");
      await expect(cells).toHaveCount(columnWidths.length);
      for (const [index, width] of columnWidths.entries()) {
        // Fit-to-reader scales the document; declared column geometry must
        // stay intact in the sender's CSS pixels, including a zero-width table.
        await expect.poll(() => cells.nth(index).evaluate((cell) => Math.round(cell.getBoundingClientRect().width / Number(cell.ownerDocument.body.style.zoom)))).toBe(width);
      }
      const frame = page.locator("iframe.message-body");
      await expect.poll(() => frame.evaluate((element) => {
        const root = (element as HTMLIFrameElement).contentDocument!.documentElement;
        return root.scrollWidth - root.clientWidth;
      })).toBeLessThanOrEqual(0);
      // Collapsed columns wrap a word per line and clip it; sized columns keep
      // each row's text visible on a short row.
      const cell = content.getByText(text);
      await expect(cell).toBeVisible();
      const metrics = await cell.evaluate((element) => {
        const td = element.closest("td")!;
        return { clipped: td.scrollWidth - td.clientWidth, height: td.getBoundingClientRect().height };
      });
      expect(metrics.clipped).toBeLessThanOrEqual(0);
      expect(metrics.height).toBeLessThan(100);
    });
  }

  for (const { fixture, alt } of [
    { fixture: "heroInTable", alt: "hero" },
    { fixture: "heroInFlow", alt: "banner" },
  ]) {
    test(`${fixture} scales a wide image to fit a narrow pane`, async ({ page }) => {
      await page.setViewportSize({ width: 390, height: 900 });
      await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&images&fixture=${fixture}`);
      const frame = page.locator("iframe.message-body");
      const image = frame.contentFrame().getByAltText(alt);
      await expect(image).toHaveAttribute("src", /^data:image\//);
      const frameBox = (await frame.boundingBox())!;
      await expect.poll(async () => (await image.boundingBox())?.width).toBeLessThan(600);
      const imageBox = (await image.boundingBox())!;
      expect(imageBox.x + imageBox.width).toBeLessThanOrEqual(frameBox.x + frameBox.width);
      const overflow = await frame.evaluate((element) => {
        const root = (element as HTMLIFrameElement).contentDocument!.documentElement;
        return root.scrollWidth - root.clientWidth;
      });
      expect(overflow).toBeLessThanOrEqual(0);
    });
  }

  for (const { fixture, alt, caption, cap } of [
    { fixture: "intrinsicImageWithSenderCap", alt: "Sample floor plan", caption: "Please review it before our training session.", cap: 1508 },
    { fixture: "declaredImageWithSenderCap", alt: "Sample exhibit", caption: "The exhibit opens on Friday.", cap: 500 },
  ]) {
    test(`${fixture} fits the reader without shrinking text when the image loads`, async ({ page }) => {
      await page.setViewportSize({ width: 390, height: 900 });
      await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&images&fixture=${fixture}&minimumFontSize=18&zoom=100`);
      const frame = page.locator("iframe.message-body");
      const image = frame.contentFrame().getByAltText(alt);
      const text = frame.contentFrame().getByText(caption);
      await expect(image).toHaveAttribute("src", /^data:image\//);
      await expect.poll(() => image.evaluate((element: HTMLImageElement) => element.naturalWidth)).toBeGreaterThan(0);

      for (const width of [390, 1200]) {
        await page.setViewportSize({ width, height: 900 });
        const availableWidth = (await frame.boundingBox())!.width;
        await expect.poll(() => text.evaluate((element) => {
          const view = element.ownerDocument.defaultView!;
          return parseFloat(view.getComputedStyle(element).fontSize) * Number(element.ownerDocument.body.style.zoom);
        })).toBe(18);
        await expect.poll(() => frame.evaluate((element: HTMLIFrameElement) => {
          const root = element.contentDocument!.documentElement;
          return root.scrollWidth - root.clientWidth;
        })).toBeLessThanOrEqual(0);
        const box = (await image.boundingBox())!;
        expect(box.width).toBeLessThanOrEqual(Math.min(cap, availableWidth));
        expect(box.width / box.height).toBeCloseTo(2, 1);
        if (cap < availableWidth) expect(box.width).toBe(cap);
      }
    });
  }

  for (const { fixture, alt, declaredWidth, declaredHeight } of [
    { fixture: "wideBoxInNarrowCell", alt: "wide box", declaredWidth: 400, declaredHeight: 100 },
    { fixture: "wideBoxInNarrowFlow", alt: "wide flow", declaredWidth: 300, declaredHeight: 100 },
  ]) {
    test(`${fixture} keeps its declared proportions when it shrinks to fit`, async ({ page }) => {
      await page.setViewportSize({ width: 390, height: 900 });
      await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&images&fixture=${fixture}`);
      const image = page.locator("iframe.message-body").contentFrame().getByAltText(alt);
      await expect(image).toHaveAttribute("src", /^data:image\//);
      await expect.poll(async () => (await image.boundingBox())?.width).toBeLessThan(declaredWidth);
      const box = (await image.boundingBox())!;
      expect(box.width).toBeGreaterThan(0);
      expect(box.height).toBeLessThan(declaredHeight);
      expect(box.width / box.height).toBeCloseTo(declaredWidth / declaredHeight, 1);
    });
  }

  for (const fixture of ["preformattedInFixedTable", "preformattedInFlow"]) {
    for (const width of [390, 1200]) {
      test(`${fixture} wraps long preformatted lines inside the pane at ${width}px`, async ({ page }) => {
        await page.setViewportSize({ width, height: 900 });
        await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&fixture=${fixture}`);
        const frame = page.locator("iframe.message-body");
        const pre = frame.contentFrame().locator("pre");
        await expect(pre).toHaveCSS("white-space", "pre-wrap");
        const metrics = await pre.evaluate((element) => {
          const root = element.ownerDocument.documentElement;
          // Measure one rendered line: a computed line-height of `normal` is not a number.
          const probe = element.cloneNode(false) as HTMLElement;
          probe.textContent = "x";
          element.after(probe);
          const lineHeight = probe.getBoundingClientRect().height;
          probe.remove();
          return {
            preOverflow: element.scrollWidth - element.clientWidth,
            rootOverflow: root.scrollWidth - root.clientWidth,
            lines: Math.round(element.getBoundingClientRect().height / lineHeight),
            text: element.textContent ?? "",
          };
        });
        expect(metrics.preOverflow).toBeLessThanOrEqual(0);
        expect(metrics.rootOverflow).toBeLessThanOrEqual(0);
        // Every authored line break survives, and long lines add wrapped rows.
        const authoredLines = metrics.text.replace(/^\n/, "").replace(/\n\s*$/, "").split("\n").length;
        expect(metrics.lines).toBeGreaterThan(authoredLines);
      });
    }
  }

  test("author CSS keeps preformatted text unwrapped when it asks to", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 900 });
    await openRenderingFixture(page, "/tests/email-rendering.html?theme=light&fixture=preformattedAuthorNoWrap");
    const pre = page.locator("iframe.message-body").contentFrame().locator("pre");
    await expect(pre).toHaveCSS("white-space", "pre");
    expect(await pre.evaluate((element) => element.scrollWidth > element.clientWidth)).toBe(true);
  });

  for (const { fixture, current } of [
    { fixture: "replyAttributionWithLinkedAddress", current: "Thanks, that works." },
    { fixture: "replyAttributionInsideCitation", current: "Sounds good." },
    { fixture: "replyRuleThenHeaderBlock", current: "Thanks, will do." },
    { fixture: "replyCompleteHeaderBlockWithoutQuote", current: "Thanks" },
    { fixture: "replyAngleQuotedLines", current: "This is resolved now." },
  ]) {
    test(`${fixture} folds quoted history until the reader expands it`, async ({ page }) => {
      await openRenderingFixture(page, `/tests/email-rendering.html?theme=light&fixture=${fixture}`);
      const body = page.locator("iframe.message-body").contentFrame().locator("body");
      await expect(body).toContainText(current);
      await expect(body).not.toContainText("Earlier message content.");

      await page.getByRole("button", { name: "Show quoted content" }).click();
      await expect(body).toContainText("Earlier message content.");
    });
  }

  for (const theme of ["light", "dark"]) {
    for (const width of [390, 1200]) {
      test(`bordered reply headers fold below the signature in ${theme} at ${width}px`, async ({ page }) => {
        await page.setViewportSize({ width, height: 720 });
        await openRenderingFixture(page, `/tests/email-rendering.html?theme=${theme}&fixture=replyBorderedHeaderAfterSignature`);
        const body = page.locator("iframe.message-body").contentFrame().locator("body");
        await expect(body.getByText("Field Operations")).toBeVisible();
        await expect(body).not.toContainText("Workshop supplies");

        await page.getByRole("button", { name: "Show quoted content" }).click();
        await expect(body).toContainText("Workshop supplies");
        await expect(body.getByText("Earlier message content.")).toBeVisible();

        await page.getByRole("button", { name: "Hide quoted content" }).click();
        await expect(body).not.toContainText("Earlier message content.");
        await expect(body.getByText("Field Operations")).toBeVisible();
      });
    }
  }

  for (const fixture of ["replyWithPaddedSignature", "replyWithLayoutSignature"]) {
    test(`whole signature blocks fold and expand in ${fixture}`, async ({ page }) => {
      await openRenderingFixture(page, `/tests/email-rendering.html?fixture=${fixture}&sender=sam%40example.com`);
      const body = page.locator("iframe.message-body").contentFrame().locator("body");
      await expect(body).toContainText("The workshop is booked.");
      await expect(body).not.toContainText("Field Operations");

      await page.getByRole("button", { name: "Show quoted content" }).click();
      await expect(body).toContainText("Field Operations");
      await expect(body).toContainText("Earlier workshop arrangements.");
      await page.getByRole("button", { name: "Hide quoted content" }).click();
      await expect(body).not.toContainText("Field Operations");
    });
  }

  test("keeps the quoted-history toggle at the fold so it can refold", async ({ page }) => {
    await openRenderingFixture(page, "/tests/email-rendering.html?theme=light&fixture=replyAttributionInsideCitation");
    const frame = page.locator("iframe.message-body");
    const body = frame.contentFrame().locator("body");
    const marker = frame.contentFrame().locator("span[data-quoted-history-fold]");
    const show = page.getByRole("button", { name: "Show quoted content" });
    await expect(body).toContainText("Sounds good.");

    const toggleTop = async (name: string) => (await page.getByRole("button", { name }).boundingBox())!.y;
    const markerTop = async () => (await marker.boundingBox())!.y;
    const collapsedTop = await toggleTop("Show quoted content");
    expect(Math.abs(collapsedTop - (await markerTop()) - 8)).toBeLessThanOrEqual(1);
    const collapsedFrameHeight = (await frame.boundingBox())!.height;

    await show.click();
    await expect(body).toContainText("Earlier message content.");
    await expect.poll(async () => (await frame.boundingBox())!.height).toBeGreaterThan(collapsedFrameHeight);
    expect(Math.abs((await toggleTop("Hide quoted content")) - collapsedTop)).toBeLessThanOrEqual(2);
    const quotedTop = await body.getByText("Earlier message content.").boundingBox();
    expect(quotedTop!.y).toBeGreaterThan(collapsedTop);

    await page.getByRole("button", { name: "Hide quoted content" }).click();
    await expect(body).not.toContainText("Earlier message content.");
    expect(Math.abs((await toggleTop("Show quoted content")) - collapsedTop)).toBeLessThanOrEqual(2);
  });

  test("folds a signature repeated from an earlier message along with the quoted history", async ({ page }) => {
    await openRenderingFixture(page, "/tests/email-rendering.html?theme=light&fixture=replyRepeatingSignature&prior=earlierMessageWithSignature");
    const body = page.locator("iframe.message-body").contentFrame().locator("body");
    await expect(body).toContainText("Fixed now.");
    await expect(body).not.toContainText("Engineering Lead");
    await expect(body).not.toContainText("Earlier message content.");

    await page.getByRole("button", { name: "Show quoted content" }).click();
    await expect(body).toContainText("Engineering Lead");
    await expect(body).toContainText("Earlier message content.");
  });

  for (const { fixture, linkedAlt, standaloneAlt, unlinkedAnchorAlt } of [
    {
      fixture: "linkedImagesTable",
      linkedAlt: "Linked banner",
      standaloneAlt: "Standalone photo",
      unlinkedAnchorAlt: "Unsafe link photo",
    },
    {
      fixture: "linkedImagesFlow",
      linkedAlt: "Nested linked card",
      standaloneAlt: "Standalone diagram",
      unlinkedAnchorAlt: "Hrefless anchor photo",
    },
  ]) {
    test(`${fixture} shows pointer cursor on linked images and zoom-in on standalone or hrefless images`, async ({ page }) => {
      await openRenderingFixture(page, `/tests/email-rendering.html?fixture=${fixture}&images`);
      const content = page.locator("iframe.message-body").contentFrame();
      const linked = content.getByAltText(linkedAlt);
      const standalone = content.getByAltText(standaloneAlt);
      const unlinkedAnchor = content.getByAltText(unlinkedAnchorAlt);

      for (const image of [linked, standalone, unlinkedAnchor]) {
        await expect(image).toHaveAttribute("src", /^data:/);
      }

      expect(await linked.evaluate((el) => getComputedStyle(el).cursor)).toBe("pointer");
      expect(await standalone.evaluate((el) => getComputedStyle(el).cursor)).toBe("zoom-in");
      expect(await unlinkedAnchor.evaluate((el) => getComputedStyle(el).cursor)).toBe("zoom-in");
    });
  }
});

test("attachment thumbnail fallback retains only small rasters for landscape JPEG and PNG sources", async ({ page }) => {
  await page.goto("/tests/email-rendering.html?fixture=wideNestedNewsletter", { waitUntil: "domcontentloaded" });
  const sizes = await page.evaluate(async () => {
    // Exercise real browser decoding and canvas output, which jsdom cannot render.
    const modulePath = "/src/attachmentThumbnailLoader.ts";
    const { resizeAttachmentThumbnail } = await import(modulePath);
    const result = [];
    for (const name of ["ridge-line.jpg", "regional-rollout.png"]) {
      const blob = await (await fetch(`/src/data/showcaseImages/${name}`)).blob();
      const original = await new Promise<string>((resolve, reject) => {
        const reader = new FileReader(); reader.onload = () => resolve(reader.result as string); reader.onerror = reject; reader.readAsDataURL(blob);
      });
      const source = new Image(); source.src = original; await source.decode();
      const thumbnail = await resizeAttachmentThumbnail(original);
      const image = new Image(); image.src = thumbnail; await image.decode();
      result.push({ width: image.naturalWidth, height: image.naturalHeight, originalPixels: source.naturalWidth * source.naturalHeight, thumbnailBytes: thumbnail.length, png: thumbnail.startsWith("data:image/png;base64,") });
    }
    return result;
  });
  for (const size of sizes) {
    expect(size.width).toBeGreaterThan(0);
    expect(size.height).toBeGreaterThan(0);
    expect(Math.max(size.width, size.height)).toBeLessThanOrEqual(EMAIL_IMAGE_LIMITS.attachmentThumbnailEdgePx);
    expect(size.width * size.height).toBeLessThan(size.originalPixels);
    expect(size.thumbnailBytes).toBeLessThanOrEqual(EMAIL_IMAGE_LIMITS.maxAttachmentThumbnailDataUriBytes);
    expect(size.png).toBe(true);
  }
});
