/**
 * Shared rendering policy for sender-authored email HTML and CSS.
 *
 * This module is deliberately independent of React and DOMPurify so inline
 * declarations, embedded stylesheets, and legacy HTML dimensions all use the
 * same value grammar and numeric limits.
 */
export const EMAIL_CSS_LIMITS = {
  maxAbsolutePx: 4096,
  maxRelativeLength: 64,
  maxPercentage: 100,
  maxFontSizePx: 256,
  maxFontSizeRelative: 16,
  maxFontSizePercentage: 1600,
  maxLineHeightUnitless: 16,
  // A percentage line-height multiplies the font size, like a unitless one,
  // so it shares that bound (16 × 100%) rather than the layout cap.
  maxLineHeightPercentage: 1600,
  maxUnitlessFactor: 16,
  maxOpacity: 1,
  maxGradientAngleDeg: 360,
  maxFrameHeightPx: 50_000,
  /** Longest font-family value, in characters. */
  maxFontFamilyLength: 200,
} as const;

/** Reader-owned magnification; sender CSS cannot opt into this capability. */
export const EMAIL_ZOOM = { defaultPercent: 100, minPercent: 50, maxPercent: 200, stepPercent: 5 } as const;

export function parseEmailZoom(value: unknown): number {
  return typeof value === "number" && Number.isInteger(value)
    && value >= EMAIL_ZOOM.minPercent && value <= EMAIL_ZOOM.maxPercent
    ? value : EMAIL_ZOOM.defaultPercent;
}

/** Reader-owned accessibility preference; zero preserves sender typography. */
export const EMAIL_MINIMUM_FONT_SIZE = {
  disabled: 0,
  minPx: 12,
  maxPx: 32,
  minLineHeightRatio: 1.2,
} as const;

export function parseEmailMinimumFontSize(value: unknown): number {
  return typeof value === "number" && Number.isInteger(value)
    && (value === EMAIL_MINIMUM_FONT_SIZE.disabled
      || (value >= EMAIL_MINIMUM_FONT_SIZE.minPx && value <= EMAIL_MINIMUM_FONT_SIZE.maxPx))
    ? value : EMAIL_MINIMUM_FONT_SIZE.disabled;
}

/**
 * Reader-owned text color handling. `sender` keeps sender colors verbatim,
 * `contrast` changes only text below the minimum contrast ratio against the
 * background it is painted on, and `app` replaces sender text and background
 * colors with the reader's theme. Text within `hiddenTextMaxContrast` of a
 * background the sender painted is treated as deliberately hidden (preheader
 * filler, spacer text) and keeps its color.
 */
export const EMAIL_TEXT_COLORS = {
  modes: ["sender", "contrast", "app"],
  defaultMode: "contrast",
  minContrastRatio: 4.5,
  hiddenTextMaxContrast: 1.2,
} as const;

export type EmailTextColors = typeof EMAIL_TEXT_COLORS.modes[number];

export function parseEmailTextColors(value: unknown): EmailTextColors {
  return EMAIL_TEXT_COLORS.modes.find((mode) => mode === value) ?? EMAIL_TEXT_COLORS.defaultMode;
}

/** True when text must change to reach the reader's minimum contrast. */
export function belowMinimumContrast(ratio: number): boolean {
  return ratio < EMAIL_TEXT_COLORS.minContrastRatio;
}

/** True when text is close enough to a sender-painted background to be deliberately hidden. */
export function isDeliberatelyHiddenText(ratio: number): boolean {
  return ratio <= EMAIL_TEXT_COLORS.hiddenTextMaxContrast;
}

/**
 * Resource budgets for remote and embedded images. These are kept beside the
 * other sender-controlled rendering limits so components do not invent local
 * caps. The native proxy independently enforces its byte/pixel/cache bounds at
 * the trust boundary; these limits additionally bound fan-out and frontend
 * copies for each rendered message.
 */
export const EMAIL_IMAGE_LIMITS = {
  maxConcurrentGlobally: 4,
  maxPendingGlobally: 40,
  maxConcurrentPerMessage: 2,
  maxImagesPerMessage: 40,
  maxDataUriBytesPerMessage: 20 * 1024 * 1024,
  /**
   * Largest declared pixel width kept as an image's minimum width. The frame's
   * `max-width: 100%` fallback lets table layout compress an image to nothing
   * beside wrapping text; icons, avatars and social buttons up to this width
   * keep their declared size, while wider images still scale to fit. Header
   * logos commonly declare around 100px, so they stay inside this limit too.
   */
  maxPreservedImageWidthPx: 128,
  /**
   * Attachment chip thumbnails. The per-file cap matches the native raster
   * validator's byte limit, so a larger file is never requested only to be
   * refused; the count and the shared per-message data-URI budget bound the
   * copies a message with many photos holds in the reader.
   */
  maxAttachmentThumbnailBytes: 5 * 1024 * 1024,
  maxAttachmentThumbnailsPerMessage: 8,
  attachmentThumbnailEdgePx: 40,
  maxAttachmentThumbnailDataUriBytes: 64 * 1024,
  maxConcurrentAttachmentThumbnails: 2,
} as const;

