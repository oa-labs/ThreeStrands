# ThreeStrands Design Principles

## Keyboard-first interaction

ThreeStrands is a keyboard-empowered mail client. Its normal mail, context panel,
Tasks, and Calendar surfaces are reading and navigation surfaces. They must not
silently become text-entry modes or consume printable keys that are application
shortcuts.

The application has three interaction categories:

1. **Read mode** — mailbox, reader, context panel, Tasks, and Calendar. Single-letter
   commands remain active, including when focus is on read-only content.
2. **Entry mode** — compose, search, command palette, modal forms, and
   in-place edit modes such as the open note. Printable
   keys belong to the active editor and ordinary application shortcuts are
   suspended.
3. **Transient navigation** — menus, tooltips, and read-only popovers. These may
   receive focus without disabling unrelated application commands.

Use an explicit `data-shortcut-scope` or application interaction scope for a
new entry surface. Do not infer modality from a generic ARIA role. Keep the
editable-target check as a safety net.

Native keyboard behavior wins when an interactive control is focused. In
particular, Space and Enter must activate buttons and links instead of being
captured by global shortcuts. Escape dismisses only the topmost transient
surface.

## Forms and mutations

Entering text is always an explicit mode. The user starts it on purpose, it
has an explicit `compose` or `modal` shortcut scope while it lasts, and Escape
leaves it. A read surface never holds a live text field waiting for focus: do
not place text inputs, textareas, selects, date controls, or content-editable
regions where a click or stray focus would turn single-key commands into
typing.

Two patterns provide entry mode:

- **Modal forms**, the default, for creating a record and for occasional
  structured edits: adding a task, New Contact, or creating or renaming a
  contact group.
- **In-place edit modes**, for records that are read far more often than they
  are written. In read mode the record renders as text. Enter, or clicking a
  field, starts editing in place with that field focused. Where the record
  needs an explicit save, `Cmd/Ctrl+Enter` saves. Escape leaves and returns
  focus to where editing started, and asks first if leaving would discard
  unsaved changes. Do not bind `e` to start editing: in Mail it archives, and
  it is used constantly.

The current entry modes are:

- message composition, an in-place writing mode, including the optional goal
  field in the compose panel's Draft Review section;
- mail search, and the search boxes in Notes, Files, and Contacts, entered
  explicitly with `/` and exited with Escape;
- the open note in Notes, an in-place edit mode entered with Enter from
  the note list or by clicking the note, and left with Escape, which returns
  focus to the list. Today’s Daily Note panel uses the same explicit writing
  mode: Enter while it is shown or clicking the note enters the editor,
  and Escape returns focus to the Daily Note panel. Its editor is a `compose`
  shortcut scope;
- the Contacts profile, an in-place edit mode entered with Enter on the
  selected contact or by clicking a field. `Cmd/Ctrl+Enter` saves, and Escape
  leaves, asking first when there are unsaved changes. Saving applies only
  inside this mode, so `Cmd/Ctrl+Enter` still sends an open draft. In read
  mode each email address has a copy button, shown like a badge's, that
  never starts editing;
- the **Task Details** form in the Tasks side rail, entered explicitly with
  Enter from the task list or by clicking a field; changes save automatically
  on blur or commit, and Escape commits and returns focus to the task list
  (note-sourced tasks remain read-only in the rail);
- modal forms, such as New Contact and creating or renaming a contact group;
- the command palette, entered explicitly with its shortcut; and
- thread chat in the context panel, entered explicitly with `q` or `Mod+J`
  or by clicking its prompt, and exited with Escape.

Thread chat follows the search pattern rather than living as an always-present
field. In read mode it renders as a prompt button, so every single-key command
stays available. Activating it turns the prompt into a text box inside the
`modal` shortcut scope and moves focus there; Enter asks, Shift+Enter adds a
line, and Escape returns focus to where it was before, keeps unsent text, and
restores read mode. Leaving the box empty by clicking elsewhere also restores
the prompt. Nothing in the panel may take focus on its own.

Modal forms must:

- identify themselves as the `modal` shortcut scope;
- place initial focus intentionally;
- trap Tab and Shift+Tab;
- make the background inert;
- close with Escape and restore prior focus;
- preserve entered values when validation or a provider call fails; and
- provide a visible Cancel action and a clear primary action.

