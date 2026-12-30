import { describe, expect, it } from "vitest";
import { EMAIL_ZOOM, parseEmailZoom, EMAIL_MINIMUM_FONT_SIZE, parseEmailMinimumFontSize, EMAIL_TEXT_COLORS, parseEmailTextColors, belowMinimumContrast, isDeliberatelyHiddenText, EMAIL_CSS_LIMITS, EMAIL_IMAGE_LIMITS, parseInlineRasterDataUri, preservedImageMinWidth, declaredImageAspectRatio, emailFrameHeight, sanitizeCssDeclaration, sanitizeHtmlCellPadding, sanitizeHtmlDimension, sanitizeHtmlFontSize, EMAIL_LEGACY_FONT_SIZE, safeStyleProperties } from "./emailRenderingPolicy";

describe("email rendering numeric policy", () => {
  it("validates email zoom at both bounds without clamping or accepting CSS", () => {
    const { minPercent, maxPercent, defaultPercent } = EMAIL_ZOOM;
    for (const value of [minPercent, minPercent + 1, 125, maxPercent - 1, maxPercent]) {
      expect(parseEmailZoom(value)).toBe(value);
    }
    for (const value of [minPercent - 1, maxPercent + 1, 0, -1, 125.5, NaN, Infinity, undefined, "125", "125%;background:url(https://tracker.invalid)"]) {
      expect(parseEmailZoom(value)).toBe(defaultPercent);
    }
    // Magnification is a reader capability, never sender CSS.
    expect(sanitizeCssDeclaration("zoom", "2")).toBeNull();
  });
  it("validates the reader font floor at both boundaries without silently clamping", () => {
    const { minPx, maxPx } = EMAIL_MINIMUM_FONT_SIZE;
    expect(parseEmailMinimumFontSize(0)).toBe(0);
    expect(parseEmailMinimumFontSize(minPx - 1)).toBe(0);
    expect(parseEmailMinimumFontSize(minPx)).toBe(minPx);
    expect(parseEmailMinimumFontSize(minPx + 1)).toBe(minPx + 1);
    expect(parseEmailMinimumFontSize(maxPx - 1)).toBe(maxPx - 1);
    expect(parseEmailMinimumFontSize(maxPx)).toBe(maxPx);
    expect(parseEmailMinimumFontSize(maxPx + 1)).toBe(0);
    for (const value of [-1, 18.5, NaN, Infinity, "18", "18px; background:url(https://tracker.invalid)"]) {
      expect(parseEmailMinimumFontSize(value)).toBe(0);
    }
  });
  it("accepts only the known text color modes and defaults to the contrast floor", () => {
    for (const mode of EMAIL_TEXT_COLORS.modes) expect(parseEmailTextColors(mode)).toBe(mode);
    for (const value of [undefined, null, "", "invert", "APP", 1, "app;color:red"]) {
      expect(parseEmailTextColors(value)).toBe("contrast");
    }
  });
  it("applies the text contrast thresholds below, at, and above each limit", () => {
    const { minContrastRatio, hiddenTextMaxContrast } = EMAIL_TEXT_COLORS;
    expect(belowMinimumContrast(minContrastRatio - 0.01)).toBe(true);
    expect(belowMinimumContrast(minContrastRatio)).toBe(false);
    expect(belowMinimumContrast(minContrastRatio + 0.01)).toBe(false);
    expect(isDeliberatelyHiddenText(hiddenTextMaxContrast - 0.01)).toBe(true);
    expect(isDeliberatelyHiddenText(hiddenTextMaxContrast)).toBe(true);
    expect(isDeliberatelyHiddenText(hiddenTextMaxContrast + 0.01)).toBe(false);
  });
  it("reads <font size> absolute and relative values within the legacy scale without clamping", () => {
    const { min, max, relativeBase } = EMAIL_LEGACY_FONT_SIZE;
    expect(sanitizeHtmlFontSize(String(min - 1))).toBeNull();
    expect(sanitizeHtmlFontSize(String(min))).toBe(String(min));
    expect(sanitizeHtmlFontSize(String(min + 1))).toBe(String(min + 1));
    expect(sanitizeHtmlFontSize(String(max - 1))).toBe(String(max - 1));
    expect(sanitizeHtmlFontSize(String(max))).toBe(String(max));
    expect(sanitizeHtmlFontSize(String(max + 1))).toBeNull();
    expect(sanitizeHtmlFontSize(`+${max - relativeBase}`)).toBe(String(max));
    expect(sanitizeHtmlFontSize(`+${max - relativeBase + 1}`)).toBeNull();
    expect(sanitizeHtmlFontSize(`-${relativeBase - min}`)).toBe(String(min));
    expect(sanitizeHtmlFontSize(`-${relativeBase - min + 1}`)).toBeNull();
    expect(sanitizeHtmlFontSize(" 2px")).toBe("2");
    expect(sanitizeHtmlFontSize("2;color:red")).toBe("2");
    for (const value of ["", "+", "large", "x2", "99999999999999999999"]) {
      expect([value, sanitizeHtmlFontSize(value)]).toEqual([value, null]);
    }
  });

  it("preserves declared image widths only up to the preserved-width limit", () => {
    const max = EMAIL_IMAGE_LIMITS.maxPreservedImageWidthPx;
    expect(preservedImageMinWidth(null, String(max - 1))).toBe(`${max - 1}px`);
    expect(preservedImageMinWidth(null, String(max))).toBe(`${max}px`);
    expect(preservedImageMinWidth(null, String(max + 1))).toBeNull();
    expect(preservedImageMinWidth(`${max - 1}px`, null)).toBe(`${max - 1}px`);
    expect(preservedImageMinWidth(`${max}px`, null)).toBe(`${max}px`);
    expect(preservedImageMinWidth(`${max + 1}px`, null)).toBeNull();
    expect(preservedImageMinWidth(null, "17.5")).toBe("17.5px");
    // An inline CSS width overrides the attribute, so it alone decides.
    expect(preservedImageMinWidth(`${max + 1}px`, "18")).toBeNull();
    expect(preservedImageMinWidth("50%", "18")).toBeNull();
    expect(preservedImageMinWidth("auto", "18")).toBeNull();
    expect(preservedImageMinWidth("18", null)).toBeNull();
    for (const value of ["0", "10%", "2em", "-4", "calc(10px)", ""]) {
      expect(preservedImageMinWidth(null, value)).toBeNull();
    }
  });

  it("derives an image's aspect ratio only from a declared pixel width and height", () => {
    expect(declaredImageAspectRatio(null, "101", null, "37")).toBe("101 / 37");
    expect(declaredImageAspectRatio("300px", null, "100px", null)).toBe("300 / 100");
    expect(declaredImageAspectRatio("17.5px", null, null, "7")).toBe("17.5 / 7");
    // Inline CSS overrides the attribute, so it alone decides each dimension.
    expect(declaredImageAspectRatio("400px", "20", "100px", "20")).toBe("400 / 100");
    expect(declaredImageAspectRatio("50%", "400", null, "100")).toBeNull();
    expect(declaredImageAspectRatio(null, "400", "auto", "100")).toBeNull();
    // A missing dimension already scales with the width.
    expect(declaredImageAspectRatio(null, "400", null, null)).toBeNull();
    expect(declaredImageAspectRatio(null, null, null, "100")).toBeNull();
    for (const value of ["0", "10%", "2em", "-4", "calc(10px)", "", "100;color:red"]) {
      expect([value, declaredImageAspectRatio(null, value, null, "100")]).toEqual([value, null]);
      expect([value, declaredImageAspectRatio(null, "100", null, value)]).toEqual([value, null]);
    }
  });

  it("grows the message frame with its content up to the frame-height limit", () => {
    const limit = EMAIL_CSS_LIMITS.maxFrameHeightPx;
    expect(emailFrameHeight(limit - 1)).toBe(limit - 1);
    expect(emailFrameHeight(limit)).toBe(limit);
    expect(emailFrameHeight(limit + 1)).toBe(limit);
    expect(emailFrameHeight(0)).toBe(0);
    expect(emailFrameHeight(-5)).toBe(0);
    expect(emailFrameHeight(Number.NaN)).toBe(0);
  });

  it("uses the same absolute and percentage boundaries for CSS and HTML dimensions", () => {
    expect(sanitizeCssDeclaration("width", "0px")).toBe("0px");
    expect(sanitizeCssDeclaration("width", `${EMAIL_CSS_LIMITS.maxAbsolutePx}px`)).toBe(`${EMAIL_CSS_LIMITS.maxAbsolutePx}px`);
    expect(sanitizeCssDeclaration("width", `${EMAIL_CSS_LIMITS.maxAbsolutePx + 1}px`)).toBeNull();
    for (const [property, color] of [["border-left", "rgb(221, 221, 221)"], ["border", "#ddd"]]) {
      if (!property || !color) throw new Error("expected a CSS property and color");
      expect(sanitizeCssDeclaration(property, `${EMAIL_CSS_LIMITS.maxAbsolutePx - 1}px solid ${color}`)).toBe(`${EMAIL_CSS_LIMITS.maxAbsolutePx - 1}px solid ${color}`);
      expect(sanitizeCssDeclaration(property, `${EMAIL_CSS_LIMITS.maxAbsolutePx}px solid ${color}`)).toBe(`${EMAIL_CSS_LIMITS.maxAbsolutePx}px solid ${color}`);
      expect(sanitizeCssDeclaration(property, `${EMAIL_CSS_LIMITS.maxAbsolutePx + 1}px solid ${color}`)).toBeNull();
    }
    expect(sanitizeHtmlDimension(String(EMAIL_CSS_LIMITS.maxAbsolutePx), false)).toBe(String(EMAIL_CSS_LIMITS.maxAbsolutePx));
    expect(sanitizeHtmlDimension(String(EMAIL_CSS_LIMITS.maxAbsolutePx + 1), false)).toBeNull();
    expect(sanitizeHtmlDimension(`${EMAIL_CSS_LIMITS.maxAbsolutePx - 1}px`, false)).toBe(String(EMAIL_CSS_LIMITS.maxAbsolutePx - 1));
    expect(sanitizeHtmlDimension(`${EMAIL_CSS_LIMITS.maxAbsolutePx}PX`, false)).toBe(String(EMAIL_CSS_LIMITS.maxAbsolutePx));
    expect(sanitizeHtmlDimension(`${EMAIL_CSS_LIMITS.maxAbsolutePx + 1}px`, false)).toBeNull();
    expect(sanitizeHtmlDimension(`${EMAIL_CSS_LIMITS.maxPercentage}%`, true)).toBe(`${EMAIL_CSS_LIMITS.maxPercentage}%`);
    expect(sanitizeHtmlDimension(`${EMAIL_CSS_LIMITS.maxPercentage + 1}%`, true)).toBeNull();
    expect(sanitizeHtmlDimension("50%", false)).toBeNull();
    expect(sanitizeHtmlCellPadding(String(EMAIL_CSS_LIMITS.maxAbsolutePx))).toBe(String(EMAIL_CSS_LIMITS.maxAbsolutePx));
    expect(sanitizeHtmlCellPadding(`${EMAIL_CSS_LIMITS.maxAbsolutePx}px`)).toBe(String(EMAIL_CSS_LIMITS.maxAbsolutePx));
    expect(sanitizeHtmlCellPadding(String(EMAIL_CSS_LIMITS.maxAbsolutePx + 1))).toBeNull();
  });

  // Expected values were measured from WebKit and Chromium computed styles:
  // legacy attributes keep their leading number and ignore the rest.
  it("reads width and height attributes the way browsers do", () => {
    const cases: Array<[string, string | null]> = [
      ["20", "20"], ["20px", "20"], ["20PX", "20"], ["20pt", "20"], ["20em", "20"], ["2vw", "2"],
      ["20 px", "20"], [" 20", "20"], ["\t20", "20"], ["\n20", "20"], ["\f20", "20"], ["\r20", "20"], ["20\t", "20"],
      ["20.", "20"], ["20.5", "20.5"], ["20.50px", "20.5"], ["183.207", "183.207"], ["020", "20"], ["0", "0"], ["0px", "0"],
      ["1e2", "1"], ["20.5.3", "20.5"], ["20px;color:red", "20"],
      ["20%", "20%"], ["20.%", "20%"], ["20.5%", "20.5%"], ["20%px", "20%"], ["20 %", "20"],
      [" 20", null], ["+20", null], ["-20", null], ["-20px", null], [".5", null], ["px", null], ["", null],
      ["auto", null], ["calc(20px)", null], ["２０", null],
    ];
    for (const [value, expected] of cases) {
      expect([value, sanitizeHtmlDimension(value, true)]).toEqual([value, expected]);
    }
    expect(sanitizeHtmlDimension("20%", false)).toBeNull();
    expect(sanitizeHtmlDimension("20.%", false)).toBeNull();
    expect(sanitizeHtmlDimension("20 %", false)).toBe("20");
  });

  it("reads cellpadding the way browsers do, including their zero fallback", () => {
    const cases: Array<[string, string | null]> = [
      ["20", "20"], ["20px", "20"], ["+20", "20"], ["20.9", "20"], ["20.9%", "20"], ["20%", "20"], ["007", "7"],
      ["\n20", "20"], ["20e1", "20"], ["0", "0"],
      // Browsers render these as zero padding rather than the 1px default.
      ["-20", "0"], ["-0", "0"], [" -5", "0"], ["+", "0"], ["-", "0"], ["+-1", "0"], ["auto", "0"], [" ", "0"], ["２０", "0"],
      // Only an empty attribute falls back to the default.
      ["", null],
    ];
    for (const [value, expected] of cases) {
      expect([value, sanitizeHtmlCellPadding(value)]).toEqual([value, expected]);
    }
    expect(sanitizeCssDeclaration("width", `${EMAIL_CSS_LIMITS.maxPercentage}%`)).toBe(`${EMAIL_CSS_LIMITS.maxPercentage}%`);
    expect(sanitizeCssDeclaration("width", `${EMAIL_CSS_LIMITS.maxPercentage + 1}%`)).toBeNull();
    expect(sanitizeCssDeclaration("height", "auto")).toBe("auto");
    expect(sanitizeCssDeclaration("border", "0")).toBe("0");
  });

  it("bounds relative lengths, font sizes, and unitless line heights without clamping", () => {
    expect(sanitizeCssDeclaration("padding", `${EMAIL_CSS_LIMITS.maxRelativeLength}em`)).toBe(`${EMAIL_CSS_LIMITS.maxRelativeLength}em`);
    expect(sanitizeCssDeclaration("padding", `${EMAIL_CSS_LIMITS.maxRelativeLength + 1}em`)).toBeNull();
    expect(sanitizeCssDeclaration("font-size", `${EMAIL_CSS_LIMITS.maxFontSizePx}px`)).toBe(`${EMAIL_CSS_LIMITS.maxFontSizePx}px`);
    expect(sanitizeCssDeclaration("font-size", `${EMAIL_CSS_LIMITS.maxFontSizePx + 1}px`)).toBeNull();
    expect(sanitizeCssDeclaration("font-size", `${EMAIL_CSS_LIMITS.maxFontSizePercentage}%`)).toBe(`${EMAIL_CSS_LIMITS.maxFontSizePercentage}%`);
    expect(sanitizeCssDeclaration("font-size", `${EMAIL_CSS_LIMITS.maxFontSizePercentage + 1}%`)).toBeNull();
    expect(sanitizeCssDeclaration("font", "14px Arial")).toBe("14px arial");
    // Zero is the lower bound, with or without a unit; nothing below it passes.
    expect(sanitizeCssDeclaration("font-size", "0")).toBe("0");
    expect(sanitizeCssDeclaration("font-size", "0px")).toBe("0px");
    expect(sanitizeCssDeclaration("font-size", "-0")).toBeNull();
    expect(sanitizeCssDeclaration("font-size", "-1px")).toBeNull();
    expect(sanitizeCssDeclaration("font-size", "00")).toBeNull();
    expect(sanitizeCssDeclaration("font-size", "1")).toBeNull();
    expect(sanitizeCssDeclaration("font", "0 Arial")).toBe("0 arial");
    expect(sanitizeCssDeclaration("font", "0/0px Arial")).toBe("0/0px arial");
    expect(sanitizeCssDeclaration("font", "0.5em Arial")).toBe("0.5em arial");
    expect(sanitizeCssDeclaration("font", "05 Arial")).toBeNull();
    expect(sanitizeCssDeclaration("line-height", String(EMAIL_CSS_LIMITS.maxLineHeightUnitless))).toBe(String(EMAIL_CSS_LIMITS.maxLineHeightUnitless));
    expect(sanitizeCssDeclaration("line-height", String(EMAIL_CSS_LIMITS.maxLineHeightUnitless + 1))).toBeNull();
  });

  it("bounds absolute units (pt, pc, in, cm, mm) by their px equivalent at the same limits as px", () => {
    // 4096px = 3072pt = 256pc exactly, so the px limit has an exact boundary in these units.
    const ptLimit = EMAIL_CSS_LIMITS.maxAbsolutePx * 3 / 4;
    expect(sanitizeCssDeclaration("width", `${ptLimit - 1}pt`)).toBe(`${ptLimit - 1}pt`);
    expect(sanitizeCssDeclaration("width", `${ptLimit}pt`)).toBe(`${ptLimit}pt`);
    expect(sanitizeCssDeclaration("width", `${ptLimit + 1}pt`)).toBeNull();
    const pcLimit = EMAIL_CSS_LIMITS.maxAbsolutePx / 16;
    expect(sanitizeCssDeclaration("width", `${pcLimit}pc`)).toBe(`${pcLimit}pc`);
    expect(sanitizeCssDeclaration("width", `${pcLimit + 1}pc`)).toBeNull();
    // The limit is not a whole number of in/cm/mm; test the values either side of it.
    const inLimit = EMAIL_CSS_LIMITS.maxAbsolutePx / 96;
    expect(sanitizeCssDeclaration("width", `${Math.floor(inLimit)}in`)).toBe(`${Math.floor(inLimit)}in`);
    expect(sanitizeCssDeclaration("width", `${Math.ceil(inLimit)}in`)).toBeNull();
    const cmLimit = inLimit * 2.54;
    expect(sanitizeCssDeclaration("width", `${Math.floor(cmLimit)}cm`)).toBe(`${Math.floor(cmLimit)}cm`);
    expect(sanitizeCssDeclaration("width", `${Math.ceil(cmLimit)}cm`)).toBeNull();
    const mmLimit = inLimit * 25.4;
    expect(sanitizeCssDeclaration("width", `${Math.floor(mmLimit)}mm`)).toBe(`${Math.floor(mmLimit)}mm`);
    expect(sanitizeCssDeclaration("width", `${Math.ceil(mmLimit)}mm`)).toBeNull();

    // Font sizes use the font px limit: 256px = 192pt exactly.
    const fontPtLimit = EMAIL_CSS_LIMITS.maxFontSizePx * 3 / 4;
    expect(sanitizeCssDeclaration("font-size", "11pt")).toBe("11pt");
    expect(sanitizeCssDeclaration("font-size", `${fontPtLimit}pt`)).toBe(`${fontPtLimit}pt`);
    expect(sanitizeCssDeclaration("font-size", `${fontPtLimit + 1}pt`)).toBeNull();
    expect(sanitizeCssDeclaration("font-size", "-1pt")).toBeNull();
    expect(sanitizeCssDeclaration("font", "11pt/115% Calibri, sans-serif")).toBe("11pt/115% calibri, sans-serif");
    expect(sanitizeCssDeclaration("font", `${fontPtLimit + 1}pt Calibri`)).toBeNull();

    // The Word/Outlook paragraph reset and spacing forms.
    expect(sanitizeCssDeclaration("margin", "0in")).toBe("0in");
    expect(sanitizeCssDeclaration("margin", "0in 0in 8.0pt")).toBe("0in 0in 8.0pt");
    expect(sanitizeCssDeclaration("margin-bottom", ".0001pt")).toBe(".0001pt");
    expect(sanitizeCssDeclaration("margin", "0in 0in .0001pt")).toBe("0in 0in .0001pt");
    expect(sanitizeCssDeclaration("font-size", ".5em")).toBe(".5em");
    expect(sanitizeCssDeclaration("border", ".5pt solid #ccc")).toBe(".5pt solid #ccc");
    expect(sanitizeCssDeclaration("margin-bottom", "0.0001pt")).toBe("0.0001pt");
    expect(sanitizeCssDeclaration("margin-left", "-0.5in")).toBe("-0.5in");
    expect(sanitizeCssDeclaration("padding-left", "-0.5in")).toBeNull();
    expect(sanitizeCssDeclaration("padding", "0in 5.4pt 0in 5.4pt")).toBe("0in 5.4pt 0in 5.4pt");
    expect(sanitizeCssDeclaration("border", "1pt solid windowtext")).toBe("1pt solid windowtext");
    expect(sanitizeCssDeclaration("border-top", "solid #e1e1e1 1.0pt")).toBe("solid #e1e1e1 1.0pt");
    expect(sanitizeCssDeclaration("line-height", "13.5pt")).toBe("13.5pt");
    expect(sanitizeCssDeclaration("flex", "1 1 2in")).toBe("1 1 2in");

    // Units outside the family stay rejected, and units never admit resources.
    for (const value of ["10vw", "10vh", "10ex", "10ch", "10q", "10 pt", "pt", ".pt", "1.pt", "..5pt", "1e2pt", "calc(1in)"]) {
      expect([value, sanitizeCssDeclaration("width", value)]).toEqual([value, null]);
    }
    expect(sanitizeCssDeclaration("margin", "0in url(https://tracker.example/x)")).toBeNull();
  });

  it("bounds a percentage line-height by its own font-relative limit, not the layout percentage", () => {
    // A percentage line-height multiplies the font size, like a unitless one;
    // the 100% layout cap would reject ordinary spacing such as 150%.
    expect(sanitizeCssDeclaration("line-height", "150%")).toBe("150%");
    const limit = EMAIL_CSS_LIMITS.maxLineHeightPercentage;
    expect(sanitizeCssDeclaration("line-height", `${limit - 1}%`)).toBe(`${limit - 1}%`);
    expect(sanitizeCssDeclaration("line-height", `${limit}%`)).toBe(`${limit}%`);
    expect(sanitizeCssDeclaration("line-height", `${limit + 1}%`)).toBeNull();
    expect(sanitizeCssDeclaration("font", "14px/150% Arial")).toBe("14px/150% arial");
    expect(sanitizeCssDeclaration("font", `14px/${limit + 1}% Arial`)).toBeNull();
    expect(sanitizeCssDeclaration("line-height", "-150%")).toBeNull();
    // Layout percentages keep the tighter cap.
    expect(sanitizeCssDeclaration("width", "150%")).toBeNull();
  });

  it("allows bounded negative margins but rejects them for padding and fixed overlays", () => {
    expect(sanitizeCssDeclaration("margin-top", "-12px")).toBe("-12px");
    expect(sanitizeCssDeclaration("padding-top", "-12px")).toBeNull();
    expect(sanitizeCssDeclaration("position", "fixed")).toBeNull();
    expect(sanitizeCssDeclaration("position", "absolute")).toBe("absolute");
    expect(sanitizeCssDeclaration("left", "-50%")).toBe("-50%");
    expect(sanitizeCssDeclaration("left", "-101%")).toBeNull();
  });

  it("accepts auto on margin longhands as the shorthand does, and nothing else new", () => {
    for (const side of ["top", "right", "bottom", "left"]) {
      expect(sanitizeCssDeclaration(`margin-${side}`, "auto")).toBe("auto");
      expect(sanitizeCssDeclaration(`margin-${side}`, " AUTO ")).toBe("auto");
      expect(sanitizeCssDeclaration(`margin-${side}`, "auto auto")).toBeNull();
      expect(sanitizeCssDeclaration(`margin-${side}`, "calc(100% - 10px)")).toBeNull();
      expect(sanitizeCssDeclaration(`margin-${side}`, "url(https://tracker.invalid/x.gif)")).toBeNull();
      expect(sanitizeCssDeclaration(`margin-${side}`, "expression(alert(1))")).toBeNull();
      expect(sanitizeCssDeclaration(`margin-${side}`, "-101%")).toBeNull();
    }
    expect(sanitizeCssDeclaration("margin", "0 auto")).toBe("0 auto");
  });

  it("bounds companion flex factors and cosmetic opacity values", () => {
    expect(sanitizeCssDeclaration("flex-grow", "16")).toBe("16");
    expect(sanitizeCssDeclaration("flex-grow", "17")).toBeNull();
    expect(sanitizeCssDeclaration("flex", "1 1 320px")).toBe("1 1 320px");
    expect(sanitizeCssDeclaration("flex", "17 1 320px")).toBeNull();
    expect(sanitizeCssDeclaration("opacity", "1")).toBe("1");
    expect(sanitizeCssDeclaration("opacity", "1.1")).toBeNull();
  });

  it("keeps the cosmetic list-marker family so a sender's marker reset survives", () => {
    // Senders repurpose <ol>/<ul> as layout scaffolding and suppress the
    // markers with their own CSS; dropping that reset leaks the UA's default
    // decimal/disc markers (the "1." "2." other clients don't show).
    expect(sanitizeCssDeclaration("list-style", "none")).toBe("none");
    expect(sanitizeCssDeclaration("list-style-type", "none")).toBe("none");
    expect(sanitizeCssDeclaration("list-style", "square inside")).toBe("square inside");
    expect(sanitizeCssDeclaration("list-style", "none inside none")).toBe("none inside none");
    expect(sanitizeCssDeclaration("list-style-type", "lower-roman")).toBe("lower-roman");
    expect(sanitizeCssDeclaration("list-style-position", "outside")).toBe("outside");
    expect(sanitizeCssDeclaration("list-style-image", "none")).toBe("none");
    // Malformed / out-of-family values are rejected rather than clamped.
    expect(sanitizeCssDeclaration("list-style-type", "bogus-glyph")).toBeNull();
    expect(sanitizeCssDeclaration("list-style-position", "floating")).toBeNull();
    expect(sanitizeCssDeclaration("list-style", "square inside circle")).toBeNull();
  });

  it("keeps the background-layout family so a background image is placed and scaled inside its box", () => {
    expect(sanitizeCssDeclaration("background-size", "48px 48px")).toBe("48px 48px");
    expect(sanitizeCssDeclaration("background-size", "cover")).toBe("cover");
    expect(sanitizeCssDeclaration("background-size", "contain")).toBe("contain");
    expect(sanitizeCssDeclaration("background-size", "auto 50%")).toBe("auto 50%");
    expect(sanitizeCssDeclaration("background-position", "center center")).toBe("center center");
    expect(sanitizeCssDeclaration("background-position", "50% 50%")).toBe("50% 50%");
    expect(sanitizeCssDeclaration("background-position", "right 8px bottom -4px")).toBe("right 8px bottom -4px");
    expect(sanitizeCssDeclaration("background-repeat", "no-repeat")).toBe("no-repeat");
    expect(sanitizeCssDeclaration("background-repeat", "repeat no-repeat")).toBe("repeat no-repeat");
    expect(sanitizeCssDeclaration("background-origin", "content-box")).toBe("content-box");
    expect(sanitizeCssDeclaration("background-clip", "padding-box")).toBe("padding-box");
    // Malformed / out-of-family values are rejected rather than clamped.
    expect(sanitizeCssDeclaration("background-size", "cover contain")).toBeNull();
    expect(sanitizeCssDeclaration("background-size", "-48px")).toBeNull();
    expect(sanitizeCssDeclaration("background-size", "48px 48px 48px")).toBeNull();
    expect(sanitizeCssDeclaration("background-size", "48px, 24px")).toBeNull();
    expect(sanitizeCssDeclaration("background-position", "center center, left top")).toBeNull();
    expect(sanitizeCssDeclaration("background-position", "left top left top left")).toBeNull();
    expect(sanitizeCssDeclaration("background-position", "calc(50% - 4px)")).toBeNull();
    expect(sanitizeCssDeclaration("background-repeat", "repeat-x repeat")).toBeNull();
    expect(sanitizeCssDeclaration("background-clip", "text")).toBeNull();
    expect(sanitizeCssDeclaration("background-attachment", "fixed")).toBeNull();
  });

  it("bounds background sizes and offsets by the shared absolute and percentage limits", () => {
    const { maxAbsolutePx, maxPercentage, maxRelativeLength } = EMAIL_CSS_LIMITS;
    for (const property of ["background-size", "background-position"]) {
      expect(sanitizeCssDeclaration(property, `${maxAbsolutePx - 1}px`)).toBe(`${maxAbsolutePx - 1}px`);
      expect(sanitizeCssDeclaration(property, `${maxAbsolutePx}px`)).toBe(`${maxAbsolutePx}px`);
      expect(sanitizeCssDeclaration(property, `${maxAbsolutePx + 1}px`)).toBeNull();
      expect(sanitizeCssDeclaration(property, `${maxPercentage - 1}%`)).toBe(`${maxPercentage - 1}%`);
      expect(sanitizeCssDeclaration(property, `${maxPercentage}%`)).toBe(`${maxPercentage}%`);
      expect(sanitizeCssDeclaration(property, `${maxPercentage + 1}%`)).toBeNull();
      expect(sanitizeCssDeclaration(property, `${maxRelativeLength}em`)).toBe(`${maxRelativeLength}em`);
      expect(sanitizeCssDeclaration(property, `${maxRelativeLength + 1}em`)).toBeNull();
    }
    expect(sanitizeCssDeclaration("background-position", `-${maxAbsolutePx}px`)).toBe(`-${maxAbsolutePx}px`);
    expect(sanitizeCssDeclaration("background-position", `-${maxAbsolutePx + 1}px`)).toBeNull();
  });

  it("never admits a remote image through the background-layout family", () => {
    for (const property of ["background-size", "background-position", "background-repeat", "background-origin", "background-clip"]) {
      expect(sanitizeCssDeclaration(property, "url(https://tracker.invalid/pixel.gif)")).toBeNull();
    }
    expect(sanitizeCssDeclaration("background", "url(https://tracker.invalid/pixel.gif) center/48px no-repeat")).toBeNull();
  });

  it("never admits a remote marker image through the list-style family", () => {
    // The shared url() ban must hold here too: no list property may fetch.
    expect(sanitizeCssDeclaration("list-style-image", "url(https://tracker.invalid/dot.gif)")).toBeNull();
    expect(sanitizeCssDeclaration("list-style", "url(https://tracker.invalid/dot.gif)")).toBeNull();
    expect(sanitizeCssDeclaration("list-style", "disc url(https://tracker.invalid/dot.gif)")).toBeNull();
  });
});