/** Only small PNG output from the thumbnail pipeline may reach a chip. */
export function parseAttachmentThumbnailDataUri(value: unknown): string | null {
  return typeof value === "string" && value.startsWith("data:image/png;base64,")
    && value.length <= EMAIL_IMAGE_LIMITS.maxAttachmentThumbnailDataUriBytes ? value : null;
}

/**
 * Quick Look previews in the Files details panel. The source cap mirrors the
 * native `PREVIEW_MAX_SOURCE_BYTES`, so a larger file is never downloaded only
 * to be refused; the cache bounds how many previews the panel holds while
 * moving between files.
 */
export const FILE_PREVIEW_LIMITS = {
  maxSourceBytes: 50 * 1024 * 1024,
  maxCachedPreviews: 20,
} as const;

/**
 * Bounds for quoted-history folding. Folding is visual normalization only; it
 * never changes what the security stages sanitize or contain.
 */
export const EMAIL_QUOTE_FOLDING_LIMITS = {
  /** Consecutive `>`-prefixed lines needed before a run counts as quoted history. */
  minQuoteRunLines: 5,
  /** Non-blank lines searched for a "wrote:" that hard-wrapped off its opener. */
  wrappedAttributionLookaheadLines: 3,
  /** Longest "On … wrote:" attribution, in characters, including a wrapped one. */
  maxAttributionLength: 500,
  /** Longest From/Sent/To/Subject header cluster, in non-blank lines. */
  maxHeaderClusterLines: 12,
  /** Distinct header fields (including From) a cluster needs to count as a quoted header. */
  minHeaderClusterFields: 3,
  /** Distinct header fields (with a Sent or Date) that make a cluster complete rather than partial. */
  completeHeaderClusterFields: 4,
  /** Evidence points a boundary needs, including the point for current content. */
  foldScoreThreshold: 4,
  /** Words per shingle when matching text repeated from earlier messages in the thread. */
  shingleWords: 4,
  /** Fraction of a line's words that matched shingles must cover for the line to count as repeated. */
  minSeenLineCoverage: 0.8,
  /** Matched shingles that let repeated text extend a structural fold or confirm a lone citation. */
  minCorroboratingShingles: 3,
} as const;

const colorValue ="(#[0-9a-f]{3,8}|rgba?\\([\\d.\\s,%]+\\)|hsla?\\([\\d.\\s,%]+\\)|transparent|currentcolor|[a-z]+)";
export const safeColor = new RegExp(`^${colorValue}$`, "i");

const namedValue = (values: string[]) => new RegExp(`^(?:${values.join("|")})$`, "i");
/**
 * CSS absolute length units as exact px ratios ([numerator, denominator]),
 * from the CSS Values spec: 1in = 96px = 72pt = 6pc = 2.54cm = 25.4mm.
 * Word and Outlook write paragraph spacing and type sizes in these units
 * (`margin:0in`, `font-size:11pt`). Each is a fixed multiple of px, so it is
 * checked against the same px limit and cannot reach anything px cannot.
 */
const ABSOLUTE_UNIT_PX: Record<string, readonly [number, number]> = {
  px: [1, 1],
  pt: [4, 3],
  pc: [16, 1],
  in: [96, 1],
  cm: [9600, 254],
  mm: [960, 254],
};
const lengthUnit = "px|pt|pc|in|cm|mm|em|rem";
// CSS numbers may omit the leading zero; Word writes `margin:0in 0in .0001pt`.
const cssNumber = "(?:\\d+(?:\\.\\d+)?|\\.\\d+)";
const cssLength = new RegExp(`^(-?)(${cssNumber})(${lengthUnit}|%)$`, "i");

/** Whether `amount` of an absolute `unit` stays within `pxLimit` CSS pixels. */
function absoluteWithin(amount: number, unit: string, pxLimit: number): boolean {
  const ratio = ABSOLUTE_UNIT_PX[unit];
  if (!ratio) return false;
  const [numerator, denominator] = ratio;
  return amount * numerator <= pxLimit * denominator;
}

function boundedLength(value: string, options: { allowNegative?: boolean; allowPercentage?: boolean } = {}): string | null {
  const trimmed = value.trim().toLowerCase();
  if (trimmed === "0") return "0";
  const match = trimmed.match(cssLength);
  if (!match) return null;
  const amount = Number(match[2]);
  const unit = match[3] ?? "";
  if (!Number.isFinite(amount) || (match[1] === "-" && !options.allowNegative)) return null;
  if (unit === "%") {
    return options.allowPercentage && amount <= EMAIL_CSS_LIMITS.maxPercentage ? trimmed : null;
  }
  if (unit in ABSOLUTE_UNIT_PX) return absoluteWithin(amount, unit, EMAIL_CSS_LIMITS.maxAbsolutePx) ? trimmed : null;
  return amount <= EMAIL_CSS_LIMITS.maxRelativeLength ? trimmed : null;
}

