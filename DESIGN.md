# ThreeStrands Design Standards

These standards govern interaction, layout, copy, and visual tokens across
ThreeStrands. Feature behavior lives in code and `docs/`; this document defines
the cross-cutting rules new UI must follow.

## Shared components and primitives

Reuse existing primitives instead of hand-building layouts, controls, or tokens:

| Need | Canonical primitive / class | Enforcing test |
|---|---|---|
| Side-panel section heading | `ContextSectionHeader` (`src/ContextSections.tsx`) | `src/workspaceHeaders.test.ts` |
| Side-panel list row | `ContextRow` (`src/ContextSections.tsx`) | `src/workspaceHeaders.test.ts` |
| Resizable workspace side rail | `WorkspaceContextRail` (`src/WorkspaceContextRail.tsx`) | `src/WorkspaceContextRail.test.tsx` |
| Modal dialog | `Modal` (`src/AppChrome.tsx`) | Component accessibility tests |
| In-pane confirmation | `InlineConfirm` (`src/InlineConfirm.tsx`) | Component tests |
| Icon tooltip | `HoverTooltip` (`src/AppChrome.tsx`) | Component tests |
| File / attachment type icon | `AttachmentIcon` (`src/AttachmentIcon.tsx`) | `src/styleTokens.test.ts` |
| Icon sizes | `ICON_SIZE` (`src/iconSizes.ts`) | `src/styleTokens.test.ts` |
| Platform shortcut labels | `formatShortcut` (`src/shortcutLabels.ts`) | `src/commands.test.ts` |
| Type, spacing, color, and size tokens | `src/styles/tokens.css` | `src/styleTokens.test.ts`, `src/typography.test.ts` |

## Keyboard-first interaction

ThreeStrands is a keyboard-empowered workspace. Normal browsing surfaces are
reading and navigation surfaces: they must not silently become text-entry modes
or consume printable keys that are application shortcuts.

The application has three interaction categories:

1. **Read mode** — primary workspaces, readers, and context panels.
   Single-letter commands remain active, including when focus is on read-only
   content.
2. **Entry mode** — compose, search, command palette, modal forms, thread chat
   input, and explicit in-place edit modes. Printable keys belong to the active
   editor and ordinary application shortcuts are suspended.
3. **Transient navigation** — menus, tooltips, and read-only popovers. These may
   receive focus without disabling unrelated application commands.

Keyboard rules:

- Use an explicit `data-shortcut-scope` or application interaction scope for
  every new entry surface. Do not infer modality from a generic ARIA role. Keep
  the editable-target check as a safety net.
- Keep global and workspace commands in the central command registry; do not
  scatter competing window-level key listeners across components.
- Route `j`/`k` and ArrowUp/ArrowDown through the focused-pane model for
  vertical list navigation.
- Native keyboard behavior wins when an interactive control is focused: Space
  and Enter activate focused buttons and links instead of triggering global
  shortcuts.
- Escape dismisses only the topmost transient surface or active entry mode and
  restores prior focus.
- Do not bind `e` to start editing: in Mail it archives, and it is used
  constantly.

## Forms and mutations

### Entry patterns

Entering text is an explicit mode. The user starts it on purpose, it carries an
explicit `compose` or `modal` shortcut scope while active, and Escape leaves it.

- **Modal forms (default)**: Use for creating records and occasional structured
  edits.
- **In-place edit modes**: Use for records read far more often than written
  (such as notes and contact profiles). In read mode, render as text; `Enter` or
  clicking a field starts editing with that field focused. Where explicit save
  applies, `Cmd/Ctrl+Enter` saves; `Escape` leaves, confirms before discarding
  unsaved edits, and restores focus.
- **Prompt-to-input pattern**: For persistent quick-entry affordances on a read
  surface (such as thread chat or search), render a button or explicit shortcut
  trigger in read mode so single-letter commands stay active; turn it into a
  scoped input only once activated, and return to read mode on `Escape`.
- **Bounded exception — embedded auto-saving rail form**: Do not place live
  text inputs, textareas, selects, date controls, or content-editable regions on
  a read surface where stray focus would swallow single-key shortcuts. The Tasks
  side rail's embedded **Task Details** form is an intentional exception:
  selection remains on the task list in read mode until `Enter` or clicking into
  the rail, edits save automatically, and `Escape` commits and returns focus to
  the list (note-sourced tasks stay read-only). Do not copy always-live inputs
  onto other read surfaces without an explicit design decision.

### Modal and control standards

Modal forms (`Modal` in `src/AppChrome.tsx`) must:

- identify themselves as the `modal` shortcut scope;
- place initial focus intentionally;
- trap Tab and Shift+Tab;
- make the background inert;
- close with Escape and restore prior focus;
- preserve entered values when validation or a provider call fails; and
- provide a visible Cancel action and a clear primary action.

Form control rules:

- Single-line controls in the same form must share one explicit vertical height
  (`--control-h`, `--control-h-sm`, or `--control-h-xs`) via shared `box-sizing`
  and height rules, including text, date, time, number inputs, and selects.
  Textareas and multi-line editors are exempt.
- When a field holds multiple discrete values in one input, show committed
  values as removable badges rather than a delimiter-filled textarea. Accept
  pasted lists and appropriate keyboard separators, commit unfinished values on
  blur, preserve punctuation belonging to a value (such as commas/semicolons in
  URLs), and give each badge an accessible copy button revealed on hover or
  focus (always available on touch).
- `Cmd/Ctrl+Enter` is the standard optional shortcut for submitting a structured
  form. Textareas retain ordinary Enter for new lines.

### Actions, buttons, and confirmation boundaries

Use the shared button classes in `src/styles/controls.css`:

- `.btn` — standard secondary action (default border and surface).
- `.btn-primary` — the one solid primary fill per surface or action group
  (`--primary` / `--primary-text`); never use raw `--accent` as a button fill.
- `.btn-danger` — outlined destructive action; `.btn-danger-strong` — filled
  destructive confirmation button.
- `.btn-ghost` — quiet toolbar or secondary chrome button; `.btn-link` — inline
  text action.
- `.btn-sm` — compact button (`--control-h-sm`); `.btn-icon` (`ICON_SIZE.lg`)
  and `.btn-icon-sm` (`ICON_SIZE.sm`) — icon-only buttons.

Match friction to risk:

- Reversible one-step actions (starring, completing a task, toggling a candidate
  time) may remain direct buttons on read surfaces.
- Data entry, ambiguous AI output, destructive actions, persistent server-side
  rules, and external writes require a review or confirmation boundary.
- Use `InlineConfirm` (`src/InlineConfirm.tsx`, with `focusCancel` when
  confirmation must not trigger on accidental Enter/Space and `stacked` in
  narrow panes) for scoped in-pane confirmations, or `Modal` when the user must
  choose options. Never use `window.confirm` or `window.alert`.

## Workspaces

### Navigation and shell

- Primary workspaces (`Today`, `Mail`, `Calendar`, `Tasks`, `Notes`, `Contacts`,
  `Files`, `Agents`) replace the main workspace area while leaving the app rail
  available. Represent the active workspace with one state value rather than
  synchronized booleans.
- Opening a workspace must not steal focus or open a form. Workspace cards and
  choices use semantic buttons and disclosure elements.
- Each view has at most one right-side context panel; do not add a second
  always-on panel beside it. New contextual information belongs inside that
  panel as a section in the appropriate group.

### Side panels and shared rail geometry

Every view's side panel uses `WorkspaceContextRail` (or Mail's equivalent
context column):