describe("generated background painting", () => {
  it("preserves gradient shorthand and generated image variants", () => {
    for (const image of [
      "linear-gradient(-12deg, #f6f6f6 35%, #0b2157 35.3%)",
      "linear-gradient(to bottom right, rgb(0, 20, 80), white 100%)",
      "radial-gradient(circle at center, navy, transparent 100%)",
      "repeating-linear-gradient(45deg, black 0px 10px, white 20px)",
      "repeating-radial-gradient(ellipse closest-side, red, blue)",
    ]) {
      expect(sanitizeCssDeclaration("background-image", image)).toBe(image);
      expect(sanitizeCssDeclaration("background", `#f6f6f6 ${image} repeat-x`)).toBe(`#f6f6f6 ${image} repeat-x`);
    }
  });

  it("bounds angles and stop geometry through the shared policy", () => {
    const limit = EMAIL_CSS_LIMITS.maxGradientAngleDeg;
    for (const angle of [limit - 1, limit, -limit]) {
      expect(sanitizeCssDeclaration("background-image", `linear-gradient(${angle}deg, red, blue)`)).not.toBeNull();
    }
    expect(sanitizeCssDeclaration("background-image", `linear-gradient(${limit + 1}deg, red, blue)`)).toBeNull();
    for (const offset of [-1, 0, 1]) {
      const result = sanitizeCssDeclaration("background-image", `linear-gradient(red, blue ${EMAIL_CSS_LIMITS.maxPercentage + offset}%)`);
      expect(result === null).toBe(offset > 0);
    }
  });

  it("rejects resources, active CSS, escaped functions, layers, and malformed gradients", () => {
    for (const value of [
      'url(https://tracker.invalid/pixel)',
      'linear-gradient(red, url(https://tracker.invalid/pixel))',
      'linear-gradient(red, blue), url(https://tracker.invalid/pixel)',
      'image-set(url(https://tracker.invalid/pixel) 1x)',
      'linear-gradient(red, expression(alert(1)))',
      'linear-gradient(red, var(--sender-color))',
      'linear-gradient(red, blue);position:fixed',
      'linear-gradient(red)', 'linear-gradient(red, blue',
      'linear-gradient(red,,blue)', 'linear-gradient(red, blue), linear-gradient(black, white)',
      String.raw`linear-gradient(red, u\72l(https://tracker.invalid/pixel))`,
    ]) {
      for (const property of ["background", "background-image"]) {
        expect([property, value, sanitizeCssDeclaration(property, value)]).toEqual([property, value, null]);
      }
    }
  });
});

