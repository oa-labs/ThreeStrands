# Email rendering policy

ThreeStrands treats every message body as untrusted HTML. `SafeMessage` sanitizes structure and capabilities, resolves remote images through the native proxy, then renders the result in a sandboxed iframe with a restrictive CSP. Links are intercepted and opened by the native external-link command.

## Rules for rendering changes

- Preserve safe sender-authored layout, including empty, whitespace-only, and
  visually redundant markup. Keep iframe fallback CSS low-specificity so
  sender styles and HTML presentational attributes such as table cell spacing
  take precedence.
- Express compatibility fixes as provider-neutral rendering or security
  rules. Cover each with at least two structurally different fixtures. Never
  branch on a sender, domain, brand, provider class or ID, or a captured
  template. If a provider-specific exception appears unavoidable, stop and
  document the invariant and the review it needs.
- Add CSS properties as complete safe capability families, such as typography
  or table layout. Document why the family cannot fetch resources, execute
  code, escape the iframe, or create an unsafe interaction.
- Put all numeric limits in `src/emailRenderingPolicy.ts`. Use the shared
  parser and test below, at, and above each changed limit. Keep clamping out
  of component code.
- Fold quotes only on conservative semantic evidence. Leave uncertain
  content visible and keep provider-specific selectors out of quote detection.
- Keep remote image and background URLs behind the existing native proxy
  and blocked-source flow. Do not admit CSS URLs through a new path.
- Cover rendering changes with security-negative tests and visual or
  fixture-based regression tests. For policy changes, include structurally
  distinct fixtures, numeric-boundary tests, and visual coverage at narrow
  and wide widths in light and dark themes.

## Rendering pipeline

The pipeline has deliberately separate stages: structural sanitization removes unsafe nodes and attributes while preserving harmless structure; CSS sanitization applies the shared typed policy; remote-resource gating parks image URLs until the proxy resolves them; quote folding selects only high-confidence semantic boundaries; isolated rendering applies the iframe CSP and document-height containment. A stage may enforce its boundary, but does not perform visual cleanup belonging to another stage.

The renderer is sender-fidelity-first inside that boundary. Safe layout is preserved; the sanitizer does not delete empty elements or rewrite table structure merely to impose ThreeStrands spacing. Legacy layout wrappers such as `<center>` and `<section>` are kept for the same reason: they carry no capability, and templates often center their outermost table with `<center>` alone. Fallback CSS is deliberately low-specificity so inline sender CSS and HTML presentational attributes win.

The fallback percentage image width cap does not apply to images with an HTML height but no HTML width. Those images derive their width from their natural aspect ratio; a percentage cap inside an auto-layout table can squeeze that width independently of the fixed height. This exception uses a zero-specificity selector so sender-authored width caps still win. It changes only intrinsic box sizing and adds no resource, script, navigation, or iframe capabilities; image sources still pass through the existing proxy and blocked-source flow.

All inline declarations, embedded stylesheet declarations, HTML dimensions, and reader-side rendering budgets live in `src/emailRenderingPolicy.ts`. The policy accepts bounded, finite presentation values and rejects values outside the shared limits rather than rewriting them: `EMAIL_CSS_LIMITS` caps absolute lengths at 4096px (with `pt`, `pc`, `in`, `cm`, and `mm` normalized via `ABSOLUTE_UNIT_PX`), relative lengths at 64em/rem, percentages at 100%, font sizes at 256px/16em/rem/1600%, line-height percentages at 1600%, unitless line-height and flex factors at 16, gradient angles at 360deg, opacity at 1, and the isolated frame at 50,000px. `EMAIL_IMAGE_LIMITS` bounds concurrent/total remote image fetches, 20 MiB inline raster `data:image/*` payloads (`parseInlineRasterDataUri`, excluding SVG), preserved image widths (`maxPreservedImageWidthPx: 128`, `preservedImageMinWidth`, `declaredImageAspectRatio`), and attachment thumbnail sizes; `EMAIL_LEGACY_FONT_SIZE` maps legacy `<font size>` 1–7 and `sanitizeHtmlDimension` / `sanitizeHtmlCellPadding` bound HTML presentational attributes. External resources, scripts, forms, generated content, animations, `position: fixed`/`sticky` viewport overlays, and unproxied `url(...)` values remain forbidden.