- Resizes from its left edge and collapses to an edge strip when dragged past
  its minimum; `\` (**Toggle Side Panel**) hides and shows it.
- Shares one width across every view and remembers hidden state per view.
- Has no floating hide button over its first section in wide layouts; in narrow
  windows it opens as an overlay drawer with a close button and Escape.
- Keeps itself short by construction rather than measured viewport height: omit
  empty sections, cap list previews before "Show more", and remember section
  collapse state per device. Never show or hide sections based on measured
  space.

Every context panel and workspace side rail shares two left edges inside
`--side-pane-inset` (16px):

1. **Outer edge (`--context-row-inset`, 4px -> 20px total)** — section
   chevrons, heading and row glyphs, forms, full-width buttons, and top-level
   `.context-status` notes.
2. **Text edge (`--context-row-inset + --context-glyph-column`, +22px -> 42px
   total)** — section labels, row titles, descriptions, metadata text beside
   glyphs, and "Show more" links.

### Section headings, rows, and tooltips

- **Headings (`ContextSectionHeader`)**: Uppercase label whose leading
  `--context-glyph-column` holds a disclosure chevron for collapsible sections
  or an `ICON_SIZE.md` (16px) icon for non-collapsible panel and detail headers
  (such as **Task Details**, **File details**, **Profile Suggestions**,
  **What's next**, **Event details**). Item counts render as plain tabular text
  (bordered badges are reserved for Getting Started counts and keyboard hints),
  with actions at the right edge.
- **Right-edge and vertical rhythm**: Small header icon buttons (`.btn-icon-sm`)
  bleed outward by `--context-icon-button-bleed` so their glyphs end on the same
  right edge as counts and row dates. Expanded sections keep
  `--context-section-pad-end` below their last line above any divider; collapsed
  sections keep equal padding above and below their heading.
- **List rows (`ContextRow`)**: Use `ContextRow` for every side-panel list row:
  leading glyph column, title with trailing date on the same line, optional
  detail line, and optional trailing action. Do not hand-build rows.
- **Dates and conciseness**: Panel dates use one short form ("Oct 1", adding the
  year only outside the current year; upcoming meetings add the weekday). Rows
  do not repeat context the section heading already establishes.
- **Meaningful glyphs only**: A checkbox is a control; files show their type via
  `AttachmentIcon`; a paperclip only means "has attachments". Message rows
  intentionally leave the glyph column empty — do not add decorative row icons
  for symmetry.
- **Tooltips**: Show a row title or detail line's full text as a tooltip only
  while that line is truncated, and give icon-only controls their name. Tooltips
  may add a shortcut or underlying addresses, but never repeat visible text.
  Nothing may live only in a tooltip, since hover is unavailable to keyboard and
  touch users.

### Status, error, and empty states

- Quiet inline status or empty-rail copy uses `.context-status` (inset by
  `--context-row-inset` at rail top level, or aligned to `--context-glyph-column`
  inside a section body).
- Validation and operation errors use `.form-error` with `role="alert"` and
  preserve user input.
- Full-pane empty states pair concise copy with an `ICON_SIZE.display` (28px)
  icon.
- Bottom-anchored rail footers and controls (such as a centered toggle above a
  centered italic timestamp footer) use symmetric `--context-row-inset` inline
  padding and a single top rule above the metadata footer.

### Loading and refreshing

- **Reloading is not emptying.** When a surface reloads (paging dates, changing
  a search or filter, Refresh, or a background change), keep its content in place
  until the replacement arrives. A loading message stands in for content only
  when there is nothing to show yet.
- **Old content must not pass as current.** While it answers an earlier question,
  disable any action that would be wrong to take on it, such as picking last
  week's suggested time, and say that it is loading. A search result still names
  exactly what it picks, so it stays enabled.
- **A different record is the exception.** Never show one conversation's,
  person's, or event's details under another's name. Clear them, and delay the
  loading message so a fast load does not flash it.
- **Status must not move content.** Reuse an existing line or overlay the message
  rather than inserting a row above the content.
- **Empty states wait for the answer.** Do not say there are no results while a
  request is pending.
- **Test it.** Check that the content is still there while the second request is
  pending.

## AI actions

- **Proposals, never mutations**: AI output is a proposal, never a direct
  mutation. Proposal cards stay read-only; accepting or editing opens a review
  dialog with supporting evidence visible, and writes happen only on explicit
  submission. Failure must preserve the proposal and the user's edits.
- **Proactive work is opt-in and non-disruptive**: Proactive work only prepares
  proposals; it never creates, sends, or books anything, never steals focus, and
  never weakens global keyboard navigation.
- **Honest uncertainty and local facts**: Show low confidence as a plain-language
  note naming what may be wrong ("Length not stated"), never a percentage.
  Report items withheld by validation rather than claiming nothing was found.
  Never let an LLM invent or assert calendar availability — compute open slots
  and conflicts locally from the user's calendar.
- **Place controls where results appear**: Put triggers and in-progress status
  where cards will appear rather than in unrelated headers. Keep secondary
  answer or card actions (Edit, Dismiss, Copy, Save as Note) quiet in `⋯` menus
  or hover/focus-revealed icon buttons (always visible on touch).
- **Safe scheduling interactions**: Candidate times are toggle buttons reached
  with Tab and chosen with Space or Enter — never letter or number keys, which
  remain application shortcuts. Clearly mark conflicts or tight buffers, and
  cross a review boundary before creating events or inserting times into drafts.

## Text capitalization

Follow macOS convention: title-style for anything a user picks as a discrete
control, sentence-style for anything read as a phrase.

- **Title-style** (capitalize each major word) for button text, menu items,
  dialog and modal titles, section headings, and form field labels —
  including the `aria-label` that stands in for a field or icon-only
  button's visible label. Do not capitalize articles, conjunctions, or short
  prepositions (a, an, and, as, at, but, by, for, in, of, on, or, the, to)
  unless one is the first or last word of the label. Hyphenated compounds
  capitalize both halves ("Signed-In Devices").
- **Sentence-style** (capitalize only the first word and proper nouns) for
  the native `title` attribute (tooltip), inline help text, placeholders,
  and status or error messages.

A single control's tooltip and its label may differ in case even though
they share nearby text, because they serve different roles: the label names
the control, the tooltip describes what it does. Dynamic content (email
subjects, contact names, user-entered text) is exempt — this convention
governs application chrome, not sender or user data.

## Shortcut notation

Show a key binding in the reader's own platform notation, formatted by
`src/shortcutLabels.ts` from the registry form (`"Mod+Shift+l"`), never
typed out by hand. On a Mac that is the macOS menu form: glyphs in the order
⌃⌥⇧⌘ with no separators (⇧⌘L). On Windows and Linux it is text joined by
`+` (Ctrl+Shift+L). A letter is capitalized after a modifier and left as
typed when pressed alone, because `l` and Shift+L are different bindings.
Sequences read as steps: "g then i". Help, tooltips, accessible names, and
composer hints all use this one form. The marketing site, whose readers may
be on any platform, keeps its cross-platform form (⌘/Ctrl + Shift + l).

## Typography

Text is sized by role, not by pixel value. `src/styles/tokens.css` defines nine
size steps (`--type-*`), all scaled by the reader's text-size preference, and a
set of roles (`--text-*`) built from them. Components use only the roles:

| Role | Use |
|---|---|
| `--text-page-title` | The one title per workspace: Today, Mail, Calendar, Tasks, Notes, Contacts, Files, Agents, Settings |
| `--text-pane-title` | Reader subject, dialog and composer titles, calendar sidebar |
| `--text-card-title` | A heading inside a pane: an event, a person, a calendar group |
| `--text-reading` | Message and compose bodies |
| `--text-body` | Default UI text, list item titles, form values |
| `--text-secondary` | Snippets, descriptions, hints |
| `--text-control` | Buttons, segments, inline selects |
| `--text-meta` | Timestamps, counts, detail lines |
| `--text-label` | Uppercase section and field labels |
| `--text-micro` | Badges, key hints, dense calendar blocks; never prose |
| `--text-display`, `--text-glyph`, `--text-root` | The contact profile name, a character drawn as an icon, the shell default |

- Weights come from `--weight-regular`, `--weight-medium`, `--weight-semibold`,
  and `--weight-bold` (400–700). Readers can pick any installed font, so avoid
  in-between weights that most fonts round away.
- Line heights come from `--leading-*`, letter spacing from `--tracking-*`, and
  monospace text from `--font-mono`.
- Headings default by level: `h1` page title, `h2` pane title, `h3` card title,
  `h4` body, all semibold.
- Uppercase text exists only in two recipes: section labels (semibold) and
  field labels (regular, because they wrap inputs). Add a selector to the
  matching recipe, or use `.eyebrow`, instead of uppercasing text elsewhere.
- Give each UI surface a `--text-body` default so new unstyled text inherits
  UI sizing rather than the larger shell size. Every primary workspace sets
  it on its root element, and the typography test lists those roots by
  workspace id, so a new workspace does not type-check until it is listed. Give
  descriptions, metadata, and controls their own roles; check that broad
  paragraph rules do not override these roles.
- Reuse `.settings-subsection` for account-card panels and `.settings-hint`
  for their descriptions.
- Do not set type in inline component styles.

`src/typography.test.ts` enforces these rules.

## Spacing

Spacing sits on a 4px grid: `--space-1` (4px) through `--space-16` (64px),
with half steps `--space-0-5`, `--space-1-5`, and `--space-2-5` (2, 6, 10px)
for tight controls. Layout roles build on the scale:

| Role | Use |
|---|---|
| `--pane-header-padding` | Every workspace, reader, and side-pane header |
| `--pane-inset` | Horizontal inset of a workspace pane |
| `--side-pane-inset` | Horizontal inset of a narrow side pane: context panel, goals, calendar side |
| `--context-row-inset` | Inner horizontal inset of context panel headers, rows, forms, and actions (with `--side-pane-inset`, forms the shared outer rail edge) |
| `--context-glyph-column` | Leading glyph column width in context panels (checkbox plus gap), setting the shared text edge for headings, rows, and descriptions |
| `--context-section-pad-end` | Room below the last line of an expanded context panel section above its divider |
| `--context-icon-button-bleed` | Outward offset of compact right-edge icon buttons so their glyphs align with counts and row dates |
| `--pane-end-padding` | Room below the last item in a scrolling pane |
| `--dialog-inset` | Horizontal inset of a dialog's header, body, and footer |
| `--list-gutter` | Side padding of a scrolling list, so row highlights have room |
| `--list-row-inset` | Horizontal padding inside a list row; with the gutter, it equals `--pane-inset` so row text lines up with the pane title |
| `--settings-label-gap` | Between a settings label and its field; detail lines indent by the label width plus this gap |

- The composer sits in the reader, so it uses `--pane-inset` rather than
  `--dialog-inset`.
- Controls in one row share a midline. Small buttons (`--control-h-sm`) and
  icon buttons (`--control-h`) differ in height by design, so a row that mixes
  them must center its items instead of top-aligning them. Name a row of
  buttons `…-actions` and give it `align-items: center` alongside
  `display: flex`; do not fix an offset with margins on one button.
- Every padding, margin, and gap uses a scale step or a role; relative units
  (`em`, `%`, `vw`, `vh`) are allowed where spacing follows content or viewport.

`src/styleTokens.test.ts` enforces these rules.

## Icons, elevation, and state

- Icons take their size from `ICON_SIZE` in `src/iconSizes.ts`, passed directly
  as `ICON_SIZE.<role>` or `ICON_SIZE[role]`: `xs` (12) inline with meta text,
  `sm` (14) in small buttons, `md` (16) in standard buttons, fields, and
  non-collapsible panel headers, `lg` (18) in icon buttons and the app rail,
  `display` (28) for empty states. Pair icon-only buttons with their glyph:
  `.btn-icon` holds `lg`, `.btn-icon-sm` holds `sm`.
- Shadows come from one token per kind of surface: `--shadow-control`,
  `--shadow-raised`, `--shadow-popover` (menus, tooltips, suggestion lists),
  `--shadow-floating` (toasts, notices, save bars, drag previews, event cards),
  `--shadow-dialog`, and `--shadow-drawer`. Focus uses `--focus-ring`;
  selection rings (`0 0 0 …`) and inset edges stay literal.
- State opacity uses `--opacity-disabled`, `--opacity-dimmed`, and
  `--opacity-dragging`; transitions use `--duration-fast`, `--duration-base`,
  and `--duration-slow`.
- Colors come from theme tokens. Text on an accent fill uses `--accent-contrast`
  (some accents need dark text). Primary buttons use `--primary` with
  `--primary-text` (at least 4.5:1 in every theme and accent), never raw
  `--accent`. Marks on user-chosen account/calendar colors or dark overlays use
  `--on-color`. Tints toward white or black use `color-mix()` with `white` or
  `black`.

`src/styleTokens.test.ts` enforces these rules.

## Component sizes

- Dialogs take their width from `--dialog-w-sm` (440), `-md` (560, default),
  `-lg` (640), `-xl` (720: composer, reply assist, shortcut help), `-full`
  (940: Settings), or `-event` (1024: event editor), written as
  `min(var(--dialog-w-…), calc(100vw - var(--dialog-edge)))`. Floating cards and
  pickers beside their trigger use `--popover-w`.
- Repeated small parts share one size each: `--badge-size`, `--dot-size`,
  `--check-size`, and `--swatch-size`. Icon tiles and icon-only buttons use
  `--control-h`. Corners use `--radius-*`, layers `--z-*`, and entrance
  animations `--duration-*` with `--ease-emphasized`. One-off intrinsic
  dimensions (such as the calendar time gutter) stay literal.

## Accessibility and testing

ARIA semantics do not define shortcut behavior by themselves. A read-only
popover may use dialog-like semantics without becoming an application modal;
shortcut scope must still be explicit.

Every new form or workspace interaction needs automated coverage for:

- initial focus and focus restoration;
- Tab containment and Escape ordering;
- background inertness;
- preservation of native button activation;
- suspension of letter shortcuts only during entry mode;
- absence of editable controls in read-only workspaces; and
- no persistent mutation before explicit submission.

### Before finishing a UI change

Run and keep green:

- `src/styleTokens.test.ts` — spacing/color/shadow tokens, `ICON_SIZE` roles,
  `AttachmentIcon` boundary, and `-actions` alignment;
- `src/typography.test.ts` — type roles, workspace `--text-body` defaults, and
  uppercase recipes;
- `src/workspaceHeaders.test.ts` — shared header and side-rail alignment
  contracts; and
- `src/commands.test.ts` — command-registry shortcut collisions and title-style
  command labels (plus integration coverage through the same path a user
  invokes when shortcut behavior changes).