Single-line controls in the same form must have the same explicit vertical
height. This includes text, date, time, and number inputs as well as selects.
Use shared `box-sizing` and height rules instead of relying on native padding or
line-height, because browsers render dropdowns differently from text inputs.
Textareas and multi-line editors are exempt from the fixed-height rule.

When a field holds multiple discrete values in one text box, show committed
values as removable badges instead of a delimiter-filled text area. Keep an
input for adding another value, accept pasted lists and keyboard separators
appropriate to the value type, and commit an unfinished value on blur. Each
badge should have an accessible copy button that appears on hover or keyboard
focus and stays available on touch devices. Preserve punctuation that belongs
to a value, such as commas and semicolons in URLs.

`Cmd/Ctrl+Enter` is the standard optional shortcut for submitting a structured
form. Textareas retain ordinary Enter for new lines.

Reversible one-step actions such as starring, completing a task, or selecting a
candidate time may remain buttons on read-only surfaces. Data entry, ambiguous
AI output, destructive actions, and external writes require a review or form
boundary appropriate to their risk.

## Workspaces

Mail has one right-side context panel for the open conversation. It stacks
two groups. First, what is about the conversation: the AI brief and
suggestions, open tasks from this conversation and the selected person's other
conversations, upcoming meetings that include a participant, and an outline of
conversations with six or more messages. Then, what is about the selected
participant: files the person sent, recent emails with them, and other people
at their organization's domain (never for personal mail providers or the
user's own domains). The selected participant is the latest external sender
until the user clicks another person's name in a message header. The panel
shows no contact card and no participant picker; hovering or focusing a name
in a message header shows the contact card in the reader (the name opens the
contact, a heart toggles favorite, and a line of facts from local history
covers how much mail, since when, any regular cadence, and when the user last
wrote). The card sizes to its content so that line does not wrap, up to a
cap. The user's own addresses keep a plain address-and-copy popover. Do not
add a second always-on panel beside it; new conversation
context belongs in this panel as a section, in the group that matches its
subject.

Bulk mail adds two sections. A conversation is bulk when its newest message
from someone else carries a List-Unsubscribe option or the conversation is in
the Updates or Promotions category; nothing about who the sender is decides
it. Trust joins the conversation group, after tasks and meetings: the
receiving server's verdict from the topmost Authentication-Results header, a
Reply-To at another organization, links whose text names a different site
than they open, the sites the links open, and tracking images. Other
conversations show Trust only when one of its warnings applies. **Recent emails**
includes the sender's other conversations while the selected participant is
that sender. It reads the account's stored messages directly because contact
history leaves automated mail out. Existing mute and split status appears
above the history. The heading's **Sender actions** menu offers bulk sender
controls. **Unsubscribe** opens the existing confirmation. **Archive N
conversations in Inbox** archives every Inbox conversation from the sender
(including ones the list has not loaded) with Undo. **Mute…** opens a dialog
that mutes the address, or an organization's whole domain, in
the conversation's account, with "also archive the N already in your Inbox"
checked by default, and **New Split…** opens a dialog that matches the address
or domain. A mute is a server change that keeps happening, so it always passes
through that dialog; its notice offers Undo, and a muted sender's section says
so and offers **Unmute**. **Settings → Muted Senders** lists every mute. Sync
applies a mute only to new mail that arrives unread, marking it read and
archiving it through the ordinary mutation queue, and never to mail the user
has read or moved back to the Inbox.

Every context panel and workspace side rail shares two left edges inside
`--side-pane-inset`: an outer edge at `--context-row-inset` for section
chevrons, heading and row glyphs, forms, buttons, and top-level status notes,
and a text edge indented by `--context-glyph-column` (wide enough for a
checkbox plus its gap) that section labels, row titles, descriptions, and
"Show more" links share. Every list row is a `ContextRow`: that glyph column
(a checkbox, a type icon, or empty), then the title with the row's date at
the end of that line, then one detail line, then any trailing action. In the
conversation sidebar, **Show more emails** spans the width of the Recent
emails section and has a divider above it. A task's date slot shows its due
date as "Due …". Do not hand-build a row in a section. A section's heading
count is the number of rows it lists; "Others at" counts conversations, and
its names line covers the people.

Glyphs carry meaning: a checkbox is a control, and a file shows its kind
through `AttachmentIcon` (image, spreadsheet, presentation, document,
archive, audio, video, code, or a generic file), here and on the reader's
attachment badges. A paperclip only means "has attachments". Message rows have no glyph;
their empty column is deliberate. Do not add decorative icons for symmetry.