describe("inline raster data URI policy", () => {
  it("admits supported raster base64 data URIs up to the byte limit", () => {
    for (const [input, expected] of [
      ["data:image/png;base64,iVBORw0KGgo=", "data:image/png;base64,iVBORw0KGgo="],
      ["  DATA:IMAGE/JPG;BASE64,AA\nBB==  ", "data:image/jpeg;base64,AABB=="],
      ["data:image/jpeg;base64,AAAA", "data:image/jpeg;base64,AAAA"],
      ["data:image/gif;base64,R0lGODlh", "data:image/gif;base64,R0lGODlh"],
      ["data:image/webp;base64,UklGRg==", "data:image/webp;base64,UklGRg=="],
      ["data:image/avif;base64,AAAA", "data:image/avif;base64,AAAA"],
    ]) {
      if (!input || !expected) throw new Error("expected a data URI and its parsed value");
      expect(parseInlineRasterDataUri(input)).toBe(expected);
    }

    const prefix = "data:image/png;base64,";
    const exactLimit = `${prefix}${"A".repeat(40)}`;
    expect(parseInlineRasterDataUri(exactLimit, exactLimit.length + 1)).toBe(exactLimit);
    expect(parseInlineRasterDataUri(exactLimit, exactLimit.length)).toBe(exactLimit);
    expect(parseInlineRasterDataUri(exactLimit, exactLimit.length - 1)).toBeNull();
  });

  it("rejects SVG, HTML, non-base64, and malformed payloads", () => {
    for (const value of [
      "data:image/svg+xml;base64,PHN2Zz4=",
      "data:image/svg+xml,<svg/>",
      "data:text/html;base64,PHNjcmlwdD4=",
      "data:image/png,not-base64",
      "data:image/png;base64,",
      "data:image/png;base64,***",
      "https://example.com/a.png",
    ]) {
      expect(parseInlineRasterDataUri(value), value).toBeNull();
    }
  });
});