function fontSize(value: string): string | null {
  const trimmed = value.trim().toLowerCase();
  // Unitless zero is valid CSS and the common way senders collapse inline
  // whitespace or hide a block's text; it is the lower bound, not a new size.
  if (trimmed === "0") return trimmed;
  const match = trimmed.match(cssLength);
  if (!match || match[1] === "-") return null;
  const amount = Number(match[2]);
  if (!Number.isFinite(amount)) return null;
  const unit = match[3] ?? "";
  if (unit in ABSOLUTE_UNIT_PX) return absoluteWithin(amount, unit, EMAIL_CSS_LIMITS.maxFontSizePx) ? trimmed : null;
  const limit = unit === "%" ? EMAIL_CSS_LIMITS.maxFontSizePercentage : EMAIL_CSS_LIMITS.maxFontSizeRelative;
  return amount <= limit ? trimmed : null;
}

function lineHeight(value: string): string | null {
  const trimmed = value.trim().toLowerCase();
  if (trimmed === "normal") return trimmed;
  if (/^\d+(?:\.\d+)?$/.test(trimmed)) {
    return Number(trimmed) <= EMAIL_CSS_LIMITS.maxLineHeightUnitless ? trimmed : null;
  }
  const percentage = trimmed.match(/^(\d+(?:\.\d+)?)%$/);
  if (percentage) return Number(percentage[1]) <= EMAIL_CSS_LIMITS.maxLineHeightPercentage ? trimmed : null;
  return boundedLength(trimmed);
}

function unitlessFactor(value: string): string | null {
  const trimmed = value.trim().toLowerCase();
  if (!/^\d+(?:\.\d+)?$/.test(trimmed)) return null;
  return Number(trimmed) <= EMAIL_CSS_LIMITS.maxUnitlessFactor ? trimmed : null;
}

function opacity(value: string): string | null {
  const trimmed = value.trim().toLowerCase();
  if (!/^\d+(?:\.\d+)?$/.test(trimmed)) return null;
  return Number(trimmed) <= EMAIL_CSS_LIMITS.maxOpacity ? trimmed : null;
}

const safeFontFamily = new RegExp(`^(?=.{1,${EMAIL_CSS_LIMITS.maxFontFamilyLength}}$)[a-z0-9 _,'"-]+$`, "i");
const safeBorderWidthKeyword = /^(?:thin|medium|thick)$/;
const orderedBorder = new RegExp(`^(${cssNumber}(?:${lengthUnit}))\\s+(none|solid|dashed|dotted|double|groove|ridge|inset|outset)(?:\\s+(.+))?$`);
function border(value: string): string | null {
  const trimmed = value.trim().toLowerCase();
  if (/^(?:none|0|0px)$/.test(trimmed)) return trimmed;
  const ordered = trimmed.match(orderedBorder);
  // Width-style-color is how browsers serialize the shorthand (and how its
  // colors gain spaces, e.g. `rgb(1, 2, 3)`); its width obeys the same limit.
  if (ordered) return boundedLength(ordered[1] ?? "") !== null && (!ordered[3] || safeColor.test(ordered[3])) ? trimmed : null;
  const parts = trimmed.split(/\s+/);
  if (parts.length > 3) return null;
  const styles = new Set(["none", "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset"]);
  let widthSeen = false;
  let styleSeen = false;
  let colorSeen = false;
  for (const part of parts) {
    if (styles.has(part)) {
      if (styleSeen) return null;
      styleSeen = true;
    } else if (safeColor.test(part)) {
      if (colorSeen) return null;
      colorSeen = true;
    } else if (safeBorderWidthKeyword.test(part) || (boundedLength(part) !== null && !part.endsWith("%"))) {
      if (widthSeen) return null;
      widthSeen = true;
    } else return null;
  }
  return trimmed;
}

function boxShadow(value: string): string | null {
  const trimmed = value.trim().toLowerCase();
  if (trimmed === "none") return trimmed;
  const parts = trimmed.split(/\s+/);
  if (parts[0] === "inset") parts.shift();
  if (parts.length < 4 || parts.length > 5 || !safeColor.test(parts.at(-1) ?? "")) return null;
  const lengths = parts.slice(0, -1);
  if (!lengths.every((part) => /^-?\d+(?:\.\d+)?px$/.test(part) && Math.abs(Number.parseFloat(part)) <= EMAIL_CSS_LIMITS.maxAbsolutePx)) return null;
  return trimmed;
}