Hover text follows one rule: a row's title or detail line shows its full
text as a tooltip only while that line is cut off, and an icon-only control
shows its name. A tooltip may add information, such as a shortcut or the
addresses behind a list of names, but never repeats visible text. Hover is
not available to keyboard and touch users, so nothing lives only in a
tooltip.

While a new message, forward, or reopened draft fills the reader, the panel
follows the draft instead of the conversation behind it. It shows "Before you
send" checks, the selected recipient (name, role and company, the same history
facts as the contact card, and the user's notes), Availability, then that
person's tasks, upcoming meetings with any recipient, recent emails, files, and
others at their organization. The selected recipient is the first complete
address in To, Cc, then Bcc; with several, small chips pick whose history to
show, since there is no message header to click. Availability searches the
calendar only when the user presses Find Times, and chosen times go into the
draft at the caret. Nothing in this panel replaces the draft: meetings open the
Calendar sidebar beside it, and opening an email saves the draft first.

While the user replies in the open conversation, the panel stays the
conversation's panel, so the brief, suggestions, tasks, and question box remain
at hand, but its top follows the reply: "Before you send", the reply's
recipients (chips when there are several, To first), the same recipient card,
and Availability, then the brief and suggestions, expanded, below the card. The
person sections (files, recent emails, others at their organization) follow the
selected recipient rather than the conversation's latest sender. A name clicked
in a message header selects that person only when they are on the reply. When
the reply is sent or closed, the panel returns to the conversation's latest
sender.

"Before you send" checks are local, deterministic, and never block sending:
the user's own words promise an attachment ("attached", "attaching",
"enclosed") but none is attached, the subject is empty, an address the user
has never corresponded with is one or two edits from one they write to (with a
one-click fix), a new message or forward goes to someone for the first time, a
new message's recipients were written to only from another account (with a
switch), or a mostly internal message includes outsiders. A reply in the open
conversation shows the same section at the top of the conversation panel,
without the first-email note, since reply recipients come from the
conversation. The section is left out when nothing needs a look.