describe("allowed CSS values", () => {
  // Rows moved from the SafeMessage sanitizer tests: the value grammar is
  // owned here, and SafeMessage keeps only the wiring checks.
  it.each([
    ["border-radius", "24px"],
    ["box-shadow", "1px 2px 4px rgba(153,153,153,0.2)"],
    ["text-decoration", "none"],
    ["text-transform", "uppercase"],
    ["letter-spacing", "1px"],
    ["white-space", "nowrap"],
    ["word-break", "break-word"],
    ["border-spacing", "0px"],
    ["color", "#ffffff"],
    ["font-family", "arial, helvetica, sans-serif"],
  ])("keeps %s: %s", (property, value) => {
    expect(sanitizeCssDeclaration(property, value)).toBe(value);
  });

  it.each([
    ["box-shadow", "0 0 0 9999px red inset, url(https://tracker.invalid)"],
    ["border-radius", "expression(alert(1))"],
    ["font-family", "var(--message-font)"],
    ["font-family", "url(https://tracker.invalid/font)"],
    ["font-size", "99999px"],
    ["font-size", "12"],
    ["border", "1px solid url(https://tracker.invalid)"],
  ])("rejects %s: %s", (property, value) => {
    expect(sanitizeCssDeclaration(property, value)).toBeNull();
  });

  // The `url(` check in sanitizeCssDeclaration does not see CSS escapes
  // (`u\72l(`), so each property's own validator is the guard. Every allowed
  // property must reject every hostile value, bare or beside a plausible one.
  const hostile = [
    "url(https://tracker.invalid/x)",
    "URL( https://tracker.invalid/x )",
    String.raw`u\72l(https://tracker.invalid/x)`,
    String.raw`\75rl(https://tracker.invalid/x)`,
    "expression(alert(1))",
    "var(--sender-value)",
    "attr(data-x)",
    "image-set(url(https://tracker.invalid/x) 1x)",
    "image-set('https://tracker.invalid/x' 1x)",
    ";position:fixed",
    "red;position:fixed",
    "0;position:fixed",
    "</style><script>alert(1)</script>",
    "calc(100% - 10px)",
    "calc(1px + 1px)",
    "env(safe-area-inset-top)",
  ];
  const companions = ["", "0 ", "red ", "solid ", "none ", "1px solid "];

  it("covers every allowed property", () => {
    expect(safeStyleProperties.length).toBeGreaterThan(80);
  });

  it.each(safeStyleProperties)("rejects every hostile value for %s", (property) => {
    const accepted: string[] = [];
    for (const value of hostile) {
      for (const companion of companions) {
        for (const candidate of [`${companion}${value}`, `${value} ${companion}0`.trim()]) {
          if (sanitizeCssDeclaration(property, candidate) !== null) accepted.push(candidate);
        }
      }
    }
    expect(accepted).toEqual([]);
  });

  it("keeps relative font sizes up to the relative font-size limit", () => {
    const limit = EMAIL_CSS_LIMITS.maxFontSizeRelative;
    for (const unit of ["em", "rem"]) {
      expect(sanitizeCssDeclaration("font-size", `${limit - 1}${unit}`)).toBe(`${limit - 1}${unit}`);
      expect(sanitizeCssDeclaration("font-size", `${limit}${unit}`)).toBe(`${limit}${unit}`);
      expect(sanitizeCssDeclaration("font-size", `${limit + 1}${unit}`)).toBeNull();
      expect(sanitizeCssDeclaration("font", `${limit}${unit} Arial`)).toBe(`${limit}${unit} arial`);
      expect(sanitizeCssDeclaration("font", `${limit + 1}${unit} Arial`)).toBeNull();
    }
  });

  it("applies the relative-length limit to rem as well as em", () => {
    const limit = EMAIL_CSS_LIMITS.maxRelativeLength;
    for (const unit of ["em", "rem"]) {
      expect(sanitizeCssDeclaration("padding", `${limit - 1}${unit}`)).toBe(`${limit - 1}${unit}`);
      expect(sanitizeCssDeclaration("padding", `${limit}${unit}`)).toBe(`${limit}${unit}`);
      expect(sanitizeCssDeclaration("padding", `${limit + 1}${unit}`)).toBeNull();
    }
  });

  it("keeps CSS percentages below and at the percentage limit", () => {
    const limit = EMAIL_CSS_LIMITS.maxPercentage;
    expect(sanitizeCssDeclaration("width", `${limit - 1}%`)).toBe(`${limit - 1}%`);
    expect(sanitizeCssDeclaration("width", `${limit}%`)).toBe(`${limit}%`);
    expect(sanitizeCssDeclaration("width", `${limit + 1}%`)).toBeNull();
  });

  it("bounds font sizes in px and percent below, at, and above their limits", () => {
    const { maxFontSizePx, maxFontSizePercentage } = EMAIL_CSS_LIMITS;
    expect(sanitizeCssDeclaration("font-size", `${maxFontSizePx - 1}px`)).toBe(`${maxFontSizePx - 1}px`);
    expect(sanitizeCssDeclaration("font-size", `${maxFontSizePx}px`)).toBe(`${maxFontSizePx}px`);
    expect(sanitizeCssDeclaration("font-size", `${maxFontSizePx + 1}px`)).toBeNull();
    expect(sanitizeCssDeclaration("font-size", `${maxFontSizePercentage - 1}%`)).toBe(`${maxFontSizePercentage - 1}%`);
    expect(sanitizeCssDeclaration("font-size", `${maxFontSizePercentage}%`)).toBe(`${maxFontSizePercentage}%`);
    expect(sanitizeCssDeclaration("font-size", `${maxFontSizePercentage + 1}%`)).toBeNull();
  });

  it.each([
    ["line-height", EMAIL_CSS_LIMITS.maxLineHeightUnitless],
    ["flex-grow", EMAIL_CSS_LIMITS.maxUnitlessFactor],
    ["flex-shrink", EMAIL_CSS_LIMITS.maxUnitlessFactor],
    ["opacity", EMAIL_CSS_LIMITS.maxOpacity],
  ])("bounds the unitless %s below, at, and above its limit", (property, limit) => {
    expect(sanitizeCssDeclaration(property, String(limit - 1))).toBe(String(limit - 1));
    expect(sanitizeCssDeclaration(property, String(limit))).toBe(String(limit));
    // One past the limit; opacity's limit is 1, so use a fraction of it too.
    expect(sanitizeCssDeclaration(property, String(limit + 1))).toBeNull();
    expect(sanitizeCssDeclaration(property, String(limit + 0.5))).toBeNull();
    expect(sanitizeCssDeclaration(property, String(limit - 0.5))).toBe(String(limit - 0.5));
  });

  it("bounds every px length in a box-shadow, positive or negative", () => {
    const limit = EMAIL_CSS_LIMITS.maxAbsolutePx;
    for (const sign of ["", "-"]) {
      expect(sanitizeCssDeclaration("box-shadow", `${sign}${limit - 1}px 0px 0px red`)).toBe(`${sign}${limit - 1}px 0px 0px red`);
      expect(sanitizeCssDeclaration("box-shadow", `${sign}${limit}px 0px 0px red`)).toBe(`${sign}${limit}px 0px 0px red`);
      expect(sanitizeCssDeclaration("box-shadow", `${sign}${limit + 1}px 0px 0px red`)).toBeNull();
      expect(sanitizeCssDeclaration("box-shadow", `0px 0px 0px ${sign}${limit + 1}px red`)).toBeNull();
    }
    expect(sanitizeCssDeclaration("box-shadow", "inset 1px 2px 3px 4px rgba(0,0,0,0.2)")).toBe("inset 1px 2px 3px 4px rgba(0,0,0,0.2)");
  });

  it("bounds a font-family value to its length limit", () => {
    const limit = EMAIL_CSS_LIMITS.maxFontFamilyLength;
    for (const length of [1, limit - 1, limit]) {
      expect(sanitizeCssDeclaration("font-family", "a".repeat(length))).toBe("a".repeat(length));
    }
    expect(sanitizeCssDeclaration("font-family", "a".repeat(limit + 1))).toBeNull();
    expect(sanitizeCssDeclaration("font-family", "")).toBeNull();
    expect(sanitizeCssDeclaration("font", `14px ${"a".repeat(limit)}`)).toBe(`14px ${"a".repeat(limit)}`);
    expect(sanitizeCssDeclaration("font", `14px ${"a".repeat(limit + 1)}`)).toBeNull();
  });
});