// List-marker capability family. These control only the presence, glyph, and
// gutter position of list-item markers — purely cosmetic. They cannot fetch a
// resource (the shared url() ban in sanitizeCssDeclaration rejects any value
// carrying url(), so list-style-image is limited to `none`), execute code,
// escape the iframe, or create an interactive surface. Senders routinely use
// `list-style: none` to repurpose <ol>/<ul> as layout scaffolding; without
// this family that reset is dropped and the UA's default decimal/disc markers
// leak through, which other mail clients suppress.
const listStyleTypes = [
  "none", "disc", "circle", "square", "decimal", "decimal-leading-zero",
  "lower-roman", "upper-roman", "lower-alpha", "upper-alpha", "lower-latin",
  "upper-latin", "lower-greek", "armenian", "georgian",
];
const listStyleType = namedValue(listStyleTypes);
const listStylePosition = namedValue(["inside", "outside"]);
const listStyleImage = namedValue(["none"]);
function listStyle(value: string): string | null {
  const trimmed = value.trim().toLowerCase();
  if (trimmed === "inherit" || trimmed === "initial") return trimmed;
  const parts = trimmed.split(/\s+/);
  if (parts.length === 0 || parts.length > 3) return null;
  let typeSeen = false;
  let positionSeen = false;
  let imageSeen = false;
  for (const part of parts) {
    if (listStylePosition.test(part)) {
      if (positionSeen) return null;
      positionSeen = true;
    } else if (listStyleType.test(part)) {
      // `none` matches both the type and image slots; prefer type (the near-
      // universal `list-style: none` reset) and only fall back to the image
      // slot once a type keyword has already been consumed.
      if (!typeSeen) {
        typeSeen = true;
      } else if (listStyleImage.test(part) && !imageSeen) {
        imageSeen = true;
      } else return null;
    } else if (listStyleImage.test(part)) {
      if (imageSeen) return null;
      imageSeen = true;
    } else return null;
  }
  return trimmed;
}

// Background-layout capability family. These place and scale an element's
// background image inside that element's own box — the sprite-style social
// icons and hero panels senders build from `background: url(...) center/48px
// no-repeat`. Without them a @2x image paints at its natural size from the
// top-left corner and is cropped by the element. They cannot fetch a resource
// (the shared url() ban in sanitizeCssDeclaration rejects any value carrying
// url(); the image itself is admitted only through the blocked-src proxy
// flow), execute code, or escape the iframe: background painting is always
// clipped to the element's border box. `background-clip: text` and
// `background-attachment` are deliberately excluded. Only one image layer is
// admitted, so comma-separated layer lists are rejected.
const backgroundBoxes = ["border-box", "padding-box", "content-box"];
const backgroundRepeatKeyword = namedValue(["repeat", "no-repeat", "repeat-x", "repeat-y", "space", "round"]);
const backgroundPositionKeyword = namedValue(["left", "right", "top", "bottom", "center"]);
function backgroundRepeat(value: string): string | null {
  const parts = value.trim().toLowerCase().split(/\s+/);
  if (parts.length > 2 || !parts.every((part) => backgroundRepeatKeyword.test(part))) return null;
  if (parts.length === 2 && parts.some((part) => /^repeat-[xy]$/.test(part))) return null;
  return parts.join(" ");
}
function backgroundPosition(value: string): string | null {
  const parts = value.trim().toLowerCase().split(/\s+/);
  if (parts.length > 4) return null;
  const valid = parts.every((part) => backgroundPositionKeyword.test(part)
    || boundedLength(part, { allowNegative: true, allowPercentage: true }) !== null);
  return valid ? parts.join(" ") : null;
}
function backgroundSize(value: string): string | null {
  const parts = value.trim().toLowerCase().split(/\s+/);
  const first = parts[0];
  if (parts.length === 1 && first !== undefined && /^(?:cover|contain)$/.test(first)) return first;
  if (parts.length > 2) return null;
  const valid = parts.every((part) => part === "auto" || boundedLength(part, { allowPercentage: true }) !== null);
  return valid ? parts.join(" ") : null;
}