Every section heading follows one rule via `ContextSectionHeader`: an
uppercase label whose leading glyph slot (`--context-glyph-column`) holds a
disclosure chevron for collapsible sections or an `ICON_SIZE.md` (16px) icon
for non-collapsible panel and detail headers (**Task Details**, **File
details**, **Profile Suggestions**, **What's next**, **Event details**),
then plain tabular item counts (bordered badges are reserved for Getting
Started counts and keyboard hints) and any actions (such as Add) at the
right edge. Small header icon buttons bleed outward by
`--context-icon-button-bleed` so their glyphs end on the same right edge as
counts and row dates; expanded sections keep `--context-section-pad-end`
below their last line above any divider, while collapsed sections keep equal
padding above and below their heading. List sections collapse from the
label. Dates in the panel use one short form ("Oct 1", with the year only
outside the current year); upcoming meetings add the weekday. Rows do not
repeat what the section already establishes, such as the selected person's
address under each of their emails.

A view's side panel resizes from its left edge and hides by being dragged
past that edge: below half its narrowest width it collapses to a strip at
the window's edge, whose button, or a drag back out, shows it again. The
panel has no hide button of its own, so nothing floats over its first
section. **Toggle Side Panel** (`\`) hides and shows it, and narrowing it
past its minimum from the focused divider hides it too. One width holds
across every view; whether it is hidden is remembered per view. A narrow
window opens the panel over the view instead, with a close button and
Escape. Every view's side panel works this way: Mail's right column
(context, a draft's context, or the schedule), the panel beside a contact
or group, and the Notes, Files, Tasks, and Calendar panels. Mail's column
stays mounted while hidden, and `t`, Show Context, picking a person, and
Mod+Shift+P bring it back; in a window too narrow for it, it is the drawer, and `\`
opens and closes that. Where Contacts stacks its panel under the profile,
the panel is part of the page and doesn't hide.

Keep the panel short by construction rather than by available height: a
section without content is left out, including Tasks (added with `d`) and
Recent emails, lists show three rows before "Show more", and a section
heading collapses it, remembered per device. Do not show or hide sections
based on measured space; that makes content appear and disappear as the
window resizes.
The Calendar sidebar may open beside it so meeting suggestions and candidate
times stay visible together.

Today, Calendar, Tasks, Notes, Contacts, Files, and Agents are primary
navigation workspaces: they replace the mailbox, reader, and context panel
while leaving the application sidebar available. Represent the active
workspace with one state value (`null` for Mail, `today`, `week`, `tasks`,
`notes`, `contacts`, `files`, or `agents`), not multiple booleans that must be
synchronized manually.

Notes follows Mail's layout: the note list, the open note, and a context
rail. The list starts with Today's note, then notes recently opened or
changed on this device. A note saves after typing pauses, when focus leaves
it, when another note or view opens, and before the app exits; unsaved text
is kept on the device until then. Opening or reading a note never saves. If
the note changed on another device after typing began, saving stops and the
note turns read-only until the user keeps one version. A note two devices
changed before syncing is also read-only, under a banner that compares the
versions, until the user chooses one. `#` moves the selected note to Trash,
which sits at the bottom of the list; a trashed note is read-only, and
**Delete Permanently** asks first. A note's context rail starts with a month
calendar: choosing a day opens that day's note, a dot marks each day whose
note has text, and paging the month opens nothing. A daily note's rail then
lists that day's agenda, where Add Note records a meeting in the note. The
rail goes on to Links, checklist items, Backlinks, Unlinked links, and
linked People, with a centered **Exclude from AI** toggle anchored above a
centered italic `Created / Updated` footer (separated by one rule above the
timestamps); a title saves when its field is left, because renaming rewrites
links in other notes.

In Calendar, selecting an event opens **Event details** in the side rail on
the same shared grid: `ICON_SIZE.md` header and metadata icons in
`--context-glyph-column` so the title and details share the text edge,
**Going?** and **Reschedule** on the outer row inset, then collapsible
**Attendees**, default-expanded **Description**, and related notes and mail
below.

Opening a workspace must not steal focus or open a form. Workspace cards and
candidate choices should use buttons and semantic disclosure elements. A plus,
Edit, or Review action opens a modal and leaves the underlying workspace
read-only.

Current primary commands are:

- `0` through `7`: open Today, Mail, Calendar, Tasks, Notes, Contacts, Files,
  and Agents, in sidebar order;
- `Shift+N` in Notes: name a new note in a dialog;
- `#`: move the selected conversation to Trash in Mail, or the open note in
  Notes;
- `-` and `=`: the previous and next day in Today, Calendar, or the previous and
  next day's note in Notes;
- `d`: add a task linked to the selected conversation in Mail, a blank,
  standalone task in the Tasks view, or focus the inline quick-add field in
  Today;
- `w` in Mail: add to a note from the message being read, or the one holding
  the text selection. A dialog picks the note (an upcoming meeting's note,
  today's, a recent one, or a new one), shows what will be added (the
  selected passage as a quote, or a link to the conversation), and offers the
  message's attachments and inline images. Nothing is written until the
  dialog is submitted;
- `t`: go to today in Today, Calendar, and Notes, otherwise toggle Calendar;
- `b` or `Shift+N` in Calendar, Today, or Mail: create a new calendar event;
- `\`: hide or show the side panel (in Mail, open or close the drawer in a
  narrow window);
- `Shift+A`: show the conversation's suggestions in the context panel,
  fetching them if missing (`a` remains Reply All);
- `i`: summarize the conversation into the context panel's brief;
- `q` or `Mod+J`: ask about the conversation in the context panel's thread
  chat (`Mod+J` drafts with AI while composing);
- `Mod+Shift+P` or `F6` while composing: move focus between the draft and the
  context panel. Focus lands on the first "Before you send" fix, then Find
  Times, then the first control. Tab stays inside the panel, and `Mod+Shift+P`, the
  same key again, or Escape returns to the caret in the draft (Escape in the
  panel never closes the draft);
- `Tab` / `Shift+Tab` in Today read mode: switch between Agenda and Daily
  Note, as with split inbox views. The heading names the shown view and a
  quiet hint beside it (also a button) advertises the key. The switch never
  focuses a control; focus moves to the shown panel only when it was inside
  the hidden one. Switching to Daily Note clears any Planning Inbox selection
  so Enter enters the daily note and Escape returns to the Daily Note panel.
  While writing, Tab belongs to the editor. Other focused controls retain
  native Tab movement;
- Planning Inbox in Today read mode: `ArrowLeft` / `ArrowRight` (or `[` / `]`)
  switch filter tabs, `j` / `k` and Up/Down move selection across items,
  `Escape` clears selection, `Enter` opens or edits the selected item, `o`
  opens its linked conversation, note, or contact, `e` completes it, `s`
  schedules it in the next free half hour, `a` adds it to today's plan, `#`
  removes it from today's plan or dismisses it, and `d` focuses the inline
  quick-add field (explicit `modal` shortcut scope);
- `Cmd/Ctrl+K`: open the command palette.

The focused-pane model routes `j`/`k` and Up/Down to conversations, tasks,
notes, or Today's Planning Inbox.
In Tasks, selection stays on the task list so `e` completes, `Shift+E`
reopens, `o` opens the linked conversation when one exists, and `d` opens
the Add Task modal. The side rail shows the selected task's **Task Details**
(an embedded auto-saving form for standalone tasks, or read-only details
with **Open Note** and **Convert to Checklist** for note-sourced tasks);
`Enter` moves focus into the rail, and `Escape` commits edits and returns
focus to the task list. Opening a task from Mail or Today still uses the
**Task Details** modal. Keep these commands in the central command registry;
do not scatter competing window-level key listeners across components.

## AI actions

The context panel's brief combines the thread summary and suggestions. When
both features are enabled and both are missing, fetch them in one provider
request; otherwise request only the missing part. A saved summary that is
current for the newest message is never regenerated without an explicit
refresh. Show low confidence as a note naming what may be wrong ("Length
not stated"), never a percentage, with Edit beside it; the AI supplies the
note, and the app names what it can tell itself when there is none. Count
suggestions withheld by validation instead of reporting that nothing was
found.

Show each piece where it will appear. Get Suggestions sits where the cards
will be, not in the Brief's header, and a proactive brief on its way shows
as "Looking for suggestions…" (or "Reading the conversation…" with no brief
yet) rather than as a button the automatic run is about to replace. The
user chose the provider and pressed an AI action, so the panel does not
repeat what was shared; AI Activity in Settings keeps the record.

Say each request once. A meeting still to be arranged offers times on its
own card, so the prompt asks for no matching "send times" task and Find
Times is not offered beside it; its Remind Me opens a task review due
tomorrow instead. A meeting's quote of the email's time words is the
disclosure for its evidence, its people name the user as "you", and every
card keeps Edit and Dismiss in its ⋯ menu.

Proactive suggestions are opt-in. They run the same brief request after the
reader stays on a conversation for the mark-read delay (never less than the
minimum dwell in `src/proactiveBrief.ts`), skip mailing lists and
conversations with no one else in them, can be limited to people the user
has emailed, and try each conversation revision once per session. Verified
suggestions are saved per revision, so a restart does not pay for them again.
Proactive work only prepares proposals; it never creates, sends, or books
anything.

Every successful provider response records its token usage, and any cost the
provider reports, in the local `ai_usage` table. AI settings show today's and
the last week's totals; other providers' cost is estimated from per-model
prices the user enters, which stay on the device.

Thread chat answers from the open conversation, its open tasks, and the
selected person's open tasks. Other mail is shared only for a question where
the reader turns on Search all mail; that choice resets after each question,
and the answer lists every other conversation that was shared. Answers render
as plain text with clickable web and email links and hover- or focus-revealed
**Copy** and **Save as Note** icon actions. A chat answer's tasks and meetings
join Suggested and follow the same review boundary, and a drafted reply opens
in the composer for review rather than being sent.

Meeting suggestions, invitation **Suggest a different time**, compose
**Availability**, and chat answers about availability share one in-memory
scheduling session per conversation, computed locally from the user's
calendar without AI. An exact time is checked for conflicts as soon as the
card appears, naming the events it overlaps; a range, or a meeting with no
usable time, offers open working-hour slots (as specific times or flexible
windows, aligned in columns, advancing to the next range when **Show More**
runs out) spread across the range and marking back-to-back or low-buffer
slots as **Tight**; the main button counts the chosen times, and the meeting
length can be changed beside the range. A missing meeting timezone defaults to the
user's and is labelled. Candidate times are toggle buttons reached with Tab and
chosen with Space or Enter, never with letter or number keys, which stay
application shortcuts. Every outcome crosses a review boundary: Add to Calendar
opens the event dialog prefilled, replies open in the composer, and More Times
opens the Calendar sidebar on the meeting's day at its duration. The chat model
never states availability; it can only ask the app to show open times for a
range.

AI output is a proposal, never a mutation. Proposal cards remain read-only.
Editing a proposal opens a review dialog. Accepting an AI task opens a task
review dialog and creates the task only after the user submits it. Meeting and
future calendar writes follow the same review boundary.

Evidence remains visible during review. Failure must preserve the proposal and
the user's edits. AI analysis itself must not focus an editor or weaken global
keyboard navigation.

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

Text is sized by role, not by pixel value. `src/styles/tokens.css` defines nine size
steps (`--type-*`), all scaled by the reader's text-size preference, and a set
of roles (`--text-*`) built from them. Components use only the roles:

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
  workspace id, so a new workspace does not type-check until it is listed. Give descriptions, metadata,
  and controls their own roles; check that broad paragraph rules do not override
  these roles. Cover missing defaults and cascade conflicts in typography tests,
  as well as invalid token values.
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

The composer sits in the reader, so it uses `--pane-inset` rather than the
dialog inset. Text inputs, selects, and search fields take their height from
`--control-h`, `--control-h-sm`, or `--control-h-xs`, the same heights as
buttons, so a field and the button beside it line up.

Controls in one row share a midline. Small buttons (`--control-h-sm`) and
icon buttons (`--control-h`) differ in height by design, so a row that mixes
them must center its items instead of top-aligning them. Name a row of
buttons `…-actions` and give it `align-items: center` alongside
`display: flex`; do not fix an offset with margins on one button.

Every padding, margin, and gap uses a scale step or a role; relative units
(em, %, vw, vh) are allowed where spacing should follow the content or the
window. `src/styleTokens.test.ts` fails on any raw length, on a list gutter
and row inset that no longer add up to the pane inset, on a custom
property the stylesheet reads but never defines, and on a flex `…-actions`
row that does not set `align-items`.

## Icons, elevation, and state

Icons take their size from `ICON_SIZE` in `src/iconSizes.ts`, chosen by the
icon's container: `xs` (12) inline with meta text, `sm` (14) in small
buttons, `md` (16) in standard buttons and fields, `lg` (18) in icon buttons
and the app rail, `display` (28) for empty states. An icon-only button pairs
its size with its glyph: `.btn-icon` holds an `lg` icon, and the compact
`.btn-icon-sm` holds an `sm` icon.

Shadows come from one token per kind of surface: `--shadow-control`,
`--shadow-raised`, `--shadow-popover` (menus, tooltips, suggestion lists),
`--shadow-floating` (toasts, notices, save bars, drag previews, event cards),
`--shadow-dialog`, and `--shadow-drawer`. Focus uses `--focus-ring`;
selection rings (`0 0 0 …`) and inset edges stay literal.

State opacity uses `--opacity-disabled`, `--opacity-dimmed`, and
`--opacity-dragging`; transitions use `--duration-fast`, `--duration-base`,
and `--duration-slow`.

Colors come from theme tokens. Text on an accent fill uses
`--accent-contrast`, because some accents are light enough to need dark text.
A primary button is the one solid fill: `--primary` with `--primary-text`,
at least 4.5:1 in every theme and accent, never the raw accent, whose lighter
dark-mode shades cannot carry white text.
Marks on a user-chosen account or calendar color, or on a dark overlay, use
`--on-color`. Tints toward white or black are written as `color-mix()` with
the `white` or `black` keyword.

`src/styleTokens.test.ts` enforces these rules.

## Component sizes

Dialogs take their width from `--dialog-w-sm` (440), `-md` (560, the
default), `-lg` (640), `-xl` (720: composer, reply assist, shortcut help),
`-full` (940: Settings), or `-event` (1024: the event editor), written as
`min(var(--dialog-w-…), calc(100vw - var(--dialog-edge)))`. Cards and pickers
that float beside their trigger use `--popover-w`.

Repeated small parts share one size each: `--badge-size` for count and status
badges, `--dot-size`, `--check-size`, and `--swatch-size`. Icon tiles and
icon-only buttons use `--control-h`. Corners use `--radius-*`, layers
`--z-*`, and entrance animations `--duration-*` with `--ease-emphasized`.
One-off intrinsic dimensions, such as the calendar's time gutter, stay
literal.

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

When changing shortcut behavior, retain the existing command-registry collision
tests and add integration coverage through the same path a user invokes.