The allowlisted CSS capability families are typography (including `letter-spacing`), box model, table layout, flex layout, flow, list markers (`list-style`, `list-style-type`, `list-style-position`, `list-style-image: none`), background layout and bounded generated gradients (`background-position`, `background-size`, `background-repeat`, `background-origin`, `background-clip`, linear/radial/repeating gradients), positioning (`position: static | relative | absolute` with `top`/`right`/`bottom`/`left`), visibility, and cosmetic effects (including `mix-blend-mode`). They are admitted as complete safe families so a button or table does not become a partial layout. Embedded stylesheets are parsed with PostCSS and a selector parser. Retained selectors are scoped under `[data-email-root]`; `html`, `body`, and `:root` are rewritten to that root. Safe responsive media queries may use `screen`/`all`, bounded width features, orientation, and the reader-selected color scheme. Unsupported at-rules are removed.

Quoted-history folding is independent of provider markup and lives in `src/quotedHistory.ts` (mirrored for native plain-text excerpts in `crates/mail-text/src/quoted_history.rs`, sharing `EMAIL_QUOTE_FOLDING_LIMITS`; native plain-text quote removal likewise requires structural quote evidence and preserves reply text above the quote boundary). It runs on the already sanitized (and linkified) HTML, which it first flattens into reader-visible lines: block elements and `<br>` start lines, inline elements such as links and bold labels do not, and source-formatting whitespace is ignored. Matching lines rather than individual text nodes is what lets an attribution like `On …, A. Sender <sender@example.com> wrote:` survive its address becoming a link.

Evidence and weights:

- A standalone reply separator or reply-introduction line (`Original message`, `Forwarded message`, `On … wrote:`, including one whose `wrote:` hard-wrapped onto a following line): 3.
- A From/Sent/To/Subject header cluster — consecutive non-blank lines that include `From:`, at least three distinct fields, and an address or timestamp: 2, or 3 when it is complete (four or more fields including `Sent:` or `Date:`). A horizontal rule or separator line directly above the cluster adds 1, and the fold then starts at that rule. A block wrapper that starts at the cluster and draws only an inline top border also adds 1, and the fold starts before the wrapper.
- A trailing blockquote or citation with meaningful quoted prose (nothing meaningful after it): 2. Empty, whitespace-only, hidden-only, image-only, or attribution-only regions stay visible and contribute no quote evidence.
- A trailing run of `>`-prefixed lines (at least `minQuoteRunLines`, with only blank lines between them and the end): 3. Quoted lines followed by unquoted text are an inline reply and never count.
- An attribution paired with a quoted region that follows it, or that opens it as the region's first line: +2 for each.
- Non-empty current content before the boundary: 1.

Repeated thread text is fill-in evidence, used only when the reader renders a message inside its conversation. `src/threadTextIndex.ts` indexes each message's plain text (decoded, or flattened from HTML in an inert document) as `shingleWords`-word shingles after removing quote markers, case and punctuation, and a message sees only shingles from messages before it. Shingles run across line breaks, so short and rewrapped lines still match. A line counts as repeated when matched shingles cover at least `minSeenLineCoverage` of its words; lines without words are neutral. Walking up from a boundary, the contiguous run of repeated or neutral lines:

- extends a structural fold upward when it holds at least `minCorroboratingShingles` matches — typically the sender's signature repeated above the quote;
- confirms a lone trailing blockquote or citation with the same minimum of matches inside the quoted prose itself; adjacent repeated boilerplate cannot supply that evidence.

Repetition alone never establishes quoted history, in HTML or plain text. Reports, notifications, addresses, and unsubscribe notices can repeat across a conversation while still being current content. Folding requires semantic quote evidence; a matching footer must stay intact rather than being cut midway through its layout. Repeated text followed by new text never folds, a signature the conversation has not shown before stays visible, and an extension that would leave nothing visible falls back to the structural fold. Text a message shares with no earlier message, such as a genuine quotation, gets no repeated-text evidence.

The reader can also fold a complete HTML block immediately above a confirmed quote boundary. The block must have an exact normalized text match in an earlier conversation message or at the end of a quoted reply attributed to the current sender’s email address. A block can start with blank spacing and contain inline images, and the fold moves before the block so its layout stays intact. Text from an unattributed quotation, a display name alone, or a copy followed by additional prose does not qualify. Sender IDs and classes supply no evidence. Link analysis still inspects current-message links in blocks folded by this reader-only rule.