// Generated background painting: bounded linear/radial gradients (including
// repeating variants), colors, and the existing background layout family.
// Only literal colors and geometry are accepted: no URLs, escapes, variables,
// resource functions, or executable CSS. Painting stays inside the element's
// box and adds no interaction or ability to escape the sandboxed iframe.
function backgroundTokens(value: string, separator: "comma" | "space"): string[] | null {
  if (/[\\\\;{}<>"']/.test(value)) return null;
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < value.length; i++) {
    const char = value.charAt(i);
    if (char === "(") depth++;
    if (char === ")" && --depth < 0) return null;
    if (depth === 0 && (separator === "comma" ? char === "," : /\s/.test(char))) {
      const part = value.slice(start, i).trim();
      if (part || separator === "comma") parts.push(part);
      start = i + 1;
    }
  }
  if (depth !== 0) return null;
  const last = value.slice(start).trim();
  if (last || separator === "comma") parts.push(last);
  return parts;
}

function gradientAngle(value: string): boolean {
  const match = value.match(/^(-?\d+(?:\.\d+)?)deg$/);
  return !!match && Math.abs(Number(match[1])) <= EMAIL_CSS_LIMITS.maxGradientAngleDeg;
}

function backgroundGradient(value: string): string | null {
  const trimmed = value.trim().toLowerCase();
  const match = trimmed.match(/^(?:repeating-)?(linear|radial)-gradient\((.*)\)$/);
  if (!match) return null;
  const args = backgroundTokens(match[2] ?? "", "comma");
  if (!args) return null;
  const first = args[0] ?? "";
  const linearDirection = gradientAngle(first)
    || /^to (?:left|right|top|bottom)(?: (?:left|right|top|bottom))?$/.test(first);
  const radialDirection = /^(?:(?:circle|ellipse)(?: (?:closest-side|farthest-side|closest-corner|farthest-corner))?|(?:closest-side|farthest-side|closest-corner|farthest-corner))(?: at .+)?$/.test(first)
    || /^at .+$/.test(first);
  if (match[1] === "linear" ? linearDirection : radialDirection) {
    if (match[1] === "radial" && first.includes("at ") && backgroundPosition(first.split("at ")[1] ?? "") === null) return null;
    args.shift();
  }
  if (args.length < 2) return null;
  for (const stop of args) {
    const tokens = backgroundTokens(stop, "space");
    if (!tokens || tokens.length < 1 || tokens.length > 3 || !safeColor.test(tokens[0] ?? "")) return null;
    if (!tokens.slice(1).every((token) => boundedLength(token, { allowNegative: true, allowPercentage: true }) !== null)) return null;
  }
  return trimmed;
}

function backgroundPaint(value: string): string | null {
  const trimmed = value.trim().toLowerCase();
  if (safeColor.test(trimmed) || trimmed === "none") return trimmed;
  const tokens = backgroundTokens(trimmed, "space");
  if (!tokens) return null;
  const images = tokens.filter((token) => backgroundGradient(token) !== null);
  if (images.length !== 1) return null;
  const remaining = tokens.filter((token) => token !== images[0]);
  // A single generated image with an optional fallback color and repeat mode.
  // Positions and sizes remain available through their typed longhands.
  let colorSeen = false;
  const repeat: string[] = [];
  for (const token of remaining) {
    if (backgroundRepeatKeyword.test(token)) repeat.push(token);
    else if (!colorSeen && safeColor.test(token)) colorSeen = true;
    else return null;
  }
  if (repeat.length && backgroundRepeat(repeat.join(" ")) === null) return null;
  return trimmed;
}

type Validator = (value: string) => string | null;
const regex = (pattern: RegExp): Validator => (value) => pattern.test(value.trim().toLowerCase()) ? value.trim().toLowerCase() : null;
const keyword = (values: string[]) => regex(namedValue(values));
const layoutLength = (options: { allowNegative?: boolean; allowPercentage?: boolean } = {}): Validator => (value) => boundedLength(value, options);
const autoOr = (validator: Validator): Validator => (value) => {
  const trimmed = value.trim().toLowerCase();
  return trimmed === "auto" ? trimmed : validator(value);
};

const flexBasisToken = new RegExp(`^(?:auto|content|0|${cssNumber}(?:${lengthUnit}|%))$`);
const fontShorthand = new RegExp(`^(?:(?:normal|italic|oblique)\\s+)?(?:(?:normal|small-caps)\\s+)?(?:(?:normal|bold|[1-9]00)\\s+)?(0|${cssNumber}(?:${lengthUnit}|%))(?:\\/(normal|${cssNumber}(?:${lengthUnit}|%)))?\\s+(.+)$`, "i");

const validators: Record<string, Validator> = {
  "text-align": keyword(["left", "right", "center", "justify", "start", "end"]),
  "font-weight": regex(/^(normal|bold|[1-9]00)$/),
  "font-style": keyword(["normal", "italic", "oblique"]),
  "font-family": regex(safeFontFamily),
  "text-decoration": regex(/^(none|underline|line-through)( (underline|line-through))?$/),
  "text-transform": keyword(["none", "uppercase", "lowercase", "capitalize"]),
  "vertical-align": keyword(["baseline", "top", "middle", "bottom", "sub", "super", "text-top", "text-bottom"]),
  "white-space": keyword(["normal", "nowrap", "pre", "pre-wrap", "pre-line"]),
  "word-break": keyword(["normal", "break-all", "keep-all", "break-word"]),
  "border-collapse": keyword(["collapse", "separate"]),
  "border-spacing": (value) => {
    const parts = value.trim().toLowerCase().split(/\s+/);
    return parts.length <= 2 && parts.every((part) => boundedLength(part) !== null) ? parts.join(" ") : null;
  },
  background: backgroundPaint,
  "background-image": (value) => value.trim().toLowerCase() === "none" ? "none" : backgroundGradient(value),
  color: regex(safeColor),
  "background-color": regex(safeColor),
  "background-position": backgroundPosition,
  "background-size": backgroundSize,
  "background-repeat": backgroundRepeat,
  "background-origin": keyword(backgroundBoxes),
  "background-clip": keyword(backgroundBoxes),
  opacity,
  "font-size": fontSize,
  "line-height": lineHeight,
  width: autoOr(layoutLength({ allowPercentage: true })),
  height: autoOr(layoutLength({ allowPercentage: true })),
  "min-width": autoOr(layoutLength({ allowPercentage: true })),
  "max-width": (value) => /^(none|auto)$/.test(value.trim().toLowerCase()) ? value.trim().toLowerCase() : boundedLength(value, { allowPercentage: true }),
  "min-height": autoOr(layoutLength({ allowPercentage: true })),
  "max-height": (value) => /^(none|auto)$/.test(value.trim().toLowerCase()) ? value.trim().toLowerCase() : boundedLength(value, { allowPercentage: true }),
  "margin": (value) => value.trim().toLowerCase().split(/\s+/).every((part) => /^(auto|0)$/.test(part) || boundedLength(part, { allowNegative: true, allowPercentage: true }) !== null) ? value.trim().toLowerCase() : null,
  padding: (value) => value.trim().toLowerCase().split(/\s+/).length <= 4 && value.trim().toLowerCase().split(/\s+/).every((part) => boundedLength(part, { allowPercentage: true }) !== null) ? value.trim().toLowerCase() : null,
  // Longhands accept `auto` like the shorthand above: `margin-left: auto;
  // margin-right: auto` is how a max-width column centers itself. `auto` is
  // a box-model keyword; it fetches nothing and can't move a box outside the
  // flow it already sits in.
  "margin-top": autoOr(layoutLength({ allowNegative: true, allowPercentage: true })),
  "margin-right": autoOr(layoutLength({ allowNegative: true, allowPercentage: true })),
  "margin-bottom": autoOr(layoutLength({ allowNegative: true, allowPercentage: true })),
  "margin-left": autoOr(layoutLength({ allowNegative: true, allowPercentage: true })),
  "padding-top": layoutLength({ allowPercentage: true }),
  "padding-right": layoutLength({ allowPercentage: true }),
  "padding-bottom": layoutLength({ allowPercentage: true }),
  "padding-left": layoutLength({ allowPercentage: true }),
  border,
  "border-top": border,
  "border-right": border,
  "border-bottom": border,
  "border-left": border,
  "border-color": (value) => value.trim().toLowerCase().split(/\s+/).length <= 4 && value.trim().toLowerCase().split(/\s+/).every((part) => safeColor.test(part)) ? value.trim().toLowerCase() : null,
  "border-style": keyword(["none", "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset"]),
  "border-width": (value) => value.trim().toLowerCase().split(/\s+/).length <= 4 && value.trim().toLowerCase().split(/\s+/).every((part) => safeBorderWidthKeyword.test(part) || boundedLength(part) !== null) ? value.trim().toLowerCase() : null,
  "border-radius": (value) => value.trim().toLowerCase().split(/\s+/).every((part) => boundedLength(part, { allowPercentage: true }) !== null) ? value.trim().toLowerCase() : null,
  "box-shadow": boxShadow,
  "box-sizing": keyword(["content-box", "border-box"]),
  display: keyword(["none", "block", "inline", "inline-block", "table", "table-cell", "table-row", "inline-table", "flex", "inline-flex"]),
  "list-style": listStyle,
  "list-style-type": keyword(listStyleTypes),
  "list-style-position": keyword(["inside", "outside"]),
  "list-style-image": keyword(["none"]),
  visibility: keyword(["visible", "hidden", "collapse"]),
  float: keyword(["none", "left", "right"]),
  clear: keyword(["none", "left", "right", "both"]),
  overflow: keyword(["visible", "hidden", "scroll", "auto"]),
  "overflow-x": keyword(["visible", "hidden", "scroll", "auto"]),
  "overflow-y": keyword(["visible", "hidden", "scroll", "auto"]),
  "table-layout": keyword(["auto", "fixed"]),
  "flex-direction": keyword(["row", "row-reverse", "column", "column-reverse"]),
  "flex-wrap": keyword(["nowrap", "wrap", "wrap-reverse"]),
  flex: (value) => {
    const trimmed = value.trim().toLowerCase();
    if (/^(none|auto|initial|inherit)$/.test(trimmed)) return trimmed;
    const parts = trimmed.split(/\s+/);
    if (parts.length < 1 || parts.length > 3 || unitlessFactor(parts[0] ?? "") === null) return null;
    if (parts[1] !== undefined && unitlessFactor(parts[1]) === null) return null;
    if (parts[2] !== undefined && !flexBasisToken.test(parts[2])) return null;
    if (parts[2] !== undefined && !/^(?:auto|content|0)$/.test(parts[2]) && boundedLength(parts[2], { allowPercentage: true }) === null) return null;
    return trimmed;
  },
  "flex-grow": unitlessFactor,
  "flex-shrink": unitlessFactor,
  "flex-basis": (value) => /^(auto|content)$/.test(value.trim().toLowerCase()) ? value.trim().toLowerCase() : boundedLength(value, { allowPercentage: true }),
  "align-items": keyword(["stretch", "flex-start", "flex-end", "center", "baseline", "start", "end"]),
  "align-self": keyword(["auto", "stretch", "flex-start", "flex-end", "center", "baseline", "start", "end"]),
  "align-content": keyword(["normal", "stretch", "flex-start", "flex-end", "center", "space-between", "space-around", "space-evenly", "start", "end"]),
  "justify-content": keyword(["normal", "flex-start", "flex-end", "center", "space-between", "space-around", "space-evenly", "start", "end"]),
  gap: layoutLength({ allowPercentage: true }),
  "row-gap": layoutLength({ allowPercentage: true }),
  "column-gap": layoutLength({ allowPercentage: true }),
  "mix-blend-mode": keyword(["normal", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn", "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity"]),
  "letter-spacing": (value) => value.trim().toLowerCase() === "normal" ? "normal" : layoutLength({ allowNegative: true })(value),
  position: keyword(["static", "relative", "absolute"]),
  top: layoutLength({ allowNegative: true, allowPercentage: true }),
  right: layoutLength({ allowNegative: true, allowPercentage: true }),
  bottom: layoutLength({ allowNegative: true, allowPercentage: true }),
  left: layoutLength({ allowNegative: true, allowPercentage: true }),
  font: (value) => {
    const match = value.trim().toLowerCase().match(fontShorthand);
    if (!match) return null;
    const size = match[1];
    const lineHeightPart = match[2];
    const family = match[3];
    if (size === undefined || family === undefined || fontSize(size) === null || (lineHeightPart && lineHeight(lineHeightPart) === null) || !safeFontFamily.test(family)) return null;
    return value.trim().toLowerCase();
  },
};

export function sanitizeCssDeclaration(property: string, value: string): string | null {
  const validator = validators[property.trim().toLowerCase()];
  if (!validator || /url\s*\(/i.test(value)) return null;
  return validator(value);
}

/**
 * Height to give the message iframe for a document of `contentHeight` CSS
 * pixels. Past the cap the frame stops growing and its document scrolls
 * internally, so tall content stays reachable without an unbounded layout.
 */
export function emailFrameHeight(contentHeight: number): number {
  if (!Number.isFinite(contentHeight) || contentHeight <= 0) return 0;
  return Math.min(contentHeight, EMAIL_CSS_LIMITS.maxFrameHeightPx);
}

// HTML's legacy presentational attributes are not CSS: they take no units,
// and browsers read them with lenient parsers that keep a leading number and
// ignore whatever follows it. The sanitizers below reproduce those parsers
// (HTML "rules for parsing dimension values" and "non-negative integers", as
// rendered by WebKit and Chromium) so that a sender's `width="20px"`,
// `width="20pt"` or `height="24 px"` lays out exactly as it does in other
// mail clients, rather than disappearing and changing table geometry. The
// result is always re-serialized from the parsed number, so no sender text
// survives past the leading digits, and the shared limits still apply:
// out-of-policy values are removed, never clamped.
const HTML_LEADING_WHITESPACE = "[\\t\\n\\f\\r ]*";
const LEGACY_DIMENSION = new RegExp(`^${HTML_LEADING_WHITESPACE}(\\d+)(?:\\.(\\d*))?(%)?`);
const LEGACY_INTEGER = new RegExp(`^${HTML_LEADING_WHITESPACE}([+-]?)(\\d*)`);

function canonicalDecimal(integer: string, fraction = ""): string {
  const whole = integer.replace(/^0+(?=\d)/, "");
  const decimals = fraction.replace(/0+$/, "");
  return decimals ? `${whole}.${decimals}` : whole;
}

/**
 * Sanitizes a `width` or `height` attribute (and `cellspacing`, which uses
 * the same parser with percentages ignored) the way browsers read it: a
 * leading number, a percentage only when `%` follows it immediately, and
 * anything after that ignored. Returns null — remove the attribute — for
 * values browsers ignore too (no leading digit, a sign, `calc()`, `auto`)
 * and for anything past the shared limits.
 */
export function sanitizeHtmlDimension(value: string, allowPercent: boolean): string | null {
  const match = LEGACY_DIMENSION.exec(value);
  if (!match) return null;
  const integer = match[1] ?? "";
  const fraction = match[2] ?? "";
  const percent = match[3];
  const number = canonicalDecimal(integer, fraction);
  const amount = Number(number);
  if (!Number.isFinite(amount)) return null;
  if (percent) return allowPercent && amount <= EMAIL_CSS_LIMITS.maxPercentage ? `${number}%` : null;
  return amount <= EMAIL_CSS_LIMITS.maxAbsolutePx ? number : null;
}

/**
 * Sanitizes a `cellpadding` attribute the way browsers read it: a whole
 * number with an optional sign, fraction and trailing text ignored. A value
 * that is negative or has no digits renders as zero padding, not as the
 * default, so it is written back as "0"; only an empty attribute falls back
 * to the default and is removed. Values past the absolute limit are removed.
 */
export function sanitizeHtmlCellPadding(value: string): string | null {
  if (value === "") return null;
  const match = LEGACY_INTEGER.exec(value);
  const sign = match?.[1] ?? "";
  const digits = match?.[2] ?? "";
  if (!digits || sign === "-") return "0";
  const number = canonicalDecimal(digits);
  return Number(number) <= EMAIL_CSS_LIMITS.maxAbsolutePx ? number : null;
}

/** `<font size>` keywords: 1–7, the legacy scale browsers map to CSS sizes. */
export const EMAIL_LEGACY_FONT_SIZE = { min: 1, max: 7, relativeBase: 3 } as const;

/**
 * Sanitizes a `<font size>` attribute the way browsers read it: a whole
 * number, absolute or (with a sign) relative to size 3, trailing text
 * ignored. Returns the absolute size, or null — remove the attribute — for
 * a value with no digits or one whose size falls outside 1–7.
 */
export function sanitizeHtmlFontSize(value: string): string | null {
  const match = LEGACY_INTEGER.exec(value);
  const sign = match?.[1] ?? "";
  const digits = match?.[2] ?? "";
  if (!digits) return null;
  const amount = Number(digits);
  const size = sign === "+" ? EMAIL_LEGACY_FONT_SIZE.relativeBase + amount
    : sign === "-" ? EMAIL_LEGACY_FONT_SIZE.relativeBase - amount
    : amount;
  return size >= EMAIL_LEGACY_FONT_SIZE.min && size <= EMAIL_LEGACY_FONT_SIZE.max ? String(size) : null;
}

/**
 * The minimum width that keeps a small image at its declared size, taken from
 * its sanitized inline CSS width when present and otherwise from its sanitized
 * `width` attribute. Only plain pixel widths within
 * `EMAIL_IMAGE_LIMITS.maxPreservedImageWidthPx` qualify; anything else is left
 * to the frame's fallback scaling.
 */
export function preservedImageMinWidth(cssWidth: string | null, attributeWidth: string | null): string | null {
  const declared = declaredImagePixels(cssWidth, attributeWidth);
  return declared !== null && Number(declared) <= EMAIL_IMAGE_LIMITS.maxPreservedImageWidthPx ? `${declared}px` : null;
}

/**
 * The `width / height` ratio of an image's declared pixel box, used so that an
 * image the frame's `max-width: 100%` fallback shrinks keeps its proportions
 * instead of keeping its declared height. Each dimension comes from its
 * sanitized inline CSS value when present and otherwise from its sanitized
 * attribute, as for `preservedImageMinWidth`. Null unless both are positive
 * plain pixel lengths; percentage, `auto`, or missing dimensions already
 * scale with the width.
 */
export function declaredImageAspectRatio(
  cssWidth: string | null,
  attributeWidth: string | null,
  cssHeight: string | null,
  attributeHeight: string | null,
): string | null {
  const width = declaredImagePixels(cssWidth, attributeWidth);
  const height = declaredImagePixels(cssHeight, attributeHeight);
  return width !== null && height !== null ? `${width} / ${height}` : null;
}

/** A positive plain pixel length (unitless number), or null. CSS wins over the attribute. */
function declaredImagePixels(css: string | null, attribute: string | null): string | null {
  const declared = css?.trim().toLowerCase() || attribute?.trim() || "";
  const match = /^(\d+(?:\.\d+)?)(px)?$/.exec(declared);
  if (!match || (css?.trim() && !match[2])) return null;
  const pixels = match[1] ?? "";
  return Number(pixels) > 0 ? pixels : null;
}

export function isAllowedCssProperty(property: string): boolean {
  return Object.hasOwn(validators, property.trim().toLowerCase());
}

export const safeStyles = validators;
export const safeStyleProperties = Object.keys(validators);
export const backgroundImageUrl = /^url\((?:"([^"]*)"|'([^']*)'|([^'")]*))\)$/i;
export const remoteOrCidImageSrc = /^(https?:|cid:)/i;
export const safeImageSrc = /^(https?:|cid:|data:image\/)/i;
export const blockedSrcAttr = "data-blocked-src";