Attributions and header clusters also require meaningful quoted prose after them; bare markers and empty quote prefixes do not fold. Hidden markup remains in the sanitized message but its text is excluded from quote detection. Repeated-text extensions may remove whole blocks, but cannot cut inside table or flex layout or introduce a partial wrapper that the original quote boundary did not split. If extending would split a layout, keep the original quote boundary and leave the repeated content visible. This also protects unfamiliar wrappers styled through sender classes without interpreting provider-specific selectors.

Folding requires `foldScoreThreshold` (four) points. When the boundary line begins one or more wrapper elements, the cut moves before the outermost wrapper so the visible copy does not end in an empty blockquote or rule. A lone trailing blockquote (3) and a mid-message header cluster without a rule or complete fields (3) stay visible. Ambiguous content remains visible and can be expanded when folded. All folding limits are in `EMAIL_QUOTE_FOLDING_LIMITS`. This is visual normalization, not a security decision: the security stages still sanitize and contain the complete message.

The reader's fold toggle stays outside the message document. After sanitization, ThreeStrands inserts one empty `span[data-quoted-history-fold]` marker where the visible part ends, in both the folded and expanded documents. The iframe stylesheet gives that span a fixed height to make room, and the parent places the toggle over it. The toggle therefore stays in the same place when the quoted part is shown and can fold it again. Sanitization drops sender data attributes, and folding removes any existing marker attribute before inserting its own, so sender markup cannot supply or move the marker.

Opaque-signed S/MIME messages render through exactly this pipeline: at ingest the signed inner MIME entity is unwrapped (under the outer message's identity headers, which win over same-named inner ones) and normalized within the same depth, part-count, and decoded-byte limits as ordinary mail, so its HTML reaches `SafeMessage`'s sandboxed iframe like any other sender HTML. Outer and inner HTML are never concatenated — the stored payload is the inner message alone — and a message whose unwrapping fails keeps its provider form (an ordinary `.p7m` attachment) rather than any partial rendering.

## Reader minimum font size

The optional minimum email font size defaults to off. The shared policy accepts
zero (off) or whole CSS-pixel values from 12 through 32. The parent adjusts
computed typography in the already sanitized, CSP-scoped iframe; it adds no
sender CSS capabilities or resource paths. The accessibility override deliberately
raises small text above author sizes, while the existing fallback CSS stays
unchanged. All baseline sizes are read before any writes so relative descendants
and larger headings keep their intended sizes. Explicit line spacing grows to
at least 1.2 times the new font size; existing generous spacing is preserved
without multiplying it by a sender-controlled tiny font size. Empty,
whitespace-only, and zero-font spacers retain their structure.
Changes and responsive resizing restore author styles before recalculation; off
restores author typography. Plain-text emails also respect the floor. Raster text
inside images cannot be enlarged independently, and sender fixed-size boxes may
wrap or overflow when text grows.

## Reader email zoom

Email zoom is a device-local reader preference, independent of interface text
size and the minimum email font size. The shared `EMAIL_ZOOM` policy accepts
whole percentages from 50 through 200, defaults to 100, and rejects invalid
values rather than clamping. The control moves in five-point increments.
The minimum font size applies before magnification, so an 18px floor at 125%
zoom displays at approximately 22.5px. Enlarging only small text may still
change sender proportions; leaving the floor off retains sender typography.

For HTML, trusted parent code applies CSS zoom to the isolated document body,
above the scoped sender root. It scales text, images, and spacing together;
changes update the existing document and recalculate frame height and quote
marker placement. Wide layouts can wrap or scroll horizontally at higher
zoom. Plain text uses the same magnification on its text blocks, keeping the quote
toggle and link destination indicator outside the zoomed content. This grants
no sender CSS capability: `zoom` remains disallowed in sender declarations,
and sandbox, CSP, link interception, image budgets, and proxy gating stay in
force. No resource, execution, navigation, or external interaction path is
added. Settings exports accept the new optional field with a 100% default
for preceding exports; automatic preference sync keeps it on this device.

## Reader text colors

`EMAIL_TEXT_COLORS` (`src/emailRenderingPolicy.ts` and `src/emailTextColors.ts`)
governs sender text colors inside the isolated message document (`sender` |
`contrast` | `app`, defaulting to `contrast`). Under `contrast`, text colors
below `minContrastRatio` (4.5) against their resolved background are adjusted for
readability while hidden-text camouflage (`hiddenTextMaxContrast: 1.2`) stays
suppressed; `app` renders text in the app theme's foreground color; `sender`
preserves sanitized sender colors. The preference is exported optionally in
settings transfer (defaulting to `contrast` for earlier bundles) and remains
device-local under automatic preference sync.