const INLINE_RASTER_DATA_URI_PREFIX = /^data:image\/(avif|gif|jpeg|jpg|png|webp);base64,/i;
const BASE64_BODY = /^[a-z0-9+/]+={0,2}$/i;

/**
 * Validates and normalizes an inline raster `data:` image URI for direct
 * message rendering (`img-src data:`), enforcing the shared per-message data
 * URI budget without admitting SVG or non-base64 payloads.
 */
export function parseInlineRasterDataUri(
  value: string,
  maxBytes: number = EMAIL_IMAGE_LIMITS.maxDataUriBytesPerMessage,
): string | null {
  const trimmed = value.trim();
  const prefixMatch = trimmed.match(INLINE_RASTER_DATA_URI_PREFIX);
  if (!prefixMatch) return null;
  const rawSubtype = (prefixMatch[1] ?? "").toLowerCase();
  const subtype = rawSubtype === "jpg" ? "jpeg" : rawSubtype;
  const payload = trimmed.slice(prefixMatch[0].length).replace(/\s+/g, "");
  if (!payload || !BASE64_BODY.test(payload)) return null;
  const normalized = `data:image/${subtype};base64,${payload}`;
  if (normalized.length > maxBytes) return null;
  return normalized;
}

/** Local raster-only signature images; no SVG, external URL or executable data. */
export const embeddedRasterImageSrc = /^data:image\/(?:avif|gif|jpeg|png|webp);base64,[a-z0-9+/]+=*$/i;

/** Hosted signature sources are retained as data, never assigned to live editor src. */
export function hostedSignatureImageSrc(value: string): boolean {
  if (!/^https:\/\//i.test(value) || /\s/.test(value)) return false;
  try {
    const url = new URL(value);
    return url.protocol === "https:" && Boolean(url.hostname) && !url.username && !url.password;
  } catch { return false; }
}

/** Portable signature budgets match the native sync payload contract. */
export const SIGNATURE_LIMITS = {
  maxNameLength: 200,
  maxHtmlBytes: 180_000,
  maxTextBytes: 32_000,
  maxImageBytes: 128 * 1024,
  defaultImageWidth: 160,
} as const;

export const SIGNATURE_FONT_SIZES: Record<string, string> = { "1": "10px", "2": "13px", "3": "16px", "4": "18px", "5": "24px", "6": "32px", "7": "48px" };
