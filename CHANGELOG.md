# Changelog

What's new in ThreeStrands, written for the people who use it. Each release's notes on GitHub and the changelog page on the website come from this file.

## Unreleased

## 0.221.2 — 2026-12-31

### Improved
- Replicated Sync now protects synced data, device heads, invitations, and membership changes with hybrid post-quantum signatures (`Ed25519` + `ML-DSA-65`) alongside hybrid `X25519` + `ML-KEM-768` key wrapping (Protocol 6). Devices upgrading from an earlier sync group leave it automatically while keeping local data and connectors, ready to create or join a new group.
- New live organization update channels now sign update files with hybrid post-quantum signatures (`Ed25519` + `ML-DSA-65`) using `TSORG2-` join codes. Existing static setup codes and legacy channel subscriptions continue to work.
- Outbound network connections now prefer hybrid post-quantum TLS key exchange (`X25519MLKEM768`) with P-384 classical fallback.

### Fixed
- A snoozed conversation no longer reappears after archiving when devices in the sync group use different Gmail thread-ID formats. Archiving now cancels the snooze across both ID formats, and snooze returns stay consistent between converted Gmail-over-IMAP accounts and plain Gmail-over-IMAP peers.

## 0.221.1 — 2026-12-30

### Fixed
- If a database error interrupts a Replicated Sync disconnect, the app keeps the connector’s local configuration and sync records so you can retry.
- If cleanup of older AI records fails, retrying the write no longer double-counts usage or adds duplicate activity entries.
- Replicated sync no longer lets you add the same shared folder or S3 bucket twice, reuses matching connectors when rejoining with a join code, and automatically removes existing duplicate entries without deleting any sync files. Rejoining also leaves your existing connector credentials untouched if the keychain can't be read and restores reused connectors when a join can't finish.
- Failed local preference saves are now logged, kept in the queue, and retried instead of being silently dropped.
- Quitting ThreeStrands now waits for pending preference saves and warns if they still cannot be saved, letting you keep the app open or quit anyway.
- IMAP account tests, mailbox mapping, and mail actions no longer hang indefinitely when the server stops responding during sign-out, and sessions now sign out cleanly when an earlier step fails.
- Setting **Provider** to **None** in **Settings → AI Features → Settings & Models** now stops **Inbox Assistants**, including scheduled runs and **Run Now**, from sending mail to the previous AI provider. If AI settings cannot be saved for background assistants, the app now shows an error and retries automatically instead of failing silently.
- Creating or editing a snippet now rejects names or bodies that exceed the sync size limit instead of letting an oversized snippet stall cross-device sync for the whole device.
- IMAP can ask you to reconnect when recovering a snoozed conversation encounters expired credentials.
- Gmail reports invalid requests immediately and still retries temporary connection failures.
- The Command Palette and menu bar now disable workspace actions—such as starring, trashing, or linking a read-only, conflicted, or trashed note—whenever they cannot run, and dispatch commands only to the active view.
- Senders with a comma in their display name now keep their sender domain and trigger Reply-To mismatch warnings in **Sender checks**.
- Choosing **Snoozed** in the folder switcher now opens Snoozed instead of Trash.
- Pressing <kbd>Escape</kbd> in the **Settings → Appearance** font picker now closes only the font picker instead of closing Settings as well.
- Saving a staged Google OAuth setup or organization join code now keeps the staged import available for retry if a database, keychain, or update-check error occurs, rolls back any partial database or keychain writes, and reports an error instead of returning success when a live organization channel cannot be verified.
- Gmail messages using legacy character encodings display and search with the correct characters. Unused MIME parts no longer prevent a message body from loading.
- Stopping team updates or deleting a team setup in **Settings → Organizations** now removes its keychain secrets before deleting the channel, and reports an error so you can retry if a secret cannot be removed.
- Deleting a profile in **Settings → App Profiles** now stops with an error when its saved credentials cannot be read or removed from the keychain, instead of deleting the profile and leaving secrets behind.
- Unsubscribe and one-click unsubscribe no longer disappear when a newsletter's unsubscribe header lists an insecure `http://` address or a malformed entry before its valid options.
- Attachments are no longer misclassified as inline images when `cid:` appears only in message text or HTML comments, and normalizing large multi-part HTML messages avoids repeated body scans.
- Aligned the contact name and avatar in the Mail side panel vertically with the reader toolbar icons and subject line while keeping stacked action buttons centered in the header band.
- Aligned **Sender checks** confirmation controls with the text edge, moved the button above its scope note with clearer spacing, and stopped showing one-off confirmation controls on ordinary unchecked emails without warnings or prior sender patterns.
- Turning off the calendar in **Settings → Connected Assistants** now hides meeting tools from connected assistants instead of listing tools that always refuse.
- Connected assistants now pass an unrecognized send state through instead of reporting it as failed.
- Notes linked to meetings, contacts, and conversations now update as soon as an edit is saved. Idle device sync checks no longer reload Notes, note backlinks, or note tasks.
- Keep mail operations responsive while drafts, attachments, or IMAP refreshes wait for local storage.
- Meeting recaps now report an error if meeting details, attendees, or your account information can't be read on this device, instead of silently summarizing with missing attendees or guessing whose action item it is.
- A locked or unavailable keychain no longer claims "No API key saved" or switches AI features to their setup prompts as if no key were configured; Settings → AI shows the key check error with a Retry action instead.
- Model price changes in Settings → AI now stay in step with daily budget checks: if saving a price fails, the app shows an error and restores the last saved price instead of silently reverting on the next launch.
- Settings → Connected Assistants no longer falls back to default permissions such as all accounts visible when saved settings cannot be loaded or a response is invalid, and shows the error without changing account exposure.
- Navigating to another folder, sidebar view, or conversation while an untouched draft is open now discards the empty draft instead of leaving it in **Drafts**, and syncs edited drafts to the server just like closing with the close button or <kbd>Escape</kbd>.
- Mobile note previews now hide YAML frontmatter and preserve single line breaks to match desktop.

## 0.221.0 — 2026-12-29

### New
- On macOS, add **Install CLI Command** in **Settings → AI Features → Connected Assistants** and a `threestrands install-cli` command to symlink `threestrands` into `~/.local/bin` without admin privileges, showing a copyable `PATH` hint when needed.
- Add an agent skill guide covering ThreeStrands workflows, safety rules, CLI commands, and MCP usage.
- Add `threestrands skill` and `threestrands skill install` (`--target agents|claude|codex|cursor` or `--dir <DIR>`) so users can print or install the embedded Agent Skill guide without a repository checkout.
- Add **Codex** MCP setup, a copyable CLI quick-start snippet after creating an access token, and **Agent Skill (SKILL.md)** install/copy controls in **Settings → AI Features → Connected Assistants**.
- See open conversation tasks and sent-mail promises in the **Open Commitments** section of a contact’s detail panel.
- Add an optional loopback-only **Streamable HTTP** MCP endpoint (`127.0.0.1:<port>/mcp`) in **Settings → AI Features → Connected Assistants** and via `threestrands daemon --http <ADDR|PORT>` so remote assistants such as Grok Bot can connect behind your own HTTPS tunnel using a revocable **Access Token** (`Authorization: Bearer <token>`).

### Improved
- From the CLI, `drafts send` and calendar writes that email attendees now automatically stage proposals in **Inbox Assistants** for review without requiring `--stage` (`--stage` remains accepted as a no-op, and `--stage=false` is refused).
- Also expose `sender-history` under `contacts sender-history` alongside `mail sender-history`.
- Refresh the `prepare_meeting` assistant prompt to use meeting context and recordings, and expand assistant startup instructions with guidance on local vs. server search, hidden data, and staging for review.
- Expand the **Connected Assistants** help guide with copy-pasteable MCP, CLI/token/daemon, and skill setup commands.
- Reorganized **Settings → Connected Assistants** into three focused pages — **Access & Permissions**, **Client Setup & Remote**, and **Tokens & Activity** — with a client setup selector, collapsed connection diagnostics, and more concise copy.
- Polished **Connected Assistants** layout and alignment to match `DESIGN.md` and the rest of Settings, including full-width bordered token/client/activity rows, compact label-left forms, small copy buttons, and consistent toggle dividers and disclosure styling.
- Help guides use shorter explanations, steps, and callouts. Each section has a compact control for copying a direct link.
- Clarify in the Connected Assistants note tools, CLI help, and Agent Skill guide that a note's title is displayed separately above the body so assistants do not duplicate it as a leading heading.
- Returning to **Notes** or reopening a recent note now restores your scroll position in long notes.
- Task cards slide briefly into place when they move between board columns.

### Fixed
- Token-authenticated and headless requests for `send_draft` and attendee-emailing calendar writes now clearly explain that interactive approval is unavailable and to pass `stageForReview: true`, instead of reporting an unreachable server access level.
- Access-level errors for token sessions now report when the token itself is the cap rather than blaming the server setting.
- `threestrands install-cli --help` now prints the dedicated `install-cli` help text instead of the top-level help.
- Prevented long MCP commands, JSON configs, and action buttons from overflowing past the right edge of the **Connected Assistants** settings panel by constraining section widths, wrapping control rows, and making code blocks scroll horizontally.
- Fixed the `Revoke` button alignment in **Tokens & Activity**, the `Add to Claude Desktop` row spacing, and the manual Claude Desktop JSON hint copy.
- Click the status circle on a task card to complete or reopen the task. Use the three-dot menu to choose a specific column.

## 0.220.7 — 2026-12-28

### Fixed
- Archiving a conversation after its snooze ends no longer causes it to reappear in the Inbox when syncing across devices.

## 0.220.5 — 2026-12-28

### Improved
- Connecting your first AI provider in **Settings → AI Features → Providers** (or adding a custom endpoint) now activates it automatically instead of leaving AI turned off.
- **Settings → Mail Accounts → Add Account** now uses the same **Work Gmail**, **Personal Gmail**, and **IMAP Account** labels as the welcome screen, with a direct **Use Personal Gmail** link when setting up Work Gmail.
- IMAP account setup now includes quick presets for **Fastmail**, **iCloud**, and **Proton Mail Bridge**, explains when server details are still needed before **Test and Save**, and notes that Outlook.com and most Microsoft 365 accounts block password IMAP sign-in.
- **Check for Updates…** and **Get Help or Report a Problem** are now available from the command palette and **Settings → Diagnostics** on all platforms, and Diagnostics now displays the installed ThreeStrands version.
- Empty states across Calendar, Today, Tasks, Goals, Files, Contacts, and Inbox Assistants now explain when an account needs to be connected instead of showing dead-end messages.
- System keyring errors now explain how to unlock or set up the credential store on macOS, Windows, and Linux.
- Encrypted settings exports now use the `.threestrands-settings` format (`settings.threestrands-settings`) instead of `.dispatch-settings`.

### Fixed
- **Settings → Diagnostics** now labels local crash reporting as **Save Local Crash Reports** to reflect that reports stay on your computer, and adds a **Copy Reports** button.
- The app no longer briefly flashes the empty inbox shell on startup before showing the welcome screen.
- **Replicated Sync** no longer refers to a nonexistent "Three Strands Account sync", and several sync and settings messages now use consistent **ThreeStrands** spelling and menu names.
- Several **Help** buttons in Settings now open the matching section of the documentation directly.

## 0.220.2 — 2026-12-27

### Fixed
- Moving to another task in **Tasks** right after opening one no longer shows the previous task's title or saves notes with it.

## 0.220.1 — 2026-12-27

### Fixed
- On Linux, `threestrands` commands now report `connection_closed` with recovery guidance when the daemon drops the connection without a clean close, instead of a raw "Connection reset by peer" error.

## 0.220.0 — 2026-12-27

### New
- Connected Assistants can now check sync status, trigger an on-demand mail sync,
  and flush pending changes across the accounts visible to them.
- Connected Assistants can now browse recent and starred notes, read and append to
  daily notes, create and update notes, and capture email excerpts into notes,
  while continuing to honor **Exclude from AI** and **Settings → Connected Assistants**.
- Connected Assistants can now read contact timelines, keep-in-touch reminders,
  sender history, and cached sender trust verdicts without making any network lookups.
- Connected Assistants can now list meeting recordings, read transcripts page by page
  (including when running headless), view AI-filtered meeting context, and save
  meeting follow-through sections with idempotency protection.
- Connected MCP assistants can now stage outbound email sends and calendar invitations for asynchronous review without requiring the desktop window to stay open.
- Review, edit, approve, or decline staged assistant proposals alongside built-in suggestions in **Inbox Assistants**, and inspect or cancel pending proposals from connected assistants.
- Run ThreeStrands headlessly without a window using `threestrands daemon` for
  unattended local MCP workflows.
- Create, list, and revoke scoped local access tokens in
  **Settings → Connected Assistants** or with `threestrands token create`,
  `list`, and `revoke`. Tokens authenticate via `THREESTRANDS_MCP_TOKEN`, are
  capped at Read Only or Read and Organize, and never bypass send or
  calendar-invitation approval.
- Drive a running ThreeStrands app or headless daemon from the command line with `status`, `accounts`, `mail`, `drafts`, `tasks`, `notes`, `calendar`, `contacts`, `meetings`, `sync`, `proposals`, and `tool` subcommands, with `--json` and `--compact` output.
- Subscribe to live account-scoped changes with `threestrands events`, streaming filtered events as newline-delimited JSON.
- Choose an **Inbox zero** backdrop for each account on this device. Click the dots in the lower-right corner or use the arrow keys to cycle through all eight animated scenes.
- Attach files from the email when adding a task: tick the files to copy onto it, including ones from earlier messages in the conversation.
- Tasks can hold their own files: attach a file from **Task Details** or the **Edit Task** dialog, and open, save, or remove it there. Tasks with files show a paperclip on their cards.

### Improved
- Tightened the **Add Task** and **Edit Task** dialog by pairing **Type** with **Goal** and **Due** with **Due Date**, keeping the header and action buttons visible while scrolling, and shortening **Description** to three rows.
- Date-only due dates now show a weekday hint and hide the timezone field, saving without a timezone; timed tasks show a compact timezone button that opens a grouped timezone menu.
- Grouped the email subject, sender, and quoted passage into a single **From the email** block at the top of the dialog, stopped pre-filling raw message text as a quote when adding a task manually, and renamed the **Task** field label to **Title** to match **Task Details**.
- Connected Assistants can now opt in to searching the mail server for older messages
  when searching threads on visible accounts, falling back gracefully to local matches
  when offline.
- Store AI model prices in the app database so background features such as **Inbox Assistants** always use your saved prices without relying on the settings screen.
- Automatically refresh listed model prices for your active provider (OpenRouter, Straitly, or a custom endpoint) once a day at startup and after syncing or importing settings, and fetch available models from custom endpoints when a URL is configured.
- Track prompt-cache read and write tokens separately so usage totals and daily budget costs reflect cached input pricing more accurately.
- Scope custom endpoint prices to each configured endpoint so two endpoints with the same model name keep separate prices.
- Show compact per-million-token prices (or **Free**) directly inside the model picker, remember your last selected models per provider, and prefill the active default **Reasoning Model** instead of leaving the field blank.
- Show an inline warning beside **Daily AI Budget (USD)** naming any active model that still needs prices, and add a **Reset to Provider Price** button when overriding a provider's listed price.
- In **Alpine Peaks**, eagles glide over the valley as wind lifts snow from the summits and smoke rises from the lodge. Watch for a shooting star at night.
- Clarified the **Google Calendar** onboarding flow with upfront sign-in guidance, a collapsible **Use Workspace Setup** section with a single primary action, consistent spacing, and Escape/focus keyboard navigation.
- CLI argument parsing and defaults are now more consistent and forgiving: unknown commands or flags exit with a helpful suggestion instead of launching the app, singular/short command aliases (`cal`, `task`, `note`, `draft`, `contact`, `meeting`, `proposal`, `event`, `account`, `tools`), `help <cmd>`, `--help <cmd>`, `ls` aliases, and bare-group defaults to `list`/`status` all work; leading `--profile`/`--profile-dir` work before `token`, `daemon`, `profiles`, and `mcp`; `-j`, `-n`, `-a`, and `-` stdin shorthands are supported; missing flag values no longer swallow the next `--flag`; and natural dates/times (`today`, `tomorrow`, `yesterday`, local datetimes, relative durations, `--yesterday`, `--duration`, and local timezone defaults) work across calendar, notes, tasks, drafts, snooze, and meetings commands.
- CLI commands for mail, drafts, tasks, notes, calendar, contacts, and meetings now print concise, scannable human-readable text by default instead of raw JSON. Use `--json` or `--compact` for structured machine output.
- CLI `list` and date-window commands now work out of the box with sensible defaults: `calendar list` and `calendar availability` default to the next 7 days in your local timezone (with `--today`, `--week`, `--days`, and `YYYY-MM-DD` bounds), `notes daily` defaults to today, `notes list --filter daily_dates` defaults to the last 30 days, and `contacts list` lists contacts without needing a search query.
- Windows named pipes for MCP are now scoped per profile when using named
  profiles or `--profile-dir`.
- On the **Inbox zero** desert landscape, breezes stir the brush and daytime flocks give way to a sky where round stars, diamonds and eight-point sparkles twinkle among faint dots and occasional shooting stars. Motion pauses when the window is inactive and stays off with Reduce Motion on.
- Polished all ten Inbox Zero backdrop illustrations with cleaner geometry, lighting, and small scene details, and kept daytime birds out of the night sky.
- Clearing the last message in your inbox now transitions smoothly into the Inbox Zero backdrop instead of playing a flying paper-plane animation.
- Split Inbox tabs blend into the **Inbox zero** landscape, with an underline marking the selected tab.
- In **Lake & Canoe**, the canoe glides between paddle strokes as light shimmers on the water. Watch for a jumping fish by day and a shooting star reflected in the lake at night.
- Watch gulls glide over the waves in **Lighthouse**, look for a whale surfacing offshore, and see the beacon sweep across the water after sunset.
- **Notes** now shows a **Conflicts** tab whenever notes have sync conflicts, displays queue progress in the conflict banner, automatically advances to the next conflicted note after resolving one, and offers **Back to Replicated Sync** in the confirmation notice when opened from **Settings → Replicated Sync** or when non-note conflicts remain.
- In **Pine Forest**, breezes ripple through the treetops and leaves flutter down in daylight and twilight. After sunset, fireflies drift through the clearing and occasionally gather beneath twinkling stars.
- In **Prairie Barn**, the windmill turns steadily while breezes ripple through the wheat and grasses beneath passing birds. Watch the far horizon for an occasional distant weather front, and after sunset look for twinkling stars as the wind calms.
- **Settings → Replicated Sync** now keeps the sync status summary at the top when conflicts are present, moves **How Replicated Sync Works** out of the **Setup** heading once enrolled, and groups conflicts with an item count.
- Note conflicts show a single shared explanation with compact note rows, and field conflicts show readable names, labels, positions, and device names (adding short IDs only when names match).
- Primary workspace buttons now sit at the top of the left rail (below any connected mail accounts) while utility controls stay anchored at the bottom, removing the empty top space when using ThreeStrands with calendar accounts only.
- Explore five illustrated workflows on the ThreeStrands website, from scheduling
  a call in Mail to tracking what everyone promised afterward.
- Added **Next Month** (same day next month at 9:00 AM) and single-key shortcuts in **Snooze Conversation**: press <kbd>l</kbd> for **Later Today**, <kbd>t</kbd> for **Tomorrow**, <kbd>w</kbd> for **Next Week**, <kbd>m</kbd> for **Next Month**, or <kbd>p</kbd> to jump to **Pick Date & Time**.
- In **Snowy Village**, layered snow drifts across the sky while chimney smoke curls upward from each cabin. After sunset, windows quietly light up and fade on their own rhythms beneath twinkling stars and an occasional night shooting star.
- Replicated Sync conflict choices show device names alongside short device IDs.
- Replicated Sync keeps a contact location or mail sender name when another device has no value set. If clearing a field overlaps with an edit on another device, the conflict shows **Cleared by user** as a choice.
- In **Vineyard Hills**, watch a balloon drift over the valley and birds rise from the vines. As the villa lights come on, fireflies appear among the rows.

### Fixed
- Fill model price inputs automatically in **Settings → AI Features → Models & Features** when listed catalog prices finish loading after the panel opens.
- Fix a rendering error that could make the Android home-screen task widget show “Can’t load widget.”
- Opening an app profile on Windows no longer falsely reports that the profile is already open in another window.
- Syncing through a local sync folder on Windows now writes and updates sync data reliably instead of failing with a parameter error.
- Inbox Assistants now send your configured model input and output prices so they run properly when a daily AI budget is set.
- Opening a long conversation with many expanded messages no longer drifts the view back to earlier messages as their bodies load, and expanded message bodies and attachments load faster.
- Note version comparisons show section headings above changed passages, even when the headings are the same in both versions.
- Fixed broken radio group borders inside conflict cards, removed the default pre-selection on multi-value conflicts so a choice is explicit, and replaced stacked primary buttons with standard buttons labeled **Keep Selected**.
- Reopening a conversation from **Main** or **Starred** returns to the selected email even when you previously scrolled to another message.
- Updated the desktop framework with upstream stability fixes for a Windows startup crash when many commands are registered, a freeze when checking window focus from the background, and a crash when closing tray icons.

## 0.219.0 — 2026-12-23

### New
- In **Review Follow-through**, choose **Don't Review** to dismiss a recording without deleting it, or **Delete Recording** to remove the recording and its transcript.
- When an email offers dates without times, such as "Jan. 9, 15, 16", **Availability** checks
  each day and shows when you're free. Draft a reply naming the days that work, or pick one
  and use **Choose a Time & Add to Calendar**.

### Improved
- Type exact times or choose from suggested times when editing **Available Hours**. Start and end times save together once they form a valid range.
- The default option in **Account Defaults** now reads “Default,” or shows the profile’s name followed by “(Default)” if you renamed it.
- **Inbox zero** fills the space below the Mail header with one of ten landscapes assigned by account. Look for a steam train crossing the canyon, ducklings on the lake, and fireflies in the forest after dark.
- A paper airplane flies by as you clear the last conversation, and a recap counts conversations you archived, snoozed, moved to Trash, or marked as spam today on this device.
- Dates offered for a breakfast, lunch, dinner, or coffee use the hours and default duration
  of the profile you chose for it in **Settings → Meeting Types**.
- Each offered time takes up less room, without a **From the email** line repeating the message
  you're reading.
- **Find Other Times** is now a button beside **Check Again** when an email offers times.
- Offered times that can't be read now say whether the date or the time is unclear.
- See an S/MIME badge beside the sender, including on messages from your other accounts. Open it to see verification details or check an unchecked signature.
- ThreeStrands warns when your outgoing server looks like Proton Mail Bridge and blocks signed sends when it detects Bridge, which can invalidate signatures. You can turn off signing for one message without changing your default.

### Fixed
- After **Accept & Add to Calendar**, the drafted reply confirms the time you saved, even if
  you changed it in the event.
- AI meeting summaries no longer end with stray punctuation such as `},` left over from the AI provider's reply.

## 0.218.0 — 2026-12-22

### New
- Delete **This Event**, **This and Following Events**, or **All Events** when removing a repeating calendar event.
- Drag and drop meetings you organize onto a future day or time in the **Calendar** week view to reschedule them.
- Messages signed with S/MIME now show in the Trust section whether the
  signature and the sender's certificate check out, with **View certificate**
  for the details. An invalid signature is flagged at the top of the message.
- Messages signed with S/MIME in the opaque format now show their content
  instead of a `.p7m` attachment, and the `smime.p7s` signature file no
  longer appears among a signed message's attachments.
- The Trust section now verifies senders' DKIM signatures itself, so a verified sender is marked as such without trusting what any mail server claims.
- List mail with a verified one-click unsubscribe header can now be unsubscribed in one click, without opening a web page.
- **Settings → Privacy → Verify Sender Signatures** lets you choose who is checked automatically — people you know by default, everyone, or only when you ask with **Check Sender Signatures** or Unsubscribe — which limits who can learn you opened a message from a signature lookup.
- You can now sign outgoing mail with an S/MIME certificate. macOS and
  Windows use the certificates in your Keychain or Windows certificate
  store. On Linux, import a .p12 or .pfx file. Choose **Sending
  Addresses** in **Settings → Mail Accounts** to import a certificate or
  sign from an address by default, or turn **Sign** on for one message in
  the composer. People who receive signed mail may reply with encrypted
  mail, which ThreeStrands can't open yet.
- **Unanswered Sent Follow-Up** in **Agents** spots sent emails with unanswered questions or offered meeting times (defaulting to a 3-day wait and a **Daily** schedule once enabled) and stages a follow-up draft for your review, plus a **Gentle Close** option after 5 days or on repeat follow-ups. It warns when an offered meeting time has passed or conflicted with a booking, uses Reply All for multi-recipient threads, and lets you add a **Waiting for Reply** task directly.

### Improved
- Thread briefs and suggestions now bound reasoning effort on supported providers and keep long-thread context within a total size budget so long conversations are less likely to run out of output space.
- Clarified **ThreeStrands (default)** as the default Google Calendar sign-in in **Settings → Calendar Accounts**, and pre-selected it over organization setups when reconnecting a Google Workspace calendar whose previous setup is missing.
- With **Settings → Appearance → Header Backdrop** set to **All Workspaces**, Mail's quiet sky strip now spans the full width of the app across the inbox, conversation reader, and right side panel (including the person header, Schedule sidebar, empty states, and collapsed panel strip) at one synchronized height with split-inbox tabs moved cleanly below the header. Long conversation subjects truncate to a single line in the reader header (hover to see the full subject), and right-rail actions such as **Find Times** and **Get Brief** sit beside the contact so the rail stays steady as suggestions load.
- Mail's header is now the same height as the headers in the rest of the app.
- The side panel's header shows the person you're corresponding with as a compact card: their picture or initial and their name, lined up with the conversation's subject. Their address and role are a hover away, on the name's contact card.
- Mail's inbox, conversation, and side panel headers now line up at one height, with the conversation subject level with the inbox title, whether **Header Backdrop** is on or off. The conversation header names the account the same way as the inbox, hides labels that repeat the folder you're in, mutes **Re:** and **Fwd:**, and groups its buttons by task.
- In the Mail side panel, hover over a person's name to see their contact card, or click it to open them in **Contacts**.
- The selected conversation now has a softer, full-width highlight with square corners and a clear accent line.
- When you confirm a delivery on a message with a trusted S/MIME signature,
  the confirmation now also applies to that sender's future messages, as it
  already did for mail that passes DMARC.
- Meeting **Preparation** now shows saved **Contact notes** for attendees (auto-collapsed on meetings with more than four external attendees) and opens the contact when clicked.
- **All Notes** and **Starred** in **Notes** now sort by when each note was last edited rather than when it was last opened, so viewing an older note without changing it no longer moves it to the top of the list.
- Open-ended meeting suggestions now appear as follow-up tasks in **Suggestions** instead of showing a second **Find Times** button, while the header's **Find Times** button still reuses the suggested date range.
- The **Daily Note** in **Today** no longer repeats the date or shows writing instructions, so your
  note starts higher and lines up with the heading above it.
- Workspace headers across Today, Mail, Calendar, Tasks, Notes, Contacts, Files, and Inbox Assistants now share a consistent height, title position, and eyebrow layout, with the Calendar header spanning above the right side panel.
- The optional Day and Evening Backdrop in **Settings → Appearance → Header Backdrop** now offers **Off**, **Today Only**, and **All Workspaces**, continuing horizontally as one sky scene across workspaces with a quiet gradient strip behind Mail headers.

### Fixed
- Archiving or moving to the next conversation no longer makes Mail's headers flash: the conversation header and side panel stay in place while the next conversation opens, and "Loading conversation…" appears only if opening takes a moment.
- The conversation toolbar's buttons no longer shift between conversations. **Unsubscribe** always keeps its place and is unavailable when a message has no unsubscribe link.
- When a brief runs out of output space, the **Brief** card now offers a **Try Again** button, and retrying after a failed refresh runs the refresh again.
- Stopped offering or accepting organization Google sign-in setups for personal `@gmail.com` and `@googlemail.com` calendar accounts; they now always use ThreeStrands’ default Google Calendar sign-in (or report when it is unavailable in a local build).
- When Google stops accepting a calendar account's sign-in, **Settings → Calendar Accounts** now marks that account
  **Needs reconnect** with a **Reconnect** button instead of showing it as connected.
- One calendar account that can't load no longer hides the calendars of your other accounts; the error now appears on
  the account it belongs to.
- <kbd>Tab</kbd> and <kbd>Shift</kbd>+<kbd>Tab</kbd> still switch between Split Inboxes after you select text in the conversation sidebar.
- Searching and filtering in **Files**, searching in **Link to…**, and typing a link in a note no longer empty the results and refill them on each change.
- Related files and conversations, linked notes, and meeting recordings stay in place while they refresh instead of disappearing and reappearing.
- **Find Times** and **Get Brief** are the same width when they're stacked in Mail's side panel.
- Clicking the body of an HTML email in a conversation now selects that message, matching clicking its header.
- Clicking a sender's name in the reader no longer leaves it underlined.
- Suggested times in **Reschedule** use compact time ranges and the standard button text size. The proposed time stays behind the pinned **Edit Event** footer as you scroll.
- Availability warnings and save errors stay visible beside **Save Changes** in **Edit Event**.
- Changing weeks or choosing **Refresh** while finding a new meeting time no longer makes the calendar and suggested times vanish and reappear.
- Mail Accounts and Calendar Accounts show a single **Disconnect Account** action when Replicated Sync is inactive or you haven’t joined or created a sync group.
- Long **Sender checks** descriptions wrap in the conversation sidebar so you can read the full text.

## 0.217.1 — 2026-12-20

### Improved
- Show the account color dot in the conversation reader header, outbox header, and composer **From** bar when multiple accounts are connected.
- Streamlined **Settings → Calendar Accounts** cards to match Mail Accounts: **Change Google Sign-in Setup…** and **Disconnect…** now live in **More actions (`⋯`)**, **Reorder accounts** is labeled in the card footer, and **Calendars used for availability** collapses to a summary disclosure.
- Calendar account cards now reuse matching mail account colors and organization logos, show concise account-specific status (highlighting missing Google setup in error color), place per-account errors on the affected card and load/connect errors above the list, keep inline setup and disconnect panels mutually exclusive, and restore focus when canceling.
- In **Calendar**, event details now show **Description** expanded by default (clamping long invitations behind **Show more**) and remember whether you collapse **Description** or expand **Attendees**.
- **Event details**, **Attendees**, **Description**, and related sections in the calendar sidebar now have clearer visual separation, a stronger event title, and grouped RSVP and **Reschedule** actions.
- In **Calendar**, the **Calendars** picker now lists each account's primary calendar first, followed by its remaining calendars in alphabetical order.
- Calendar events created from email now privately record the sender address (and non-consumer organization domain), so later suggestion cards recognize related events even when the title differs.
- Meeting suggestion cards also surface possible matches for untagged events at the same time when the title partially overlaps with the same venue or sender organization.
- Notes search now ranks title matches first, followed by body prose matches, and places daily-note meeting links and link-list references below them, weighting match count and recency without penalizing longer notes.
- **Prepare Meeting Agenda** now stays in a single two-column dialog—sources and recent context on the left, editable agenda topics on the right, and a **Save To** note picker in the footer—instead of inserting a cramped card into the sidebar.
- Pressing <kbd>Up</kbd> and <kbd>Down</kbd> while typing in Mail or Notes search now moves through matching results without leaving the search box.
- Added header icons to **Task Details**, **Profile Suggestions**, **File details**, and **What's next** in their side panels.
- Aligned content edges and actions consistently across the Tasks, Contacts, Files, Notes, and Calendar side panels, including aligning **Event details** rows and **Mark Spam** with the shared rail inset and centering **Exclude from AI** above the note timestamps footer.
- Frame uploaded organization logos in an adaptive circular badge so transparent dark logos stay legible in dark mode while white logos get a dark backing and opaque icons fill the circle cleanly.

### Fixed
- Full calendar account email addresses now stay visible in **Settings → Calendar Accounts** instead of truncating when reconnect status is shown.
- Reconnecting a calendar account with an inline Google sign-in picker now labels its submit button **Reconnect Calendar** and hides the duplicate header **Reconnect** button while the picker is open.
- Meeting suggestion cards no longer show “Time not specified” when a start time or date has already been extracted from the email.
- The Notes search field, list errors, and Trash footer now line up on the same left edge as the **Notes** heading, tabs, and note titles.

## 0.217.0 — 2026-12-18

### New
- Added isolated application profiles under **Settings → App Profiles**, giving each profile its own mail, calendar, settings, AI configuration, local database, and keychain storage while sharing downloaded transcription models. You can create profiles in the default location or a chosen folder, rename them, choose a default startup profile, switch profiles or open multiple profiles side by side, and launch a specific profile from the command line with `--profile` or `--profile-dir`. Run `threestrands --help` to see every command-line option.
- Each profile in **Settings → App Profiles** now shows whether it is open, when it was last used, and its mail and calendar accounts, so profiles are easy to tell apart. Run `threestrands profiles` (add `--json` for scripts) to list them from the command line.
- Jump **Calendar** to any date: click the month title or press <kbd>Shift</kbd>+<kbd>T</kbd>, then type a date such as "Feb 12" or pick a day. Days that already have events show a dot.
  A date typed without a year means the next one ahead, unless it was in the last two months.
- When ThreeStrands closes unexpectedly during a meeting recording, recording that meeting again offers
  **Continue Recording**, so the meeting stays in one recording and one transcript.
- Choose **Has attachments** in Mail’s **Filters** menu to find conversations with files, with or without search text.

### Improved
- The **Planning Inbox** filters now list **Emails** before **From Meetings**, in the same order as
  the **Done Today** filters.
- Calendar's **Event Details** sidebar has an aligned heading icon and identifies the organizer in the attendee list. The list and response totals include you and your RSVP when you're an attendee.
- **Calendars** in Calendar now only shows and hides calendars; jumping to a date moved to the month title.
- Spell check is enabled in the message body when writing a new email or reply.
- The conversation side panel now spaces its sections evenly: each one ends the same distance above its divider, collapsed sections are shorter, and the Suggestions text, counts, dates, and icon buttons line up on shared edges.
- The menu bar's **Transcribe Now** and **Review** items show each recording's length, so two
  recordings of the same meeting are easy to tell apart.
- Repeated email signatures can now collapse with the quoted thread even when the signature includes blank spacing or a formatted layout.
- **Review Follow-through** shows the summary beside the decisions and actions in a wider window when a meeting was recorded or already has notes, so a long summary no longer pushes them out of view. **Save To** and **Attach Transcript** now sit in the save bar.
  Clicking an item's **Source** there shows its transcript lines beside the summary, where they stay in view as you scroll.
- **Review Follow-through** is less cluttered: it no longer shows the raw text it adds to your note, decisions and actions read as plain text until you click one to edit it, and an item's remove button appears when you point at the item. Where the follow-through goes is now stated under **Save To**, which sits level with **Cancel** and **Save Follow-through**.
- The **Review Follow-through** summary now shows formatted, with topics as headings and points as a list, the way it will look in your note. Choose **Edit** to change the text, then **Done**.
- Mail applies filters across the full result set before showing each page. Empty searches show **Clear Filters** when filters are active, and **Load More Results** appears only when more conversations match.
- Manage saved searches in **Settings → Split Inboxes**. **Save Search** remains beside the search field.
- Checking meeting readiness in Today uses fewer local queries and lets mail and calendar updates continue while it runs.
- When **Show More** runs out of open times in a Find Times card, it now offers the next range of days, such as **Show Jan 15 – 28**, and the card says how many times are shown and through which day.
- Open times in a Find Times card list the date and the time in separate columns, so they line up down the card.
- Offered times with little break beside another meeting are now marked **Tight**. In **Flexible Windows**, a window is marked only when the meeting can't fit in it with a break, rather than every window that starts or ends at a meeting.

### Fixed
- Empty named profiles no longer try to check Gmail drafts when Gmail OAuth is configured through the environment.
- When a message's unsubscribe header only offers a one-click POST endpoint, **Unsubscribe** now opens the unsubscribe link in the message body instead of trying that endpoint as a web page.

## 0.216.0 — 2026-12-16

### New
- Start ThreeStrands with just Google Calendar: the welcome screen offers
  **Google Calendar** alongside the mail providers, and a calendar-only setup
  opens in **Today**. Add mail later from **Settings → Mail Accounts**.
- Without a mail account, you can still add tasks and goals; they belong to
  your calendar account.
- Give a contact group its own color and icon, either when you create it or
  with **Edit…** in the group. They show on the group in **Contacts** and in
  recipient suggestions, and sync to your other devices.
- When you edit or delete a repeating event you organize, choose **This
  Event** or **All Events**. Changing all events updates every occurrence;
  occurrences you changed one at a time keep those changes.
- Set a **Break Between Meetings** and a **Daily Meeting Limit** under **Settings → Availability**. Find Times keeps the break free around other meetings and skips days that already have that many meetings.
- When Draft Assist reads a conversation, Find Times now keeps to the specific dates it asked about and avoids times anyone said don't work. Both show in the card, with **Show All Days** and **Include These Times** to set them aside.
- When you review a meeting, choose **Waiting On** for something another
  attendee promised. It becomes a waiting task with a follow-up date, and the
  **Planning Inbox** shows it only once that date arrives.
- The **Planning Inbox** has a **From Meetings** tab for tasks suggested by
  meeting recaps, so they no longer crowd **All** and **Tasks**.
- Copy a whole note with the new **Copy** button in its title row or **Copy Note** in the command palette.
  Apps that accept formatting get the formatted note, and plain-text apps get its Markdown.

### Improved
- **Contacts** now include the people you meet with, taken from your calendar,
  and suggests them when you add recipients.
- Settings exports now carry your calendar accounts and chosen calendars.
  After an import, reconnect them in **Settings → Calendar Accounts**.
- Connected assistants can see and update tasks that belong to a calendar
  account, and **Settings → Connected Assistants** lists those accounts.
- **New Event** and **Edit Event** keep their title, **Cancel**, and the save
  button in view while you scroll through the fields.
- **New Event** and **Edit Event** list every guest by name, with you and the
  organizer first, and show who is going, not going, or yet to answer. Remove
  a guest from their row. **Edit Event** says guests are notified only when
  there are guests.
- **New Event** and **Edit Event** open wider, with the event's details on the
  left and its guests in a narrower column on the right, and use the same
  Title Case labels as the rest of the app. Each field leads with an icon under
  a larger title. On a narrow window the guests follow the details.
- In **Edit Event**, the time comes first: **All Day**, the length, the time
  zone, and **Find a Time** share one line under the start and end, with how
  the event repeats below them. Choose another time zone by its name. For a
  repeating event, **This Event** and **All Events** sit beside
  **Save Changes**.
- **Edit Event** shows the length of a meeting under its times as hours and
  minutes, such as "1 hr 30 min".
- Time zones are named by place, such as "Reykjavik (GMT+0)" or
  "Coordinated Universal Time (UTC)", instead of a bare offset like
  "GMT+00:00". The note about converting times appears once you change the
  zone.
- **Edit Event** shows how a repeating event repeats, such as "Repeats monthly
  on the third Monday", under its times.
- **Edit Event** shows the meeting's video call link with **Join Video Call**
  and a button to copy the link.
- Answer **Going?** with **Yes**, **No**, or **Maybe** from **Edit Event**.
  Your answer is sent right away.
- **New Event** and **Edit Event** show dates as "Dec 22, 2026" and accept
  dates typed the way you write them, such as "Dec 23" or "12/23/2026".
- Guest lists keep "Going" quiet and make **Not going**, **Maybe**, and
  **Awaiting** stand out, and say "All going" when everyone has accepted.
- **Specific Times** in Find Times no longer offers overlapping times on the same day, and includes afternoon times as well as morning ones.
- An event's **Location** suggests the Locations on your guests' contacts,
  and your own, ahead of places from your calendar, each with the person's
  name before the address. Click the empty field, press <kbd>↓</kbd>, or type
  a space to see them all, or type part of a guest's name or address.
- A contact's **Location** suggests places from your calendar events as you
  type, the same way an event's **Location** does.
- **Flexible Windows** in Find Times now leads each day with its longest open stretch, so a free afternoon is offered before a short gap between meetings.
- Tables pasted into a message now become formatted tables, with bold text and
  column alignment kept. This works for Markdown tables, tables copied from a
  web page or chat, and tab-separated rows from a spreadsheet.
- Meeting recaps are better at telling your actions from other attendees'.
  Work you hand to someone else, or a "you" aimed at someone else in a group
  call, no longer shows up as yours, and **Others' Actions** names the person
  when the recording does.
- **Settings → Notes → Publishing** organizes the destination, published notes,
  and shared file links into separate cards with clearer expiry labels, inline
  **Copied** confirmation, distinct destructive actions, and a collapsible
  **Past links** section for expired or stopped files.
- The conversation list now names the person who started a conversation
  first and shows you as "me". When several people wrote, it uses first
  names, so a sender written as "Paskey, Ryan" no longer looks like two people.

### Fixed
- When an email has several attachments, the save and share link icons stay centered in their
  buttons.
- Meeting recaps no longer treat your calendar address as another attendee
  when you have no mail account.
- Find Times no longer offers days after the dates a conversation asked for, and longer searches no longer hide a day's second time.
- **Location** suggestions no longer disappear while you are partway through
  a word, such as after typing "140 K" for "140 Kriess Rd". The list narrows as
  you type instead.
- Pressing <kbd>Return</kbd> in the **Unsubscribe** dialog now unsubscribes instead of closing the dialog.

## 0.215.0 — 2026-12-14

### New
- **Tasks** has an **Added by Me** filter that leaves out the tasks AI wrote from a meeting recording's summary, so the tasks you made yourself stay in view.
- Added an optional **Verify commitments with AI** setting in **Settings → AI → Settings & Models** that uses your fast model to confirm potential commitments in recent sent mail before showing them in **Today**, casting a wider net while filtering out non-actionable remarks.
- Added a task list widget for the Android home screen. Long-press your launcher, choose **Widgets → ThreeStrands**, and add the widget to see your open tasks at a glance. Tap a task to open it, tap the circle to complete a standalone task directly from the widget, tap the down arrow to switch between All, Today, and Overdue views, tap the + button to add a task, or tap the app icon or footer to open the full app. In the widget setup you can choose the view, light/dark/auto appearance, compact density, font size, opacity, and whether to show completed tasks or the toolbar icon.
- Click **Copy Share Link** beside a received attachment to upload it to your own S3-compatible storage
  and copy a download link that expires in three days, or choose 1 or 7 days. Stop sharing right from
  the notice, or later under **Settings → Notes → Publishing → Shared Links**. Changing the publishing
  destination stops shared links for you. Programs and scripts can't be shared.
- Click or drag on a day in the Schedule sidebar to add an event at that time, just like in the Calendar view.
- Join a meeting and start recording it in one click with **Join & Record**, in
  the menu bar and in the notification that now arrives a minute before a
  meeting with a join link starts.
- Let AI assistants such as Claude Desktop, Claude Code, Cursor, and VS Code work with your mail, calendar, tasks, and notes in **Settings → Connected Assistants**. It's off until you turn it on. You approve each connection an assistant makes, choose how much it can do and which accounts it can see, and review every message or invitation it wants to send before anything goes out. **Add to Claude Desktop** sets it up in one step.
  Each access level shows what it allows directly below its name.
- Publish a note to your own S3-compatible storage and share its public link. Published notes keep their line breaks, and you can include selected attachments, update the public copy, or remove it from Notes. Find your published notes in the **Published** tab.
- Hover over an answer in **Ask About This Conversation** to copy it or save it as a note, using the small icons at its bottom right. Saving creates a note with the answer and a link back to the conversation.

### Improved
- **Connect Calendar** uses the built-in Google sign-in when available for both personal and work accounts. Choose **Use Workspace Setup…** if your organization requires its own setup.
- Overlapping meetings in the Schedule sidebar now sit side by side instead of stacking on top of each other.
- The Availability heading in the email sidebar now has a calendar icon aligned with the other sections.
- In **Replicated Sync**, adding another connector now opens an outlined setup panel with **Cancel** in the same place at each step.
- In **Contacts → Groups**, **New Group** and **Rename…** now open a short dialog, so
  typing a shortcut key while browsing a group can no longer change its name by accident.
- In **Contacts**, a profile now reads as plain text: press <kbd>Enter</kbd> or click a
  field to edit, <kbd>Mod+Enter</kbd> saves, and <kbd>Escape</kbd> leaves. **New Contact**
  opens a dialog, and Keep in Touch choices are menus and dialogs.
- In **Contacts**, switching to another contact with unsaved edits now asks before
  discarding them, and leaving Contacts keeps the edit until you return.
- Copy a contact's email address from its profile without starting to edit it.
- A meeting's linked note is now a new note for each occurrence, titled with
  the meeting's date (for example "Operations Team Meeting - December 15th, 2026"),
  instead of one note that grows each week. Choose the date style in
  **Settings → Notes**.
- Find Times can share several flexible availability windows or offer specific times for a quick yes. Sending a flexible offer holds each window you included, and lunch replies use simple local times like 11:30am to 2pm. Windows start on the quarter hour, and a window only as long as the meeting reads as a plain time such as 12pm to 1pm.
- **Review Follow-through** shows "Summarizing…" while an automatic meeting summary is still running, and fills in the summary, decisions, and actions when it finishes, unless you've started writing your own. An empty Summary box now points you to **Summarize**.
- **Review Follow-through** groups decisions, tasks, and other items by type and places each transcript source directly under its item.
  Section headings and the Source line align with the left edge of the text box. The type dropdown sits at the right edge, centered beside the Source line.
- **Unsubscribe** now also works for mail without an unsubscribe header: ThreeStrands finds the unsubscribe link
  in the message and shows its website before opening it.
- In **Settings → Mail Accounts**, IMAP Sent folder and server controls are grouped under **Advanced settings**, with a clearer **Re-check on next send** button. Use the account’s three-dot menu to find **Disconnect…**.
- When a calendar invitation looks like an event you already added, **That day** asks “Same meeting?” so you can clear the duplicate conflict or keep it visible.
- A device join code is ready as soon as one selected connector saves the invitation. ThreeStrands finishes saving the other copies in the background.
- Mail conversations use a narrower attachment gutter, leaving more room for sender names, subjects, and previews.
- Find Times gives you at least one hour of notice by default for both specific times and flexible windows. Change **Minimum Notice** under **Settings → Availability → Profiles**.
- **Suggest Formatting with AI** in Notes can now suggest numbered lists and quotes as well as headings and bullets. When there is nothing for local cleanup to fix, the dialog now explains why AI formatting isn't available and links to AI settings.
- **Cleanup formatting** in Notes now shows the changed passages side by side, rendered as they will look, instead of raw Markdown. Click **Show Markdown** to see the source.
- Notes and Today explain when a sync conflict would move a note to Trash or restore it, and show changed passages with their formatting and readable link names. You can keep the version shown or save the other version’s text as a separate note.
- Notes shows timestamps at the bottom of the side panel and keeps Links and Backlinks closer together when Links is collapsed. Created and Updated now share one line and show the time for today's changes and the date otherwise.
- **Personal Gmail** setup now shows a short three-step guide for app passwords, **Settings → Replicated Sync** explains what a sync connector does in plain language, and **Work Gmail** tucks technical client identifiers out of the way during setup.
- First-time setup now uses plain language across the welcome screen, highlights setup actions when connecting **Work Gmail**, folds manual **IMAP** server fields under **Server Settings** and skips folder mapping when server folders match automatically, opens **Settings → Data Transfer** with **Import Settings and Accounts** first when no accounts are connected, and shows a sample context panel in **Sample Inbox**.
- Encrypted sync now protects its keys with a hybrid post-quantum method, so
  data stored with your sync provider stays safe against future quantum
  computers. Updating ends the current sync group on each device and keeps your
  data: update every device, create a new group in **Settings → Integrations →
  Replicated Sync**, and join it from the others. Delete the old group's files
  so nothing stays behind in the old format.
- The **Starred** and **Published** tabs appear in Notes when they contain notes.
- Use **Transcribe Now** in Calendar or the menu bar to move a saved recording to the front of the transcription queue. Both places show when transcription is waiting for available memory, a model, or the current recording to stop.
- In **Recent emails**, use the **Sender actions** menu to archive, mute, unsubscribe, or create a split for a sender. The card shows any existing mute or split and gives **Show more emails** its own row.
- When you select **Show quoted content**, Mail keeps the quote open the next time you read that message in a recent conversation.
- **Settings → Replicated Sync** no longer offers an IPFS connector. Sync
  through a shared folder or S3-compatible storage instead. Updating removes any
  IPFS connector still set up on this computer.
- Replicated Sync shows S3 bucket names in the connector list and asks for a separate confirmation before deleting sync files. When you disconnect a connector, its card shows progress until the operation finishes.
- While you record, the menu bar labels the upcoming meeting with **Next:** and only shows it once it starts within 15 minutes, so it no longer looks like the meeting you're recording.
- Each conversation now has one **Availability** card for finding meeting times. Meeting suggestions, Thread Chat questions about when you're free, times an email offers, and an invitation's **Suggest a different time** all show their times there, and your adjustments stay when you switch conversations or a new message arrives.
- You can adjust a conversation's times in your own words (for example, "first two weeks of January") without starting a reply, and **Flexible Windows** or **Specific Times** stays as you last chose it.

### Fixed
- Account descriptions in **Settings** no longer cut off long text, so you can read which Google sign-in setup an account uses.
- Calendars under each account in **Settings → Calendar** now list the primary calendar first, then the rest alphabetically.
- Contact details, Tasks, Today, Files, and Calendar no longer show unstyled text at a larger size
  than the rest of the app.
- Messages in a conversation now appear from oldest to newest even when they were sent from different time zones.
- Wide inline images now fit the reading pane without shrinking the surrounding email text.
- Invitation cards can find pending invitations that Google Calendar hides until you respond. If Google Calendar returns no match, you can check again from the card.
- Inbox Assistants keep suggestions pending when archiving fails. If a summary was already saved to Notes, you can open it or retry the archive.
- Meeting recap instructions with pasted control characters no longer block settings export.
- Opening a task from a note link or Inbox Assistant loads the linked task directly.
- Pasting formatted text from Notes into an email draft no longer adds extra blank lines between paragraphs.
- Mail now folds quoted replies whose header uses a top border as a divider. Use the three-dot button to show the earlier message.
- **Dismiss All** in the Stale Reads Digest now dismisses every item in the digest.
- In **Prepare Meeting Agenda**, each source's checkbox now lines up with the top of its title instead of floating between the title and its details.
- Replicated Sync keeps custom meeting summary instructions when another device has never set them. If a reset and an edit happen at the same time, each distinct version appears once, with **Use default instructions** as the reset choice.
- When devices disagree about a note’s star, Notes and Today show the star choices on the note. You can choose whether to keep it starred and continue editing its text.
- Pasting Markdown or formatted text into Notes preserves line breaks without showing stray backslashes.
- ThreeStrands now opens when existing notes contain Unicode punctuation in task text.
- The welcome and account setup screens keep mail shortcuts from interrupting setup. The Sample Inbox and Getting Started show shortcuts for your platform, and you can collapse Getting Started from its heading.
- You can stop a meeting recording from the reminder while a dialog is open and keep working where you left off, including on an unsaved calendar event.
- Adding a meeting to a daily note restores that day’s note from Trash automatically and keeps its existing content. Undo returns it to Trash.
- Replicated Sync can now connect to Akamai Cloud Object Storage buckets.
- AI requests stay at the configured provider endpoint. For a custom endpoint that redirects, enter its final URL in AI settings.
- ThreeStrands shows sender verification only when it can establish who provided the results. When a message lacks verified unsubscribe headers, the unsubscribe action opens a web link or starts an email draft.
- Remote email images, one-click unsubscribe, and mail account autodiscovery now use direct connections that reject private network destinations. Some image hosts that block direct downloads may show a placeholder.
- Folder sync stays inside the selected corpus when it encounters filesystem links. Removing synchronized data deletes only recognized sync files.
- Confirm a legitimate email directly from the sender warning when an earlier confirmation covers a different message. **Forget Confirmation** now appears as a button.
- Brief notification pings and voice-to-text chimes no longer reset the meeting-silence timer or dismiss the **Still recording?** nudge.
- Interrupted join-code setups no longer leave partial connector settings behind, and **Settings → Integrations → Replicated Sync** now warns when a pending join code expires before the inviting device finishes adding you.
- On the **Tasks** board, the note link aligns with the task title. **Task Details** for a note task lines up with the rest of the side panel, and **Search tasks** has room before its text.
- Web addresses and email addresses in **Ask About This Conversation** answers are now clickable links.

## 0.214.2 — 2026-12-03

### Fixed
- On Windows, attachment thumbnails and Files previews display when Windows provides a thumbnail.

## 0.214.1 — 2026-12-02

### Improved
- In **Add to Note**, relevant email links appear directly in the editable AI draft. Drafting progress and save options are easier to find, and stopping a draft keeps your instructions.
- Mail tabs now show how many conversations are in each view, including Main, Starred, Split Inboxes, and saved searches.

## 0.214.0 — 2026-12-02

### New
- Use **Add to Note…** directly from an email to draft a short, editable note with AI. You can keep links and files from the email in the note for later.

### Improved
- Context panel lists now show three items before **Show more**, and section headings omit decorative icons for cleaner alignment.
- Move between contacts and groups with <kbd>j</kbd> and <kbd>k</kbd> in **Contacts**, and see platform-native shortcut labels in tooltips and button hints across the app.
- In **Settings → Reading & Triage**, choose to show total Inbox conversations on the account icons. The badge is gray when everything is read and uses your accent color when there’s unread mail.
- In Notes, **Cleanup formatting** can remove extra blank lines from simple lists.
- When you’re up to date on keep-in-touch goals, the **Contacts** tab in **Planning Inbox** shows a tinted status card aligned with the other inbox cards.

### Fixed
- Check off a starred email in Today’s **Planning Inbox** to move it directly to **Done Today** without opening the Add Task dialog.

## 0.213.0 — 2026-12-02

### New
- Connect multiple AI providers at once—including multiple named custom endpoints—under **Settings → AI → Providers**, each with its own API key in your OS keychain, and choose a separate provider for **Cloud Transcription** in **Settings → Meeting Recording → Transcription & Vocabulary**.
- Choose a default downloads folder for attachments in **Settings → Downloads**, and decide whether ThreeStrands asks where to save each file or saves it directly there.
- Import Google Cloud Desktop OAuth JSON files in **Settings → Mail Accounts** and **Settings → Calendar Accounts** to connect Google Workspace mail and calendar accounts using organization-managed Internal OAuth apps, with support for multiple organizations and switching an account's OAuth client in place.
- In Notes, use **Cleanup formatting** to preview and repair escaped bullets. With AI enabled for Writing, you can also ask for suggested headings and bullets before applying any changes.
- Times you offer with **Draft Reply With N Times** or **Insert N Times** are now held once the reply is sent, so offering them in another conversation shows **Offered to** and suggests other times first. A held time is released when the meeting is booked, when you choose **Release**, or after seven days, and stays off your calendar.
- Share an organization join code or QR code so teammates can set up Google Workspace in **Settings → Organizations**.
- Administrators can set up automatic team updates for Google sign-in. ThreeStrands checks for updates after teammates use the team join code.
- Use an organization join code to share Google Workspace sign-in setup. Find join codes in **Settings → Organizations** or enter one while connecting Gmail or Google Calendar.
- In **Settings → Organizations**, enter a team join code or group work mail accounts locally. Administrators can follow the team setup guidance, choose a logo for linked accounts, and see when the app is waiting for a Google setup file.
- Team setup keeps your draft when you close Settings and shows when the save finishes. Google setup imports and sharing show progress while you wait.

### Improved
- **Expired & Already-Handled Sweeper** cites the later message or event that shows a request was handled and checks expiry dates and times against the device clock. **Aging Reply Drafter** skips mail where you were only copied and asks for drafts that leave unconfirmed commitments open.
- Reorganized **Inbox Assistants** into a three-column layout with a scannable suggestion list on the left, suggestion details and a lightweight conversation preview centered in the middle at the same width as the email reader, and a collapsible **Assistants** panel on the right.
- Added a **Sort** control (defaulting to **Priority** with deadlines and reply drafts first) and an assistant filter to the suggestion queue.
- Redesigned assistant cards in the right panel with clearer switches, schedule and threshold chips, pending suggestion filters, and relative last-run status.
- Added **Full Reply** and **Quick Check-In** preview tabs (plus **Create Task**) to reply suggestions so you can compare both drafts before opening the composer.
- **Brief** and **Find Times** use the same rules for recognizing open meeting offers. **Suggested Agenda** asks for distinct, source-backed items with the most important decisions and follow-ups first.
- **Draft Review** asks for short feedback and focused edits that match your writing style. **Enhance With AI** asks for each contact fact in its matching blank field.
- Email summaries distinguish new messages from earlier context. **Draft Reply** identifies the exact message you’re answering, even in a long conversation.
- Split AI configuration into three tabs under **Settings → AI**: **Providers** for API keys and custom endpoints, **Settings & Models** for default models, feature switches, and daily budget, and **Activity** for usage totals, recent AI calls, active requests, and request provenance.
- Pasting Markdown into an email formats bold text, lists, and links. Use <kbd>Cmd</kbd>+<kbd>Shift</kbd>+<kbd>V</kbd> on Mac or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>V</kbd> on Windows and Linux to paste the original text.
- ThreeStrands stays responsive while new mail is being saved during sync and while it does routine background work, so sending, account checks, and changes to accounts, notes, drafts and your daily plan no longer wait behind it.
- Opening ThreeStrands with no connected accounts now shows a dedicated welcome screen to connect Gmail or IMAP mail, import settings, join device sync, or try a sample inbox.
- **Getting Started** now lives inline beside the inbox instead of behind a toolbar modal, focuses on 3 core setup steps with optional extras separated out, and clears its badge once those core steps are done.
- Google Workspace Gmail sign-in now uses your organization’s internal OAuth app, and personal Gmail connects with **Gmail with an app password**. Google Calendar connects separately using ThreeStrands’ built-in Calendar sign-in when available or your organization’s OAuth app.
- In **Settings → Organizations**, expand a saved Google setup’s client ID to copy it. The card explains why removal is blocked while accounts use the setup and asks for confirmation before removing an unused one.
- IMAP sync downloads small and medium message bodies in batches instead of one at a time, speeding up initial sync and background mail catch-up.
- IMAP mailbox refreshes process message updates in batches, reducing database contention while you use Mail.
- Mail stays more responsive while several accounts sync and process messages in the background.
- IMAP accounts check for new mail with far less network traffic. On servers that report changes (including Gmail, Fastmail, iCloud, and Dovecot), an unchanged mailbox is skipped and only changed messages are fetched. A large **All Mail** archive is no longer searched in full every 30 seconds.
- IMAP accounts show new Inbox mail before checking older folders. Refresh shares a check that’s already underway, and folder sync can resume after an Inbox update interrupts it.
- IMAP folders and labels load immediately even while mail is syncing in the background, unified search checks multiple accounts at once instead of one after another, and checking server drafts skips unnecessary downloads when nothing has changed.
- IMAP sync stores downloaded message bodies separately so large messages cause less delay when using Mail.
- IMAP accounts now slow down when the mail server says it is busy or limiting requests, instead of retrying every few seconds.
- IMAP accounts now keep one connection ready between actions and check for new mail less often while your server's new-mail notifications are connected, so actions like archiving or marking read are faster and use less network and battery.
- Each assistant in **Inbox Assistants** now shows what its last run cost, and an assistant's settings estimate the monthly cost of running it daily or weekly. Enter your model's price in **Settings → AI Provider** if a cost can't be worked out yet.
- When you search Mail by a contact’s name or email address, the most recent conversations with that person rise to the top, including messages you sent.
- Open conversations, switch mailboxes, and search local mail while IMAP sync saves new messages in the background.
- Meeting summaries now use your name and email address to recognize actions assigned to you by other speakers, focus on major decisions and open questions, and keep other people's actions out of the default list in **Review Follow-through** (with one-click options to include them or promote them to your own tasks).
- Follow-through sections appended to an existing note now start after a horizontal divider and group decisions, actions, and open questions under clear headings when a summary is included.
- Shows your next upcoming meeting in the menu bar alongside an active recording timer, and notifies you with **Record** or **Dismiss** when a scheduled meeting begins or a call starts.
- Prompts you in the menu bar and with a **Stop Recording** / **Keep Recording** notification when a call app closes, a meeting browser tab stops audio, or computer audio goes silent past the meeting's scheduled end.
- Removed the redundant assumed time zone line from meeting scheduling cards, which use the time zone from **Settings → Availability**.
- Added a hover explanation to **Use Automatic Hours** describing how it returns to the automatic profile for the meeting type or account.
- Meeting follow-through summaries now use `##` and `###` headings in dedicated meeting notes and nest items directly under the meeting's bullet in daily notes, with consistent indentation for **Decisions**, **Actions**, and **Open Questions**.
- Open the contact shown in an email’s side panel directly in Contacts to edit their details.
- Import or select a Google sign-in setup while setting up a team or preparing an update. The organization card shows which setups you selected.
- Starting a new meeting recording now pauses any on-device transcription in progress when **Transcribe During Meetings** is turned off, and resumes it automatically after the new recording stops.
- Conversations show their message headers while the reader loads the active message. Expand a collapsed message to load its body.
- Meeting recording controls now live primarily in the macOS menu bar, which shows the live recording timer, microphone and system audio activity, and a shortcut to check System Audio permission when needed.
- Inside the app, an active recording appears as a compact button at the bottom of the sidebar that opens a popover with the meeting title, audio monitors, **Pause**/**Resume**, and **Stop** without shifting your accounts.
- In **Review Follow-through**, decisions and actions now wrap across multiple lines instead of clipping, transcript quotes collapse behind an expandable source toggle, **Re-summarize** sits inline with **Summary**, and the save bar stays visible while scrolling.
- Deleting a snippet, from the snippet picker while writing a message or from **Settings → Snippets**, now asks you to confirm first, and tells you if the snippet couldn't be deleted.
- With Split Inboxes set up, the Inbox and its unread counts load faster in large mailboxes.
- ThreeStrands opens faster with several accounts: your main account checks for mail first, the others follow a moment later (the account you are viewing goes straight away), and older mail is imported one account at a time without slowing down opening a message, searching, sending, or refreshing.
- Archiving, trashing, or marking conversations as spam in quick succession is smoother: the list stays put instead of reloading after each action, and the unread badges update right away.
- In **Settings → Organizations**, see when ThreeStrands last checked for team updates and what the check found. You can also copy the update source and confirm before stopping updates on this device.
- Screen readers now announce which conversations are unread.
- When meetings overlap on your calendar, the menu bar dropdown now offers a **Record** option for each active or starting-soon meeting so you can start recording whichever one you join.
- If an undo can't be saved, Undo stays available so you can try again.

### Fixed
- Pasted outlines and other indented text keep their leading spaces when you send an email.
- Saving meeting summaries, tasks, and links to notes no longer inserts visible backslashes before ordinary currency amounts (such as `$4k–$5k`), ampersand abbreviations followed by punctuation (such as `R&D;`), or unpaired `~`, `=`, and `#` characters.
- Direct emails from someone no longer show a "Different delivery pattern" warning just because you previously confirmed a third-party service that sends with their Reply-To address.
- An account color picked in **Settings → Mail Accounts** is now saved even if you close Settings right after choosing it.
- Switching a Gmail account to IMAP now keeps your app password so mail can start syncing as soon as the switch finishes.
- Replicated sync no longer reports false `null` vs `null` conflicts (such as empty contact phone numbers or other unset fields) when adding a second device to a sync group, and clearing fields like a contact's phone number now syncs reliably across devices.
- A new Split Inbox now appears as a tab right away when you have a single mail account, instead of staying hidden until you clicked the account in the sidebar.
- ThreeStrands no longer freezes for minutes at a time while it checks conversation grouping for a Gmail account connected over IMAP.
- Trying again after a goal couldn't be linked to a task no longer creates a duplicate goal.
- Meeting recap headings in Notes no longer show an internal comment.
- The **IMAP Editing Device** dialog in **Settings → Mail Accounts** now aligns the device information with the heading and gives the device picker and its button their own rows.
- When the mail server temporarily refuses a change, such as marking a message read or archiving it, ThreeStrands now retries it a few times before listing it as a change that couldn't be applied.
- An IMAP account whose saved password is missing, or whose mail server rejects the password, now shows **Needs reconnect** in **Settings → Mail Accounts** so you can enter it again, instead of silently not syncing.
- In **Inbox Assistants**, hovering over an assistant's last run now shows which account it ran on, or all accounts. Running an assistant by hand on one account no longer delays its scheduled run.
- Gmail conversations stay in the Inbox when a refresh omits the Inbox label but still finds the messages there.
- A mail refresh keeps your reply open even if its conversation leaves the Inbox.
- Messages in the Outbox can go out while ThreeStrands is saving an earlier message to Sent or waiting for another account’s mail server.
- **Brief**, **Suggestions**, and inbox previews no longer drop a copied time, option, or line at the end of a reply when it repeats text from an earlier message in the conversation.
- Hovering over a linked image in a message now shows the link pointer cursor instead of the zoom-in cursor.
- When you return to Mail from another workspace, the inbox scrolls the selected conversation into view.
- Menu bar countdowns while transcribing after a recording stops now skip the meeting you just recorded and show your next meeting instead.
- Aligned dropdowns and form controls flush with their labels and surrounding text on macOS.
- Prevented left-aligned tooltips in narrow side panels from clipping past the left edge.
- Notes search shows plain-text excerpts with readable link labels and highlights the matching words.
- In Notes, the **All Notes** and **Starred** tabs line up with the note titles. Pressing <kbd>/</kbd> puts the cursor in the search field so you can start typing right away.
- **Share Team Join Code…** works for teams with a Google sign-in setup.
- In **Settings → AI → Providers**, provider cards now show **API key saved** until a connection test succeeds, switching to **Connection verified** or **Connection failed** based on the test result instead of showing a checkmark while the key is failing.
- Testing a connection for Fireworks, OpenAI, or Anthropic in **Settings → AI → Providers** now verifies the API key directly against the provider's authenticated model list instead of depending on a hardcoded chat model ID, fixing false `404 Not Found` errors on valid Fireworks keys.
- Checking for new mail no longer reloads the open Inbox, unread badges, or label list when a quiet poll or a background folder finishes without changing them.
- Reconnecting a Gmail account in **Settings → Mail Accounts** now finishes as soon as you sign in with Google. It no longer keeps saying **Waiting for Google…** while the account catches up on mail; that catching up continues in the background.
- Typing a time zone in the **Send Later** window no longer replaces the message you're writing with a "Something went wrong" error.
- A sender's name can no longer add formatting or links to your reply when a snippet fills in their first name with `{first_name}`; it is always inserted as plain text.
- Importing a settings file made by an older version no longer resets your drive-time buffer for meeting availability.
- The menu bar shows a **Review** option for every recording that has finished transcribing and is still waiting for review, so you can open them in any order.

## 0.212.0 — 2026-11-28

### New
- Press <kbd>W</kbd> or choose **⋯ → Add to Note…** while reading a conversation to copy a passage of an email, a link to it, and its attachments and images into any note, including an upcoming meeting's note. This replaces **Add to Today's Note**, which is now one of the notes you can pick.
- ThreeStrands for Android lets you write Daily Notes, search and edit notes, and manage tasks offline. Pair it with desktop through an HTTPS S3 sync connector to keep your Notes and Tasks in step.
- **Write Email** on a task in **Today** opens a message that finishes the task once it is sent, and the task then shows which email finished it as **Done by email**. On a check-in, it opens a new message to the contact. After you send or schedule a message, ThreeStrands offers to mark the one task that clearly matches it done, and does nothing until you click **Mark Done**.
- Contacts now include a **Phone** field, searchable in the address book, displayed on contact cards with quick call and copy actions, and preserved across CSV, vCard, Mac Contacts, sync, and encrypted settings transfer.
- **Profile Suggestions → Enhance With AI** can now suggest phone numbers from a contact's emails when the Phone field is empty.
- **Inbox Assistants** in **Agents** help clear aging email with configurable enable/disable controls, age thresholds, and optional daily or weekly schedules. **Stale Reads Summarizer** presents key takeaways and deadlines for older newsletters and long unread messages so you can archive them, save to **Notes**, or create a task; **Expired & Already-Handled Sweeper** flags emails whose dates or follow-ups have passed or whose linked tasks you marked done (with direct **Reopen Task** or **Create Task** options); and **Aging Reply Drafter** prepares review-before-send reply drafts (and gentle check-ins on older threads) for unanswered conversations.
- On macOS, the menu bar now has Settings (⌘,), Check for Updates, new message and event, navigation between views and mailboxes, and message actions such as Reply, Archive, and Snooze, with the usual Edit, Window, and Help menus.
- You can now generate an on-demand, source-cited **Suggested Agenda** in the **Preparation** sidebar panel after enabling **Meeting preparation** in **Settings → AI**, reviewing pre-selected local notes, emails, promises, commitments, and files before anything is sent, and inserting chosen items into your meeting note with **Undo**.
- Each note now has an **Exclude from AI** toggle in **Note Details** (synced across devices and preserved in Markdown export and import) that keeps the note out of AI requests.
- On a Mac, ThreeStrands can record a meeting's microphone and your computer's audio from the menu bar, a meeting's details, or Today, stopping cleanly if your Mac goes to sleep. Turn it on and choose your microphone in **Settings → Meeting Recording → Recording & Menu Bar**; saved audio is compressed after transcription, stays on your Mac, and follows your retention choice.
- With **Offer to Record Meetings** on in **Settings → Meeting Recording → Recording & Menu Bar**, the menu bar shows a three-strands icon that offers the current or upcoming meeting before it begins, badges when a conferencing app or in-meeting browser uses your microphone so unscheduled calls are easy to start, and gently nudges if a recording continues silently after a call ends.
- Recordings are transcribed on your Mac using **Apple On-Device** on macOS 26 and later or downloadable Whisper models (**Whisper Fast** and **Whisper Accurate**) in **Settings → Meeting Recording → Transcription & Vocabulary**, with a **Transcription Language** choice, a **Custom Vocabulary** list supporting comma-separated entry and **Suggest from Sent Mail** (excluding your own name and email signature, with suggestions unselected by default), and a switch in **Transcribe During Meetings** to run during the meeting or only after you stop.
- Optionally turn on **Cloud Transcription** in **Settings → Meeting Recording → Transcription & Vocabulary** (after reviewing the privacy notice) to transcribe or **Re-transcribe with Cloud** from **Show Transcript** using OpenRouter (such as Microsoft's MAI-Transcribe-2 model with remote speaker labels) or an OpenAI-compatible audio provider within your daily AI budget.
- Finished recordings can be reviewed from the menu bar, a meeting's recordings, or **Review Last Recording**: add structured meeting notes, decisions, tasks, actions, and open questions, attach the full Markdown transcript to the note, and default to creating a dedicated meeting note linked from your daily note (including for ad-hoc recordings).
- When an AI provider is configured, you can summarize a recording transcript into scannable topic-grouped meeting notes and grounded suggestions (turning **Include My Notes** on per session for notes not excluded from AI, or enabling automatic summaries and customizing **Summary Instructions** across devices in **Settings → Meeting Recording → Summaries**).
- **Sender Hygiene Advisor**, a fourth assistant in **Agents**, spots senders you keep ignoring or dismiss within a second of opening. It suggests **Unsubscribe**, **Mute…**, a **New Split…**, or **Archive N in Inbox** for that sender. It runs on your computer without an AI provider, and nothing changes until you choose.
- **Mark Spam** now also blocks the sender, so their future mail goes straight to Spam. Blocked senders who stop emailing are forgotten after six months. Review or unblock them in **Settings → Muted Senders**.
  **Not spam** on a conversation in Spam, from its toolbar, the batch actions, the sender warning, or <kbd>!</kbd>, moves it back to the Inbox and unblocks its sender, and **Undo** blocks them again.
- **Stale Reads Digest** is a new Inbox Assistant that rolls unread newsletters and articles older than a week into one list in **Agents**. Clear it all with **Archive All**, or save any item to **Notes**. It works without an AI provider, and with one it writes a one-sentence gist for each email.
- Switch an existing Gmail account to IMAP from **Settings → Mail Accounts**. ThreeStrands keeps your tasks, goals, and account settings, and lets you review which labels to use for your Split Inboxes.
- Drag cards up and down on the task board to put them in your own order, or press Option-↑/↓ (Alt-↑/↓ on Windows and Linux) to move the selected card. Your order syncs across your devices.
- Open **Commitments** in Today’s Planning Inbox to review promises, follow-ups that are due, and possible replies to starred conversations. Open the source, draft a reply, or dismiss a suggestion from its row.
- See today's upcoming meetings (or tomorrow's first meeting when today is free) in the menu bar alongside a countdown for the next meeting, and click any meeting with a call link to join in one click.

### Improved
- **Ask About This Conversation** finds relevant passages in older mail. Choose which accounts to search and open cited messages from the answer.
- **Brief** shows the messages behind its status and next steps. **Reply Assist** identifies the message you’re answering, and **Draft Review** can apply individual edits while preserving formatting.
- Android uses the desktop accent colors and day-to-night backdrop. Daily Notes, Notes, and Tasks have simpler controls, and switching tabs remembers your place.
- Android note previews and checklists are easier to scan. Undo is available after completing a task or moving a note to Trash.
- Inbox Assistant suggestions you leave unanswered now expire on their own, so **Agents** and the Inbox Assistant panel in Mail stay current. They are not suggested again unless new mail arrives in that conversation.
- The Brief no longer shows technical generation details, says which messages it focused on, and its sources no longer repeat lines already in the brief.
- The month in the **Calendars** panel now looks and works like the Notes calendar, with keyboard navigation and a **Jump to Today** button between the month arrows. The **Calendars** and **Goals** panels close when you click outside them or press Escape.
- The shortcut hints under a draft, the shortcut list, and the command palette now show <kbd>⌘ Shift P</kbd> for moving between a draft and the panel beside it, for keyboards where <kbd>F6</kbd> is taken. <kbd>F6</kbd> still works.
- **Done Today** now has a **Meetings** filter listing meetings you set up that day with other people, even when the meeting is later on, including ones you created on the Google Calendar website.
- An event you added from an email now lists that email first under **Conversations**, and **Event Details** has an **Open Source Email** button to jump to it.
- **Switch to Gmail via IMAP** works one device at a time while your devices stay enrolled in Replicated Sync. Shared tasks, goals, snoozes, and Split Inbox rules stay in place. Each device uses the labels you choose for its connection.
- Connect Gmail with an app password from **Settings → Mail Accounts**. ThreeStrands fills in the server settings and lets you review which mailboxes to sync.
- Choose a default sending address and set Reply-To addresses for IMAP accounts.
- ThreeStrands can check Sent Mail after an interrupted send on IMAP accounts where the server keeps its own Sent copy.
- Gmail accounts connected over IMAP use Gmail’s conversation grouping when the server supplies it.
- IMAP label and folder edits keep Split Inboxes linked across your synced devices. Choose the account’s editing device in **Settings → Mail Accounts**.
- Create IMAP folders, rename folder trees, and safely delete individual folders without children from **Settings → Mail Accounts → Manage Folders**. Renames keep their Split Inboxes, and ThreeStrands checks for surviving mail copies before deleting a folder.
- In **Manage Labels**, rename labels stored in IMAP folders or apply and remove labels stored as IMAP keywords when the server supports them.
- Rename or delete Gmail labels from **Manage Labels** when connected over IMAP. Renaming a parent also renames its nested labels and keeps their Split Inboxes. Deleting a parent keeps its nested labels and messages in Gmail, and you can choose a replacement for any Split Inbox that used the deleted label.
- In **Settings → Mail Accounts**, IMAP accounts show clearer Reply-To, Sent folder, and server settings. **Default From address** appears when you have more than one sending address.
- The three-dot menu in **Settings → Mail Accounts** keeps Signature Defaults, sending addresses (for both Gmail and IMAP accounts), and Switch to Gmail via IMAP together.
- Meeting **Preparation** now resolves attendee names from Contacts, displays the calendar invite description, surfaces open promises, shared files, related notes, and carried-over tasks from earlier meetings in the series, promotes multi-attendee threads, and automatically expands attendee mail when no direct threads match.
- **Follow-through** now sits below preparation context before a meeting ends and moves to the top afterward, and **Reserve Prep Time** has been removed.
- In a daily note's sidebar, **Links** now shows the resolved meeting title instead of a bare start time, hides the duplicate **Prepare** button when that meeting is already listed in **Agenda**, and top-aligns row action icons with row content.
- Trust warnings now catch emails whose sender name doesn't match the address they were sent from, and new senders get a closer look, including a "New sender" note on newsletters and other bulk mail.
- **Files** and **Tasks** now keep note attachments and note tasks visible when viewing a single mail account, matching how **Contacts** handles account-independent items.
- The **Agenda** section in a daily note's sidebar now has a calendar filter so you can choose which calendars to show there, remembered until you change it.
- Each meeting in a daily note's **Agenda** now offers a **Prepare** button right next to **Add Note**, so you can open meeting preparation directly from the agenda.
- The **Preparation** sidebar panel now separates the meeting title, time, and attendees into a cleaner summary and moves **Review Follow-through** and **Draft Follow-up** out of the cramped section heading into the **Follow-through** section body.
- When you add recipients, the people you usually email alongside them, marked **Often emailed with**, now appear at the top of the suggestions, ahead of pinned contacts.
- Search now lists the best matches first, with newer mail favored, so a recent email can outrank an older one that mentions your words more often.
- Trusting a sender now remembers the sites their links open, and each time you trust a message it adds any new sites, so a trusted sender no longer warns every time they link somewhere new you've already approved.
- Trust for a sender's link sites now lasts a year from when you last confirmed it, after which the app asks again.
- The "Different delivery pattern" warning now names the new sites or the different address instead of a general message.
- **Drive Time Buffer** is now a single setting under **Settings → Availability → Shared Settings**, used by every profile. If your profiles had different buffers, the largest one is kept.
- **Show More** in the availability card now offers open times on other days, including days after the range, before extra times on days already listed.
- Task board cards now have a status button next to the title. Click it, or right-click the card, to move the task to any column in one step, replacing the per-card move buttons.
- The **Tasks** heading now counts open tasks and always matches the **All** count. Done and cancelled tasks no longer show a due date, and the email icon names the conversation a task came from.
- Task details are tidier. Source conversations and related emails share one **Conversations** list, notes have their own **Notes** section, and **Repeat** is a simple choice of Never, Daily, Weekly, every 2 or 4 weeks, or a custom number of days.
- Search and the view filters now share one row at the top of **Tasks**.
- Navigate Today's **Planning Inbox** from the keyboard: switch filter tabs with <kbd>←</kbd> / <kbd>→</kbd> or <kbd>[</kbd> / <kbd>]</kbd>, move across items with <kbd>j</kbd> / <kbd>k</kbd> or <kbd>↑</kbd> / <kbd>↓</kbd>, clear selection with <kbd>Esc</kbd>, open items with <kbd>Enter</kbd> or their source with <kbd>o</kbd>, complete with <kbd>e</kbd>, schedule with <kbd>s</kbd>, add to today's plan with <kbd>a</kbd>, remove from the plan or dismiss with <kbd>#</kbd>, and jump to quick-add with <kbd>d</kbd>.
- Press <kbd>t</kbd> in **Today** to return to today's date and <kbd>b</kbd> or <kbd>Shift</kbd>+<kbd>N</kbd> to create a new event.
- The sender warning above a message now has a **Mark Spam** button and a tidier layout.

### Fixed
- Aligned the account badge next to the heading in **Inbox Assistants** and matched the spacing between the title and account badge in **Tasks**, **Contacts**, and **Files** to **Inbox**.
- If **Add to Note** fails while creating a meeting note, it tells you when it also couldn't undo the meeting note setup.
- The **Cancel AI Request** button no longer sits flush against the status line above it, such as "Reading the conversation…" under **Availability**.
- ThreeStrands for Android keeps the header and navigation tabs clear of the system bars.
- Long note titles wrap on Android, and the note body and bottom tabs stay within the screen.
- A check-in on Today's plan now shows as done once you email that person that day, without also choosing **Mark Contacted**.
- A check-in marked contacted early in the morning now counts for that day in time zones ahead of UTC.
- Undoing a send no longer moves a repeating follow-up forward; it advances when the message actually leaves.
- Inline embedded images (`data:`) in messages now display directly without showing a false "Images are blocked" notice.
- A single failed outbox item no longer stops scheduled sends for other messages or accounts.
- Exporting notes to a folder now applies macOS quarantine and Windows download marks to exported attachments.
- Join codes in **Settings → Sync** are now hidden like passwords by default with a **Show** / **Hide** toggle and state clearly that a code grants access to your sync history.
- IMAP sync no longer forces a full mailbox re-download when a server omits a mailbox identifier, and stuck changes no longer keep an account polling every 15 seconds.
- The suggestions that appear after typing <kbd>[[</kbd> or <kbd>@</kbd> in a note no longer show empty strips above and below the list, and a long list now scrolls.
- Opening macOS shortcut attachments (`.webloc`, `.inetloc`, `.fileloc`) and Windows launcher or shortcut attachments (`.rdp`, `.searchConnector-ms`, `.theme`, `.website`) now warns and asks for confirmation first, and remote image loading refuses redirects to local or private network addresses.
- If a goal fails to save when you close it, the editor stays open with your changes so you can try again.
- Images in **Notes** retry after sync if they couldn't load the first time.
- Date-only meeting suggestions clear earlier calendar matches when the meeting or date changes and offer **Try Again** if the calendar can't be checked.
- A message with unusual or malformed formatting can no longer crash ThreeStrands or stall mail sync and search.
- Changing how sent messages are saved or scheduling a re-check now preserves unsaved sending address edits.
- A damaged or malicious PDF shared with **Thread Chat** can no longer slow down or crash ThreeStrands. If a PDF cannot be read, asking again about the same file no longer retries it.
- The **Link to…** dialog in Notes now lists each match on one tidy row, with its sender and date underneath, and scrolls instead of cutting off the bottom of the list.
- Selecting **Signature Defaults** or **Switch to Gmail via IMAP** from the Mail Accounts menu opens its dialog on macOS.
- A conversation your mail server can't send right away, such as one with a very large message, no longer disappears from ThreeStrands. It stays where it is and is tried again on the next sync.
- A draft written from an alias on another domain is now removed from your mail server when you delete it, so it no longer comes back as a draft on your other devices.
- Joining a sync group with its recovery phrase can no longer be hijacked by someone who can only write to the group's sync storage. After updating, each device leaves its current sync group, so set sync up again and write down the new group's recovery phrase.
- Older Gmail conversations connected over IMAP now split or merge to match Gmail when ThreeStrands can verify the grouping. Tasks and drafts linked to a message follow that message.
- Breakfast, lunch, dinner, and coffee suggestions now leave your drive time buffer free before and after, even next to virtual meetings.
- Pressing <kbd>d</kbd> or <kbd>Shift</kbd>+<kbd>A</kbd> outside **Mail** no longer acts on the last selected email conversation in the background.
- Tooltips on links inside section labels, such as **Show All** beside the calendar heading, now show in normal text instead of large uppercase letters.

## 0.211.0 — 2026-11-19

### New
- Choose Straitly as an AI provider in **Settings → AI Provider**.
- Cancel AI requests while they run, and set an optional daily estimated spending limit under **Settings → AI Provider**. AI requests now use bounded queues and retries, and show source and generation details in their request history.
- **Review Follow-through** for a meeting from its preparation: write down its decisions and actions, or pick them from its notes, and save them to the meeting's note as tasks, checklist items, or links to tasks you already have. The meeting then shows as reviewed on all your devices, and **Undo** removes what was added.
- **Draft Follow-up** opens a message to the meeting's attendees in the composer, starting from your reviewed decisions and actions. Opening it again resumes the same draft, and nothing is sent until you send it.
- **Prepare** for a meeting from its details in **Calendar**, an agenda, **Today**, the command palette, or by pressing <kbd>p</kbd>. Preparation shows that meeting's notes, notes from earlier meetings in its series, mail likely about the meeting, and open commitments, each one click from its source, with **Back to Meeting** to return. It reads only what is on your computer and changes nothing; <kbd>Escape</kbd> closes it.
- **Today**'s agenda says what is ready for each meeting still ahead. Choosing a meeting shows its preparation beside the agenda, and the arrow keys move to the next or previous meeting. **Reserve Prep Time** adds a "Prepare for" task under the meeting in that day's note.
- Star notes from the list or the open note to keep them in an automatic **Starred** tab. Use Tab and Shift+Tab to switch between **All Notes** and **Starred**.
- Link a task from any note by typing **@** and its name, and start a note about a task with **Add Note** in its details.
- **Today** now has a simpler **Planning Inbox** on the left and a larger **Agenda** on the right. Filter one list with **All**, **Tasks**, **Emails**, and **Contacts**; note and goal tasks appear under Tasks, and scheduled items move to the calendar without completing their source.
- Today's schedule opens on your working hours and dims finished and declined meetings. Use a meeting’s note icon to open its notes or start an entry in its daily note, then prepare alongside the note editor.
- **Settings → Appearance → Today Backdrop** adds an optional sky in a header aligned with Today's panels, with a matching tint in the side gutters and between panels that fades down the page: daytime from 6 am, twilight from 6 pm, and a gentle navy night sky with stars from 9 pm. The moon stays fully visible with the sky showing through its crescent, header text stays legible, and a lighter blue night tint surrounds the cards; the backdrop is off by default and stays on this computer.

### Improved
- Clicking the selected account in the sidebar now opens its mail. Switching accounts is easier to spot, with a clearer highlight and the account name shown in Today, Files, Contacts, Tasks and Agents.
- Model prices are now filled in from OpenRouter's and Straitly's model lists, so you no longer have to type them. You can still change them.
- **Draft Reply** now uses the sending account’s **Writing Profile**, shown alongside the email context before you generate.
- In **Settings → AI Provider**, **Reasoning Model** now sits under **Connection**, just above **Test Connection**. Switching providers clears the old provider's model names, so the new provider's default model is used until you choose another.
- **Settings → AI Provider** now shows recent Activity in columns for the conversation, date, provider and model, messages, and tokens. The daily budget controls and request history have clearer spacing.
- Time you booked for a task on **Today** now shows a task button that opens the task, and the event's details in **Calendar** link back to the task too.
- **Calendar**'s **Open tasks** now lists open tasks from your notes, so you can drag them onto the week to block time or check them off there.
- Briefs lead with the immediate request or current situation and keep supporting facts short, without repeating deadlines or requests. Earlier context is folded away, and message coverage and generation details sit together in a quiet footer.
- While you write, the line under the draft now shows the shortcuts for showing or hiding the calendar and moving to the context panel, and the **Command Palette** lists commands you can use right now above ones that are unavailable, so searching "toggle" from a draft finds **Show / Hide Calendar**.
- Event deletion confirmations now show the question, explanation, and actions on separate rows, with more space below the event title and clearer **Cancel** and **Delete event** buttons.
- When you create or edit an event, the start and end times now show AM or PM, such as "10:00 AM". You can still type 24-hour times like "14:30".
- In the calendar sidebar's event details, the edit, delete, and close buttons stay beside the first line of a long event title.
- An event's **Files** in **Calendar** no longer list its calendar invitation files, since the event is already open. Invitations you've starred still appear.
- Mail uses less memory when showing photo attachments and keeping Drafts and Outbox up to date.
- Pull down at the top of the mail list to check the server for new mail in the selected account. In All accounts, pulling refreshes every connected account.
- Meeting suggestions keep Edit in the card menu to reduce clutter. New suggestions better distinguish booking links from calendar invitations awaiting acceptance. When an email clearly supplies a booking link, **Open booking page** takes priority, with **Offer my own times** available as a secondary option.
- Assumed meeting time zones use a shorter label, with the explanation available on hover and keyboard focus.
- After opening a contact from a note, press Escape to return to the note with your Notes search preserved.
- In the Notes sidebar, today is marked with a quiet outline so it no longer looks like the selected day, and the **Links** section is always shown with an **Add link** button for contacts, conversations, tasks, and events.
- Created, Updated, and Trashed times in a note's details now read "Today at…" or "Yesterday at…" for recent notes.
- Notes search now has a compact **Include Trash** icon inside the search field, matching the scope toggle in Mail.
- Notes search now opens with **/** and closes with Escape, while an active search stays available when you return to Notes.
- Use <kbd>⌘/Ctrl + Shift + V</kbd> to paste without formatting in messages, notes, and signatures. Ordinary paste keeps its existing behavior.
- Selecting text in Notes now shows formatting shortcuts at the bottom, matching the email composer. Both editors offer **Clear Formatting** (<kbd>⌘/Ctrl + &#92;</kbd>) and **Normal Text** (<kbd>⌘/Ctrl + 0</kbd>), with Clear Formatting taking priority over Strikethrough when space is limited.
- The proposed-times card in **Availability** now shows one line, "Times in Eastern Time", instead of a timezone menu. Choose **Change** to pick another zone; the zone you pick is remembered for that sender, so their next email is read in it automatically.
- Email recipient pills leave less space between the address and the remove icon, keeping long addresses closer to the ×.
- The task editor puts **Type** and **Due** side by side, leaving more room for notes.
- The task editor's free-text field is now called **Description**, matching task details.
- **That day** now uses the Event card's colored agenda layout, with the invitation's time shown among nearby meetings and conflicts marked on their cards. Choose **Show Full Day** to see the rest of the day's events, or click an event to open it.
- Meetings that start well after another has begun now sit on top of it instead of squeezing it, so long meetings keep their full width and readable titles in **Today** and **Calendar**.
- **Today**'s day view no longer repeats the date or adds a timezone row above the schedule, and shows a small button when meetings are scrolled out of view above or below, such as evening meetings.
- Read and write daily notes alongside your Planning Inbox in Today, showing Agenda or Daily Note for the selected date. Switch between them with <kbd>Tab</kbd> or <kbd>Shift+Tab</kbd>, or click the hint on the right beside the date controls; while writing, press <kbd>Escape</kbd> first.
- Add tasks and events directly from Today, and use the schedule arrows or <kbd>-</kbd> and <kbd>=</kbd> to browse other days. The left-aligned date controls stay in place on every day, while the Planning Inbox stays on today’s work.
- Today’s columns use more of the window, and a **Done** card under the Planning Inbox shows the tasks you finished, emails you sent, notes you created, and starred notes you edited on the day the schedule shows, where you can reopen a task. Today keeps the day you picked until midnight. Check off an email suggestion to record a completed task while keeping the email unchanged.
  Completing an item briefly carries its checked title into **Done Today**, with a highlight when the destination is hidden and a motion-free cue when reduced motion is enabled.
  The card keeps a fixed height when switching filters, with scrolling for longer lists so its tabs stay in place, and it no longer flickers to a loading message while Today refreshes in the background.
- Drag an item from the **Planning Inbox** onto **Today’s Schedule** to book time for it, on today or a future day you browse to with the schedule arrows. A small label follows the pointer while you drag, and Escape cancels.
- **Today's Schedule** no longer lists your working location as an event, so it doesn't take up the timeline or count as a meeting.
- On **Today**, add a task by typing it into the **Add a task** field at the end of the list, and create an event by clicking or dragging on the schedule or with the **+** button beside the date controls.
- **Today** gives the task list more room, hides task actions until you point at a task, and marks overdue dates. The **Agenda** has a uniform background, all three card headings have matching icons, and task outlines are softer.
- Today's **Plan** column lines up on a single left edge, with larger empty-state text and a clearer underline on the selected source tab.
- When the selected source on Today is empty, the cards borrowed from the next source now read "Meanwhile, from…", show their real count, and offer **Show all** to switch to that source.
- Pull down to refresh Today, a Calendar agenda, the Tasks list, or the Notes list, with progress shown while fresh data loads. Refresh keeps your account, filters, selection, and unfinished edits in place.

### Fixed
- With a daily AI spending limit set, OpenRouter requests no longer fail asking for model prices.
- AI replies and analyses no longer appear complete when the provider stops at its output limit. Private AI response text is excluded from diagnostic logs.
- **Test Connection** no longer reports that the model ran out of output space when you use a reasoning model. The test now passes once the provider accepts the endpoint, key, and model.
- Refreshing a Brief keeps the existing text visible with one updating status and a compact Cancel control beside it, without claiming an older brief covers the latest mail.
- In a contact's **Emails** field, the "Add another address" prompt moves to its own line instead of being cut off when the contact has several addresses, and the addresses no longer sit against the field's top edge.
- Meetings added to a daily note now appear in time order, keeping nested notes with their meeting.
- Long attendee summaries in event details wrap while keeping the expand arrow aligned with the first line at the right edge.
- Switching accounts with Command+1, Command+2, and the other account shortcuts now keeps your current view open, including Today, Calendar, Contacts, Tasks, Notes, and Files. Account icons and All accounts follow the same behavior.
- In a Brief's proposed times, each time's status and "From the email" line up under the time again instead of under its checkbox.
- The website’s changelog now wraps release notes correctly without horizontal scrolling.
- Leaving a reply to check another conversation now keeps its saved draft available to resume in Split Inboxes, with reliable navigation to Drafts afterward.
- Drafts use the available writing space, keeping quote and writing tools at the bottom instead of midway through an empty area.
- Conversations containing a very long link, such as an Outlook meeting poll, now open right away instead of freezing the window for several seconds, including when you return to **Mail** from another view.
- Opening a meeting's note from Today, Calendar, or an agenda now opens its backlinked meeting note when available, including notes created previously. The daily-note entry remains the fallback when there is no meeting note.
- Editing a meeting suggestion now accepts participant names as well as email addresses, without showing an email-address error for names extracted from the conversation.
- Meeting suggestions show “Time not specified” when the extracted timing contains only punctuation, while keeping the source email evidence available to expand.
- Pasting formatted content from Google Docs into Notes preserves headings, paragraphs, lists, bold, and italic text instead of merging blocks and showing stray Markdown symbols.
- Carried, deferred, and dropped items in a daily note's plan, and meeting follow-through lines, no longer show hidden notes at the end of the line while you edit, and the rest of the line, such as a link, now displays normally.
- The **That Day** section beside a meeting invitation, and the day preview under an offered time, now use the context panel's text sizes, and its date line no longer spreads the date, location, and free time across the row.
- Meeting preparation now receives keyboard focus when opened, returns focus to its event link when closed, and leaves Escape available when its saved session is not visible. Today’s filter buttons and labels follow the app’s shared typography and capitalization.
- Today’s schedule keeps its rounded border visible at the bottom corners. The **Contacts** filter tells you when you are up to date with your keep-in-touch goals.
- The add button on Today's plan cards now lines up with the card's title and sits centered in its highlight.
- **Today** no longer repeats your account address when you have only one account, says "3 need a reply" instead of "3 needs a reply", shows every suggested task instead of hiding one behind a link, writes meeting times the same way everywhere, and no longer leaves a stray dot after tomorrow's date.
- Promises in **Today → You said you would** stay out of the list after you turn them into a task, even after that task is completed or cancelled and you reopen the app.
- Tasks created from **You said you would** now use **Action**. Replies no longer automatically complete **Follow Up** tasks; automatic completion applies only to **Waiting for Reply**.
- Pressing Escape in an input field now releases focus so you can use keyboard shortcuts again. Existing Escape actions, such as closing suggestions or dialogs, still take priority.

## 0.210.0 — 2026-11-12

### New
- **Notes** now has a calendar at the top of its side panel. Choose any day to open its daily note; a dot marks each day you've written in. On a daily note, the panel also lists that day's events, and **Add Note** on one adds the meeting to the note you're reading.
- Step through daily notes with the arrows beside the date, or with <kbd>-</kbd> and <kbd>=</kbd>, as in **Calendar**. <kbd>t</kbd> opens today's note.
- When you open an invitation, the panel beside the conversation shows **That day**: everything else on your calendar that day, whether the invitation's time is free, and which events it overlaps. Your Google Calendar working location, such as *Office*, appears once beside the date rather than as an event. Pressing **t** now opens the schedule on the invitation's day instead of today.

### Improved
- **Availability** is now its own group in Settings, with separate pages for **Profiles**, **Account Defaults**, and **Meeting Types**. Profiles lists each profile's hours at a glance and marks the default, keeps timezone and slot increment under **Shared Settings**, and calls working hours **Available Hours**. Meeting Types has an **Edit Profile** link to change a profile's hours.
- Choose 75 minutes as the default meeting duration in **Settings → Availability**.
- **Edit Event** now makes recurring-event edits explicit as applying to one occurrence, shows times in a selectable time zone, and groups scheduling controls with the meeting duration. Larger guest lists collapse into a compact summary, and event time fields offer quarter-hour suggestions while accepting exact typed times.
- Click **Import Note** beside **New Note** to add a Markdown file and open it for writing. Notes with the same title get a numbered name, so your existing notes are kept.
- **Calendar** and the schedule beside your mail show your Google Calendar working location, such as *Office* or *Home*, as a place marker above the day's all-day events instead of as an event, once even when several calendars share it. A location set for part of a day appears there with its hours rather than as a block of time.
- Recipient suggestions prefer people you have recently emailed more than once
  together with several of the addresses already on the message, not only
  people you email often with each of them separately. When you add members to
  a group, a member's several addresses count as one person, so someone you
  email only with that member is no longer ranked as if they knew two.
- The mail search box has more room, with saved-search buttons aligned closer to the right edge of the email cards.
- Associate availability profiles with lunch, breakfast, dinner, or coffee invitations in **Settings → Availability → Meeting Types**. Find Availability uses those hours and shows the selected profile above the time controls, with a choice to change it for the conversation or draft.
- A note's text now starts closer under its title, so the two read as one page.
- Notes now uses the same shortcuts as email for fixed-width text, quotes, and code blocks, alongside its existing bold, italic, link, and list shortcuts.
- Select recipient badges in **To**, **Cc**, or **Bcc** by clicking them, with the arrow keys, or with <kbd>⌘/Ctrl + a</kbd>, then cut, copy, paste, delete, or drag them between fields together.
- Drag the right edge of the note list in **Notes** to make it wider or narrower, as you can with the lists in **Mail** and **Contacts**.
- Every **Settings** page now has the same layout: it opens with a section heading at the same spacing, and its explanations use the same text size.
- The side panel in **Mail**, **Contacts**, **Notes**, **Files**, **Tasks**, and **Calendar** now resizes from its left edge. Drag it past that edge to hide it, or press <kbd>&#92;</kbd>; the button on its edge, or <kbd>&#92;</kbd> again, brings it back. Each view remembers whether you hid it, and the width you choose applies everywhere.
- Suggested and proposed meeting times now show the day around them on your
  calendar, including short-break warnings, so you can see what you have before
  and after without opening Calendar.

### Fixed
- Removing a mail account now deletes everything ThreeStrands kept for it on your computer, including its drafts, messages waiting in the **Outbox**, attachments you opened, and older backup copies of your mail. **Remove on all devices** clears the same from your other devices.
- Clicking the message body shows the text cursor, including right after attaching a file.
- Event details now offers **Open Note** when the meeting already has a linked note. Calendar note actions open that note instead of offering to add the meeting again.
- Names, email addresses, and subjects that **Add Note**, **Add to Note**, and contact links write into a note no longer show stray backslashes, such as `kim\.peters@example\.org`.
- Pasting formatted text from an email or web page into a note no longer leaves codes such as `&#x20;` and `&#xA0;` where spaces were.
- **Backlinks** in Notes now show the linking line as you'd read it, such as "3:00 pm met with Dana for OA Monthly", instead of its raw link text.
- In **Settings**, the "Changes save automatically" note and the **Help** link now line up at the top of each page.
- Emails that set a background image on a table or table cell, such as a photo behind a "Help center" panel, now show that image when you load images, as other mail apps do.

## 0.209.0 — 2026-11-10

### New
- **Add Note** on a calendar event, in **Calendar** and **Today**, writes a line about the meeting under **Meetings** in that day's note, linking the event and each attendee's contact. Check **Create backlinked note** to also link a note named after the meeting, which every later meeting with that name shares. A contact's details now list the notes that mention them.
- In Notes, type `@` to find and link a contact or email conversation by name, address, subject, or participant. Contact links open the contact record, conversation links open the email, and `[[` remains the shortcut for linking notes.

### Improved
- A **Brief** no longer suggests adding an event that's already on your calendar under another name. When someone from the conversation is on a calendar event at the same time, the suggestion shrinks to one line with **Open in Calendar**, and it stops warning that your own meeting conflicts. Briefs also stop suggesting tasks to accept or decline an invitation, since you answer those from your calendar.
- Notes keeps your search, search scope, and selected note when you switch workspaces. Its search field now matches Mail, with a magnifying glass and the <kbd>/</kbd> shortcut; <kbd>Enter</kbd> returns to the results while keeping your search, and <kbd>Escape</kbd> clears it and returns to navigation.
- Notes search excludes Trash by default, offers **Include Trash**, and searches only trashed notes while you are in **Trash**.
- Note Details gives checklist text more room, shows unfinished items first, and groups completed items behind a count. Use an item’s menu to read its full text or convert between a checklist and a Task.
- The Notes details panel has a matching header icon, a compact action for adding links, and quieter timestamps below related content. Link and completion labels line up with checklist text.
- An event's details in **Calendar** now list, under **Series notes**, the notes from every other meeting in its recurring series, newest first, alongside the notes for that day's meeting.
- **Link to…** now offers contacts alongside conversations, tasks, and events.
- The command palette (<kbd>⌘K</kbd>) now finds your notes too: matching notes are listed below the commands, and choosing one opens it in **Notes**.
- In **Notes**, <kbd>Space</kbd> and <kbd>Shift</kbd>+<kbd>Space</kbd> page through the open note, as they do for a message, and <kbd>Enter</kbd> starts writing in it.
- Use <kbd>↑</kbd> and <kbd>↓</kbd> to switch between notes even when the note list is not focused. Arrow keys still move the cursor while editing.
- The side panel now opens with the name of the person you're reading or writing to, with their role and company (or their email address) and any notes you saved. **Find Times** and **Delegate Work…** sit right below.
- **Recent emails** now comes before **Files**, subjects drop their "Re:" and "Fwd:" markers, and lists show up to five items before **Show more**. Item counts in section headings no longer look like keyboard shortcuts.
- A file's **Show email** and star buttons now appear when you point at the file. A starred file keeps its star.

### Fixed
- Due dates on suggested tasks now read like the rest of your tasks, such as "Tomorrow, 11:00 AM", instead of showing raw dates and times.
- **Suggestions** now have their own section below **Brief** in the side panel, with **Get Suggestions** on its heading. Collapsing **Brief** folds just the brief, and each section remembers whether it is collapsed.
- Wide emails now fit the reader automatically without horizontal scrolling or clipped content, including when Email Zoom is enlarged.
- Note titles and text stay in place when switching between empty and saved daily notes.

## 0.208.0 — 2026-11-09

### New
- Add conversations to today's note and link notes to conversations, tasks, and calendar events, with links back to your notes in each item's context. Round tasks in notes appear in **Tasks** and can be checked in either place; square checklists stay in their notes.
- **Notes** (<kbd>4</kbd>) keeps a note for each day and notes of your own, formatted as you write in Markdown, linked with `[[Title]]` (each note lists the notes that link to it), saved as you type, holding pictures and files you paste or drag in (which **Files** lists too), kept in Trash until you delete them, and imported from a Reflect folder or exported to a folder of Markdown files from **Settings → Notes**. With cross-device sync on, notes reach your other devices, and a note changed on two devices at once lets you compare the versions and choose; update every device before you start writing.
- Save a mail search with a name, one account or All accounts, **Inbox Only**, and quick filters, then open it as a tab alongside your Split Inboxes without routing mail out of Main. Create, rename, edit, reorder, or delete saved views in **Settings → Split Inboxes**; existing saved searches appear automatically and stay on this computer.

### Improved
- Dates in Mail, contact history, and Files now use consistent month and day labels, with the year included for older dates. File date filters always show the year, while detail timestamps retain the time.
- Formatted emails now use the same line spacing as other mail clients unless the sender sets their own, so short notes and signatures are no longer spread out. Plain-text emails keep their current spacing.
- Create and apply labels directly from **Manage Labels** on Gmail IMAP accounts, including nested and non-English names.
- Mail search leaves more room for your query with compact Inbox and Clear controls. Save Search now sits beside Saved searches outside the input.
- Get Brief now lines up with Find Times when the conversation actions wrap onto another row, with matching icon sizes.
- The view shortcuts follow the sidebar order: <kbd>5</kbd> now opens Contacts, <kbd>6</kbd> Files, and <kbd>7</kbd> Agents.
- Mail search now shows up to five entries under **Recent searches** and remembers searches you submit, save, or use to open a conversation, rather than recording unfinished typing when focus moves away. The close button sits closer to the search box’s right edge.
- The sidebar is easier to scan, with more space below Compose and a smaller gap before Files and Agents.
- Dialog titles, buttons, and commands now use the same name and capitalization for the same action. For example, scheduling uses **Send Later** throughout, retry buttons all say **Try Again**, and the command palette lists **New Event** and **New Group** under the names the toolbars show.
- Keyboard shortcuts now look the same everywhere in the app, written the way your platform writes them: ⇧⌘L on a Mac, Ctrl+Shift+L on Windows and Linux.
- Status notices, the Outbox batch actions, and the names screen readers announce for icon-only buttons now use consistent punctuation and capitalization.

### Fixed
- Emails written in Outlook or Word no longer show extra blank space between lines or paragraphs. Their paragraph spacing, text sizes, and table padding now appear as the sender set them.
- Composing an email now highlights the pencil icon. Sidebar navigation works while composing and saves your draft before switching views.
- Editing a note’s title now pauses pending automatic saves, so unfinished names do not get saved or rewrite links in other notes. Leaving the title still saves the completed rename, including when a body save is already in progress.
- Exporting and importing Notes now preserves note titles and the links between them, including titles with special characters or long Unicode text. A leading heading stays in the note when the file has an explicit title.
- Returning to Notes now restores the last note you opened, even after opening a note from Files or jumping to today’s note.
- Notes created with the same title on different devices now receive distinct, consistent titles after syncing. Both notes remain available to open, edit, and link to.
- Icon buttons now come in two consistent sizes, so controls such as the search bar's buttons, account reorder arrows, and **Find a Time**'s week arrows match the buttons around them.
- IMAP accounts with native labels now correctly recognize label names containing quotation marks or backslashes.
- Counts of one now read naturally, such as "1 draft", "1 conversation", and "Imported 1 contact".

## 0.207.1 — 2026-11-06

### Improved
- Adding an event from an email's Brief now picks the primary calendar of the account the email arrived on, instead of a calendar from another account. In **New event**, the **Calendar** list shows each account's primary calendar at the top, apart from the rest.
- As you type a **Location** for a new or edited event, ThreeStrands suggests places from your other calendar events, most-used first. Choose one with the arrow keys and Return, or keep typing your own.
- IMAP search now includes archived mail in All Mail and messages stored only in user folders. On servers with label-based archiving, archiving preserves other labels and no longer requires a separate Archive mailbox.
- Gmail IMAP accounts can now apply and remove existing labels while preserving other labels and keeping messages in All Mail.
- New event and Edit event place **All day** beside the start and end fields, with the checkbox and label together on one line. Dates now open a calendar styled to match the app, with separate time controls.
- **Invite People** on new and edited events now suggests people the way compose does: ranked by how often you email them, with the people you usually email alongside those already invited shown first, marked **Often emailed with**.
- Saved contacts now come before people who are only in your mail history when you type a name, whether you're writing an email or inviting people to an event. They're also found by the name you saved them under, even if their emails use a different one.
- **Settings → Reading & Triage** now lets you choose to mark conversations read **Immediately**, **After a Delay**, or **Never** when you open them. With **Never**, conversations stay unread until you mark them read yourself.
- **Settings → Reading & Triage** can also mark conversations read when you move them to Trash or snooze them, bring snoozed conversations back as unread, and choose whether archiving opens the next older conversation, the next newer one, or returns to the list.

## 0.207.0 — 2026-11-06

### New
- **Settings → Reading & Triage** brings together when conversations are marked read, including a new option to mark them read when archiving, even without opening them. The archive option starts off, and the reading delay has moved here from Appearance.

### Improved
- **Settings → Diagnostics** shows a failed Gmail sync as one readable line with the error code and Google's message, instead of the raw reply. A failed sync attempt, which clears once the next sync succeeds, no longer counts as an item to review.
- Web research setup has moved from a separate dialog in **Agents** to **Settings → Web Research**. It now shows what is still needed before research can start, and lets you save each key on its own. It no longer asks you to record a storage agreement.
- **Agents** replaces the "Delegated work enabled" checkbox with **Pause All**. While work is paused, a notice says how many tasks are waiting, and **Resume All** restarts only the tasks it paused.
- **Settings** groups its Workflow sections by task: incoming mail first, then writing, then scheduling.

### Fixed
- Logos and other images in emails no longer look squashed or stretched. Small logos keep the size the sender chose, and images that have to shrink to fit the reading pane keep their shape.
- Gmail accounts no longer run into Gmail's per-minute usage limit while syncing, opening messages, and saving drafts at the same time. When Gmail does report the limit, ThreeStrands now pauses that account's requests until the limit resets instead of retrying until sync fails.
  When the same account is signed in on several computers, each one slows down after Gmail reports the limit and speeds back up gradually, so they share the limit instead of taking turns failing.
- IMAP messages with reused sender message IDs stay separate when the server supplies unique identifiers. Their identities remain stable across folder copies, moves, and reconnects.
- Very long conversations that go over ThreeStrands' size or message limit now keep their newest messages and leave out the oldest, instead of cutting off the latest replies.
- **Settings → Diagnostics** lists the messages left out of each conversation as one entry with a count, and no longer shows them as new every time the conversation syncs again.
- A new message started from **All accounts** now keeps the sending account you last used, instead of switching back to your first account whenever ThreeStrands checks for mail.

## 0.205.0 — 2026-11-06

### New
- Starred conversations now appear in an automatic **Starred** inbox tab, including read and archived mail, so follow-ups stay easy to find. The tab hides when empty; you can turn it off in **Settings → Split Inboxes**.
- Delegate read-only web research in **Agents** with separately configured Anthropic and Exa keys: review public search subjects, answer questions, discuss findings, and save report revisions with sources. Research has shared usage limits and explicit data-sharing choices; the local demonstration remains available without external requests.
- When an email offers meeting times, check one and choose **Accept & Add to Calendar**: the new event opens already filled in from the meeting suggestion, and once you save it, a reply confirming the time is drafted for you. The meeting suggestion now points you to **Availability** instead of offering to add an event with no time.

### Improved
- A conversation's **Brief** now starts with where things stand and whose move it is, and ends with what it would take to wrap it up, such as a fix to confirm or a workaround to undo. It calls you "you" even when others mention you by name, leaves out requests someone already answered, and says when a conversation has gone quiet for a few days.
- Meeting suggestions offer times spread across the whole range, mixing mornings and afternoons, instead of the first few days. When the email names days, such as "Tuesday or Thursday", only those days are offered, with **Show All Days** to see the rest. You can change the meeting length beside **Mornings** and **Afternoons**, the reply button counts the times you picked, and **Remind Me** in the ⋯ menu adds a task, due tomorrow, to send times later. Coming back to a conversation shows its times right away, with the ones you picked, instead of checking your calendar again from scratch.
- Suggestions are easier to act on: a suggestion that may be wrong says what to check, such as "Length not stated", and a meeting no longer comes with a second task that asks for the same thing. While a brief is being prepared, the panel says "Looking for suggestions…" instead of showing a button that soon disappears. **Suggested** can be collapsed on its own.
- Primary buttons now use a solid fill, so the main action in a dialog or card stands out in every theme and accent color.
- Check something while you write: when you leave a draft to read another conversation, **Return to Draft** appears above it, and <kbd>g</kbd> then <kbd>c</kbd> takes you back to the draft from anywhere. Press <kbd>⌘/Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> while writing to show your calendar beside the draft.
- Agents now uses consistent text sizes, clearer form grouping, and aligned controls.
- The mail search box leaves more room for your search: the / hint only shows while search is idle, and the Inbox Only filter shrinks to an icon until you turn it on.
- Click an event's address in event details, invitation cards, or meeting suggestions to open it in Google Maps.
- In **Find Times**, click an offered time to see that day below it: the meetings just before and after, each as its own card, where they are, and how much free time is between them. Times with no break, or a short one, beside another meeting are marked **Back-to-back** or **Short break** before you open the day. Use the checkbox beside each time to choose which ones to offer.
- When an email offers meeting times, each one has a checkbox for choosing it, and timezones go by familiar names such as Eastern Time (ET). If the email doesn't say how long the meeting is, your usual length is assumed and can be changed, so the times can still be offered. Times written together, such as "Monday at 2:00 or 3:00 pm", both keep their day and AM/PM.
- **Show 3 More** replaces **Show More**, and adds more times from the same search. **Search Again** is replaced by a **Re-read** link beside the explanation, shown only after the conversation or your draft changes, since reading the same conversation again would find the same times.

### Fixed
- Meeting suggestions name you as "you" among the people, even when the email lists you by name, and no longer warn that the day and time aren't chosen when picking them is what the card is for.
- Restarting ThreeStrands now keeps messages expanded or collapsed as you left them and restores the focused email in the conversation.
- Pressing <kbd>Tab</kbd> after choosing recipients in **To**, **Cc**, or **Bcc** now moves to the next field, instead of losing your place when contact suggestions were showing.
- Adding a suggested event whose time is unknown now keeps its date and asks you to enter times, instead of selecting **All day**.
- After adding an event from an email to your calendar, press Escape to return to the email and continue processing your inbox.
- Pasting a copied email link into an email address field now removes `mailto:` and link parameters.
- Email images now load when their server sends a malformed content type, including signature dividers that previously appeared as alt text.
- Returning to Mail from Contacts or another workspace now restores your place in a long email.
- Long emails now scroll as one continuous message while composing, keeping the last line readable and the signature directly after your text.

## 0.194.2 — 2026-11-01

### New
- Recipient suggestions now prioritize people you often email together after you select someone. The same suggestions help you add members to contact groups, using email history kept on this device.
- Groups now show **Recent Emails** with their current members, including sent messages. Open a conversation from the sidebar to find other people you may want to add.
- Connect selected Mac address books from **Contacts → Manage Contacts… → Mac Contacts…** to browse people and suggest recipients. Access is read-only, and disconnecting keeps profiles you deliberately saved in ThreeStrands.
- Send from verified Gmail aliases using the composer’s single compact **From** menu, alongside your other accounts. New messages use your Gmail default, replies use the address the message was sent to, and **Settings → Mail Accounts → Sending Addresses** lets you refresh your list after changing it in Gmail. Accounts with only their primary sending address show a compact **Aliases…** action; accounts with aliases show the full list, with default and reply-to details underneath.
- Snooze conversations until later with **h** (Remind Me), then find them in **Snoozed** to reschedule or return them to Inbox. Snoozed mail leaves Inbox in your other mail apps too, and returns when ThreeStrands is running and connected, or when a new reply arrives.
- **Settings → Diagnostics** now shows recent AI rejection reasons, provider and model details, and request references, and lets you open the application logs folder. You can temporarily capture rejected scheduling values for troubleshooting on the affected device.

### Improved
- **Groups → Add Members** now keeps contact names, addresses, and shorter suggestions together in readable rows. Search and actions stay visible while you browse, with clear selection checks and full suggestion details available from the keyboard.
- Contacts remembers your selected person separately in **All Contacts** and **Keep in Touch**, plus your selected group in **Groups**, when you return from Mail.
- Press **b** in Mail or Calendar to create an event, matching Superhuman. Calendar also keeps its existing **Shift+N** shortcut.
- Hidden AI suggestions now say they couldn’t be verified, with an expandable explanation covering invalid scheduling data as well as unmatched evidence.

### Fixed
- New messages use the account whose mailbox you are viewing instead of always falling back to the default account.
- Active mail searches keep their search controls visible, and returning from Contacts or another view restores focus to the search box. A **Close Search** button lets you clear the filter and return to your inbox.
- Meeting suggestions in Brief are less likely to be hidden because of invalid date or timezone formatting.
- Links wrapped by Google or Microsoft Safe Links no longer trigger a link-text mismatch warning when the embedded destination matches the displayed site. Checks for misleading or suspicious destinations still apply, and clicking keeps the original wrapped link.

## 0.188.3 — 2026-10-30

### New
- Events in the weekly calendar now show their location inside the event block. Short meetings keep it inline, while longer meetings show it below the title.

### Improved
- In **Calendar**, it's easier to tell when some accounts are hidden. The header says how many accounts are showing, such as *1 of 3 accounts*, instead of naming them as if you'd switched to one, and the **Calendars** button shows the same count. **Show All** in the calendar list turns each hidden account's primary calendar back on without turning on every other calendar. The schedule beside your mail (**t**) uses the same wording and offers the same **Show All**.
- In a smaller window, Mail gives the open conversation the room. The panel beside it slides over from the right when you need it: use the panel button at the end of the conversation's toolbar, or anything that shows something there, such as getting a brief or pressing **t** for the schedule. Click back into the conversation or press Escape to put it away. The inbox list also narrows with the window instead of keeping the width you set in a larger one.

### Fixed
- Closing an untouched **Reply**, **Reply All**, or **Forward** now removes the draft instead of leaving it in Drafts. Your writing, header changes, and added attachments still keep the draft.
- Meeting invitations no longer list themselves as scheduling conflicts, including recurring meetings and copies on another calendar.
- Picking an account in the sidebar, or with <kbd>⌘/Ctrl + 1</kbd> through <kbd>⌘/Ctrl + 9</kbd> and <kbd>⌘/Ctrl + 0</kbd>, now always takes you to that account's mail, even from Calendar, Today, or another view. Before, it only filtered the view you were in, so in Calendar it seemed to do nothing.
- **Event Details** now gives the **Reschedule** button more space below the event information. The Edit and Delete button tooltips stay inside the right edge of the window.
- A long reply written below a conversation no longer pushes **Send** out of view. As the reply grows, or while Draft Review is open, the conversation scrolls to keep the bottom of the reply showing.

## 0.186.0 — 2026-10-29

### Improved
- The search box in **Files** now also matches who sent a file, by name or email address, so you can find an attachment when you remember the sender but not the filename.

## 0.185.0 — 2026-10-29

### New
- Check off a task in **Open tasks** beside the calendar week to mark it done. It stays a moment, struck through, so you can uncheck it, and **Undo** in the message that follows brings it back. Dragging a task onto the week still books time for it.

## 0.184.0 — 2026-10-29

### New
- IMAP accounts now receive inbox updates as the server announces them, with automatic reconnection and regular checks when live updates are unavailable.

### Improved
- Mail now checks for updates every 30 seconds while the app is active, and gradually checks less often in the background.
- Open calendars and agendas now refresh every 30 seconds and when you return to the app, so changes made in Google Calendar appear automatically. Your events stay visible while refreshing, and automatic checks pause while the app is in the background.

## 0.183.1 — 2026-10-29

### New
- Keep separate hours for different parts of your life, such as work and personal, in **Settings → Availability**, and choose which profile each mail account uses. **Find Times** and checks of offered times then use the hours for the account the email came to; every calendar still counts as busy. To use other hours for one conversation or message, choose them under **Usual Hours** in Find Times.
- When someone offers several meeting times, **Find Times** checks each exact option against your calendars and keeps conflicts, evenings, and weekends visible. Select the free times to draft a reply, change an assumed timezone, or choose **Find Other Times** to search your usual hours.
- Mark code in a message as a **Code Block**: select it and press ⌘⇧0, or type ``` on its own line and press Enter. Code blocks keep their spacing and line breaks and arrive in a fixed-width font. Press Enter on an empty last line to continue writing normally.
- Find **Help and Documentation** in the command palette, or open the relevant guide from Settings. Help now includes search, troubleshooting, and dedicated guides for Today, Files, privacy, and moving between computers.

### Improved
- While text is selected, the composer's shortcut hints now show **Code Block** instead of Underline, plus **Bulleted List** and **Numbered List** when the window is wide enough. Underline is still ⌘U.
- The side panel's **Brief** is easier to scan, with a simpler source line and no empty **Suggested** section repeating the brief. **Find Times** stays available for task suggestions as well as meetings to arrange (or while you reply), including requests to reply with your availability.
- **Recent emails** names the person it's about and marks invitation answers with a calendar icon. Automatic replies are dimmed and listed after the person's own emails.

### Fixed
- Proposed meeting times now use the context panel’s text sizes and aligned selection buttons, with each option numbered once.
- Briefs still load when proposed meeting times cannot be verified, with a **Find Times** retry beside the warning. Harmless spacing and punctuation differences in quoted options no longer reject them.
- The previous-day and next-day tooltips in the Today sidebar now stay inside the app window.
- Forwarding an email no longer shows its saved draft as an extra message in the conversation.

## 0.178.10 — 2026-10-28

### Fixed
- Inbox previews no longer show stray `<br>` tags from emails whose plain-text version contains HTML line breaks.

## 0.178.8 — 2026-10-27

### Improved
- **Draft Review** keeps Send within reach while you read feedback. Applying a revision returns you to the updated message and collapses the review into a card you can expand or undo.
- Inbox previews now show more of what each email says. They stop before quoted replies, including Outlook-style headers; skip lines like **View this post on the web**, divider lines, image labels, and a first line that only repeats the subject; and for a forward with no comment, show the forwarded message instead of your signature.
- Sender warnings stay in the email rather than repeating in the side panel, with familiar-name warnings showing the sending and previously seen addresses on separate labeled lines. Choose **Trust this address for this account** after reviewing its scope, or undo it with **Forget confirmation** in the side panel’s **Sender checks** section.

### Fixed
- Long warning text in the **Be careful** hover card now wraps so you can read the full explanation.
- Sent replies now offer **Reply**, **Reply All**, and **Forward** even when the mail server’s Sent copy has not arrived, and the open conversation keeps checking for delayed Sent copies.
- Drag address badges between **To**, **Cc**, and **Bcc** when composing a message, including dropping onto the field label or input.
- Emails with gradient backgrounds now keep their background colors and patterns, so light text stays readable.
- After you reply to someone, the Brief no longer suggests replying to them or offers to find a meeting time you already sent, and it waits for their next message instead of briefing your own reply.

## 0.177.0 — 2026-10-27

### New
- **Find Times** can include selected coworkers on your email, checking their primary calendars. In **Settings → Calendar Accounts**, choose which of your own calendars affect availability separately from those shown in Calendar; primary calendars are used by default, available holiday calendars are included automatically, and failures identify the affected calendar and account.
- **Calendar** now lists your **Open tasks** under **Today's agenda**: everything in your **To Do** and **In Progress** columns. Drag a task onto the week to book 30 minutes for it, with **Undo** if you change your mind, or click it to pick a time yourself. Booked tasks say when their time is, and opening the event lets you mark the task done.

### Improved
- When an email uses the name of someone you know but comes from a new address, you can now choose **This is legitimate** right in the warning above the email. Confirming that address stops the name warning for its later mail, while other security checks still apply, and the warning beside the sender's name no longer repeats what the box above the email already says.

## 0.174.3 — 2026-10-27

### New
- Choose **Reschedule** on a meeting you organize to see guests’ busy times and suggested alternatives within your working hours. Calendars that cannot be checked are marked as unknown, and guests are notified when you save the new time.
- **Today** now reads your day for you. A line under the date says how many meetings you have, when you're free until, when you're double-booked, and when your last meeting ends. Overlapping meetings are marked on the agenda, with **Recorded** when the invite says the session will be recorded, so you know which one is safer to miss. An unread message from someone you're meeting later today says so, such as "Also in your 2:00 pm meeting".
- **Today** has a new **You said you would** section listing promises from your own sent mail in the last two weeks, like "I'll send the report over", when you haven't written to that person since. Click one to open the conversation, turn it into a task, or dismiss it.
- The reading pane now shows a quiet shield for familiar, verified senders or a warning that explains what needs a look, with details on hover or click and the strongest warnings above the email. In the side panel’s **Be careful** or **Sender checks** section, choose **This is legitimate** to remember a requester’s sending address and link destinations on this device, with **Forget confirmation** to undo it; matching authenticated requests get a quieter assessment while delivery changes and other security concerns still warn.
- **Draft Review** can now know who you are without being told every time. In the new **Settings → Writing Profile**, describe yourself in **About You** and say how you want drafts reviewed in **Review Instructions**, separately for each mail account, with room for a few paragraphs in each. Clicking **Review** now goes straight to feedback, with no preview and second click. Add a goal and click **Review Again** when you want it to aim at something specific, and open **What was sent** to see exactly what went to your AI provider, including your profile. Draft Review suggests using a fact about you only as a suggestion you can see. Profiles sync to your other devices and are included in settings exports.
- Reopen a long email you were partway through, such as a newsletter, and it picks up where you left off instead of starting back at the top. Your place is kept for two days, and the email opens at the top again once you've read to the end or a new reply arrives.

### Improved
- **This is legitimate** confirmations now sync between your devices for the same mail account, including confirmations you already saved. **Forget confirmation** also syncs, while security checks continue to apply.
- **Today** is easier to read at a glance. Event, task, and message titles are a size larger, the lines under them match your inbox's titles, and the header is down to the date and one line about your day, since unread mail and tasks due already have their own columns.
- Removed the **History with** person selector from the right context panel. Recent emails and files still follow the message you’re reading or the recipients you’re writing to.
- Calendar invitations in the side panel's **Files** list are now named by their meeting, as they are in **Files**, instead of all showing as "invite.ics".
- A calendar event's details in the week view's side panel are tidier. The close, edit, and delete buttons stay beside the event's title, the attendees and description lines match the rows above them, a location that's only a link shows its site name, and related files and conversations follow right after the details instead of below a large gap. **Going?** now sits beside Yes, No, and Maybe instead of a separate response line, and the calendar line shows the calendar's name, or is left out when it would only repeat your one account.
- For a recurring meeting, the side panel's **Files** list shows that meeting's invitation instead of one from every past occurrence, and a reason that applies to every file or conversation, such as "Matching topic and attendees", appears once under the heading instead of on each row.

### Fixed
- Emails with no visible recipients, such as Bcc-only messages, no longer show an empty “to” line.
- **Draft Review** now shows a sparkle icon beside its heading instead of an empty gap.
- When an IMAP mail server's security certificate changes after you trusted it, the account now pauses and asks you to review the new certificate in **Settings → Mail Accounts**, instead of retrying with a "Could not reach the server" message or asking for your password. Messages waiting to send say the same and go out once you trust the new certificate.
- Moving the start date or time in **Edit event** now moves the end along with it, keeping the event’s duration. Changing the end date or time sets the duration for subsequent moves, including all-day events.
- Pressing **Escape** after opening a calendar event from **Today** now returns you to **Today**, just as it does after opening an email.

## 0.167.1 — 2026-10-25

### New
- Email text that's hard to read, such as dark blue on a dark background or pale gray in a signature, is now lightened or darkened just enough to read while keeping its color. Choose **Use App Colors** under **Settings → Appearance → Email Text Colors** to replace sender colors with your theme's, or **Keep Sender Colors** to turn this off.
- On Windows and Linux, ThreeStrands can now open email links and `.ics` calendar invitations. Set it up in **Settings → Default Apps**: Linux makes the change right away, and on Windows the button opens Windows Settings, where you choose ThreeStrands. A link or invitation opened while ThreeStrands is running goes to the open window instead of starting a second copy.
- Press **⌘D** (**Ctrl+D** on Windows and Linux) to switch between light and dark mode from anywhere in the app, including while writing a message.
- When you create an event, **Invite People** now suggests your contacts and contact groups as you type a name or address. Press **Enter** or click a suggestion to add someone as a badge with their name, or choose a group to invite everyone in it.

### Improved
- The conversation sidebar is calmer: single-takeaway briefs read as paragraphs, contact history has a compact person selector, known-sender details fold away, and upcoming meetings include their times. Respond to invitations and suggest another time directly on the invitation card, with your current response clearly selected, a single meeting link, and expandable event details.
- On Windows, **Files** now shows a preview picture of PDFs, images, and other documents, as it already did on macOS.
- Text that isn't an email address no longer turns into a recipient badge when you write a message or invite people to an event. It stays in the field with a note saying what's wrong so you can fix it, and **Send**, **Send later**, and creating the event wait until it's fixed.

### Fixed
- Opening a long conversation now shows the newest message at the top of the reading pane, instead of leaving it partly hidden at the bottom while its content loads.
- Meeting suggestions now prefer the full conferencing join link over a generic location such as “Microsoft Teams.” Emails offering multiple sessions keep each session paired with its own join link.

## 0.163.2 — 2026-10-24

### New
- **Settings → Appearance → Email Zoom** now enlarges email text, images, and spacing together, independently of app text size. The reading controls explain how to combine zoom with a minimum font size, or preserve the sender’s proportions by leaving the minimum off.
- The new **Today** view (press <kbd>0</kbd>) shows your day at a glance: your agenda with a **Join** button for the next meeting, unread mail sorted into **Invitations**, **Needs a reply**, **From people**, and **Updates**, and tasks that are overdue or due today. Finished events are dimmed under a **Now** line, and the first few events **Tomorrow** are listed below. The agenda includes all your calendars, while mail and tasks follow the account you have selected. Its lists use the same text size as your inbox, with room to breathe. To start the app there, choose **Today** under **Settings → Appearance → Start With**; when your inbox is empty, the side panel links to it.
- You can now edit the message you're forwarding. Click **Edit** on the bar above the forwarded message to trim it or add notes. Some formatting and web images may be simplified, and **Restore Original** brings back the message as you received it.
- Calendar invitations now offer separate **Accept**, **Maybe**, and **Decline** buttons, plus **Suggest a different time**, in the side panel, replacing duplicate AI event suggestions; choosing alternative times prepares a reply for you to review. Other events suggested in the **Brief** recognize when they’re already on your calendar, even at a different time or under a new name, with **Open in Calendar** to see them, **Dismiss** to clear the suggestion, and **Add Again** in **⋯** if you need another copy.
- The header of an open email now shows who was copied, as in "to David Martinez, cc me", so you can tell whether a message was sent to you or you were only Cc'd. Your own address shows as "me".
- Meeting details in the **Calendar** now show who has accepted or declined. The guest count adds a tally such as "2 going, 1 not going", and each guest is marked **Going**, **Not going**, **Maybe**, or **Awaiting**.
- ThreeStrands now reopens where you left off. If you quit while in **Today**, **Calendar**, **Tasks**, **Contacts**, or **Files**, that view is open the next time you start the app.
- **Settings → AI Provider** now lists recent **Activity**: which feature sent each request to your AI provider, the conversation's subject, how many messages, and the tokens used. Email text is never kept there.

### Improved
- Switching accounts with <kbd>⌘1</kbd>, <kbd>⌘2</kbd>, and so on now remembers the email you had open in each account, so it's still selected when you come back.
- Pressing <kbd>t</kbd> now switches the column on the right of your mail between the conversation's details and the day's **Schedule**, instead of squeezing in another column. Your choice stays put when you visit another view or restart the app.
- Calendar invitation cards now make web addresses in the location clickable, opening them in your browser, and keep decorative separator lines out of descriptions. In the side panel, unanswered invitations now say **Not responded.**, and conflicting meeting titles appear in quotation marks.
- The **Brief** now sums up what's new since your last reply or your last brief, instead of the whole conversation again, and suggests tasks only from the new messages. When it helps, a last line recaps the earlier conversation, and a note says when the brief covers only the latest messages.
- Meeting suggestions in the **Brief** are easier to act on. Ways to narrow the times (**Any Time**, **Mornings**, **Afternoons**) and the arrows for earlier or later days sit above the times, picked times show a checkmark, and **Draft Reply With These Times** stands out as the main button. **Edit** and **Dismiss** move to the card's **⋯** menu, and **Check details** now opens the editor.
- Meetings suggested in the **Brief** show where and who with small icons, and list names in reading order, such as "Joshua Dadeboe" rather than "Dadeboe, Joshua". Online meetings get a **Join** link when the email or your calendar has the meeting address. **Discard** on a suggestion is now **Dismiss**, and the email excerpt sits at the bottom of the card.
- The **Brief** section collapses from its heading like the rest of the side panel, and its bullets and text now line up with the section headings. It also says how many messages were shared with AI and with which provider.
- Discarding drafts, or failed messages in **Outbox**, now works like moving conversations to Trash: it happens right away, and **Undo** in the notice (or <kbd>z</kbd>) brings them back, attachments included, for up to an hour. Failed messages come back to **Drafts**.
- Collapsed emails in a conversation now use the same text sizes as the rest of the app, instead of larger type.
- An unsent draft at the end of a conversation now lines up with the emails above it, with **Resume Draft** on the right.
- You can now reorder accounts in **Settings → Calendar Accounts** with the up and down arrows, the same way as mail accounts. The **Calendar** sidebar follows the new order, and reconnecting an account no longer moves it to the bottom of the list.
- Files you attach to a message now appear right above **Send** and the paperclip button, so you can see them as soon as you add them instead of having to scroll down past your signature.
- When suggested meeting times can't be checked against one of your calendars, a single note under the times now names that calendar and links to **Calendar Settings**, instead of "not every calendar checked" on every time. Times for an email that doesn't give a time zone now say which zone they use in familiar terms, such as "Eastern Time".

### Fixed
- The agenda in **Calendar** no longer lists a meeting twice when it is on two of your calendars; it shows the copy you haven't declined. Declined meetings are dimmed, and calendars named after your account no longer repeat the address.
- **Settings → Appearance** text size, font, and minimum email font size now stay on each Mac instead of syncing to your other devices, so you can use larger text on a laptop without changing it on a big monitor.
- Emails that set their text size, color, or weight with older-style formatting now look the way the sender designed them, instead of showing headline figures as small bold text. With a minimum font size set in **Settings**, footnote numbers no longer push their line apart.
- Gmail drafts now stay in step for accounts with no drafts. Before, if you sent or deleted your last draft in Gmail or on another device, it could stay behind in **Drafts** here.
- A message you forward now shows in its conversation as soon as you click **Send**, the way replies do, instead of appearing only after it finishes sending.
- Clicking a conversation in the message list while writing a new message now opens it. Your message is saved to **Drafts** so you can finish it later.
- Newsletters that space out their sections with blank table rows, such as article cards with a gap between the headline, image, and summary, now keep that spacing instead of running the sections together.
- Full-size photos taken on recent phones now load in emails when remote images are on, instead of showing as empty boxes.
- Images in emails from senders whose image servers screen out non-browser visitors now load when remote images are on, instead of staying blank.
- The **Brief** for an email you're only copied on no longer treats requests made of someone else as yours, and doesn't suggest them as tasks for you. Briefs are also shorter, so a short email gets a single line.
- With **Drive Time** on, suggested meeting times no longer warn that a calendar wasn't checked when only its travel time couldn't be read. Its busy times are still checked.

## 0.151.3 — 2026-10-21

### Improved
- **Drafts** now looks like your other folders, showing who each draft is to, its subject, and a preview. You can select several drafts with ⌘-click, Shift-click, or ⌘A and discard them together, after confirming.
- In **Outbox**, you can now select several messages the same way: return the ones still waiting to send to **Drafts**, or discard the ones that failed. Its rows also line up with every other folder.
- Newsletters, receipts, and notifications now preview in the message list with the summary line their sender wrote for inbox previews, like "Your login code is 564368" or "Delivered 1 item", instead of a logo name or a "View in browser" link.

### Fixed
- Shift-clicking a checkbox in a folder list now selects every message between it and the last one you checked, as Shift-clicking a row already did.
- Emails that center their layout with older formatting, common in newsletters and promotions, now appear centered in the reading pane instead of pinned to the left edge.
- Some newsletters and promotions previewed in the message list as placeholder codes like `${Headline-Text}`, or as a note that your email software can't display them, instead of their words. The preview, and searches, now use the text the email actually shows.

## 0.150.1 — 2026-10-20

### New
- Drafts on Gmail accounts now save to your Gmail **Drafts**, so you can pick them up in Gmail on your phone or the web. ThreeStrands saves a few seconds after you stop typing, and right away when you close the message. The composer says **Draft saved** once Gmail has it, or tells you when it's waiting to reconnect. Sending or discarding the draft removes it from Gmail.
- Drafts you start or change in Gmail, on any device, now appear in **Drafts** within a minute, attachments included. A reply you started elsewhere shows at the end of its conversation with **Resume Draft**, and pressing **Reply** opens it. If a draft changes both here and in another app, the composer asks which version to keep.
- Drafts now reach your other computers through Gmail instead of **Replicated Sync**, so attached files come along. A signature added on another computer arrives as part of the message text.
- Drafts on IMAP accounts, including Proton Mail Bridge, now save to the account's Drafts mailbox and come back from it, just like Gmail drafts, so you can finish them in another mail app. If you didn't map a Drafts mailbox during setup, drafts stay on this computer.

### Fixed
- The composer now says **Draft saved** instead of "Saved on this device" once a draft is safely stored, including while it waits to sync or needs your attention, and the **Drafts** list no longer says "Saved on this device" either.
- After you reply to a conversation, your sent message now shows **Reply**, **Reply all**, and **Forward** within a few seconds, so you can reply to everyone again without reopening the conversation.

## 0.147.0 — 2026-10-20

### New
- Drafts now follow you between your computers with **Replicated Sync**: start a message on one and finish it on another. Sending or discarding a draft removes it everywhere. Attached files stay on the computer where you added them, so attach them again before sending from another one. If the draft you have open changes on another computer, the composer switches to that version, or asks which to keep when you have unsaved edits.

### Improved
- **Settings → AI Provider** is simpler. Once you choose a provider, AI appears in reading, writing, and contacts, and it still sends a conversation only when you click a button marked with sparkles. Under **Show AI In**, switch off any area you don't want. **Automatic Briefs** is now one choice: **Never**, **People I've Emailed**, or **All Conversations**. Model choices and usage are under **Models and Usage**.

### Fixed
- **Remove on all devices** now also cancels messages waiting to send from that account on your other devices, so adding the account back later never sends them unexpectedly. They stay in the **Outbox** marked as failed, where you can restore them.
- **Remove on all devices** now removes an account from your other devices even when its address was typed with capital letters.
- Pictures in some newsletters and announcements now appear when **Load remote images** is on. Previously they stayed blank if the sender's server didn't label them as images.
- Event details in the calendar side panel now show attendees and the description in the same text size as the rest of the panel, and a single guest reads "1 attendee".
- Calendars on your other accounts keep loading when a calendar account you connected on another device syncs to this one. Previously **Settings → Calendar Accounts** said every account's calendars couldn't be loaded until you disconnected that account here. A newly synced account now also appears there without restarting.
- Inbox previews for some newsletters no longer show a wide blank gap followed by stray text like `&zwnj`. Conversations already in your inbox are fixed automatically.
- Escape now closes search after you open a result. Previously it worked only while the search box had focus.

## 0.145.2 — 2026-10-19

### New
- The search box now suggests as you type, the way Gmail does: type `from:` or `to:` to pick someone from your contacts, `label:` or `in:` to pick a label or folder, or `after:` to pick a date like **Past month**. An empty search box lists your recent searches. Choosing someone with several email addresses searches all of them.
- The **Trust** section now says **Be careful** when a subject line disguises its words with look-alike characters, such as a lowercase l in place of a capital I ("REVlEW"), a zero in place of an O, a letter from another alphabet, or an invisible character, and it names each disguised word.
- Use keyboard shortcuts to attach files, refresh mail, create calendar events and contacts, save contacts, and open, save, or star files. **Keyboard Shortcuts** now also lists snippets, recipient-field focus, and calendar navigation.

### Improved
- In **Settings → AI Provider**, the **Reasoning Model** and **Fast Model** fields now show a searchable list of the models your provider offers, so you can type to filter and pick one instead of remembering the exact name. You can still type a model name the list doesn't include. After you switch providers, **Refresh model list** loads the new provider's models with your saved key.
- Search now looks through all your mail, including archived conversations, without clicking **Search All Mail** first. Results still in your inbox are marked **Inbox**, **Inbox Only** narrows a search to your inbox, and Trash and Spam stay out unless you search with `in:trash` or `in:spam`. The server is searched automatically once you stop typing.
- Search understands a minus to leave things out (`invoice -from:billing@example.com`) and `OR` or braces for either-or (`from:ana OR from:bo`), in the results on this computer as well as on the server.
- Mail shortcuts now act on checked conversations together, and Select All selects the conversations visible through your filters. Undo also handles pending sends and task completion, and search stays in **Files** or **Contacts** when you’re working there.
- **Settings → Signatures** now lists your default signatures first, one compact row per address with its email, and shows any alias that uses its own signature right under its account. Each signature shows its first few lines as written and which addresses use it, and deleting one tells you which addresses will lose it.
- New installations keep mail locally for 90 days by default; existing retention settings stay as they are. You can change this in **Settings → Privacy → Keep Mail on This Device For**.

### Fixed
- In replies, the trash icon now lines up with **Review** above it.
- When one part of the window runs into a problem, only that part shows **Something went wrong** with **Try Again**, and the rest of the window keeps working instead of going blank. Choosing another conversation or mailbox also brings it back.
- Up and down arrow keys keep switching Settings sections after you click a section with the mouse.
- Keyboard navigation in the mail list now clears the gray hover highlight until you move or click the pointer, keeping the selected conversation clear.
- Searching for `to:` someone now also finds mail where they were on Cc or Bcc, as it does in Gmail.
- Trashed conversations now follow your local mail retention setting, even when starred. Other starred conversations stay on your device, and local cleanup leaves mail on the server.
- With **Load remote images** on, images now load in emails from senders whose image servers turn away anything that doesn't look like a web browser. Images are still fetched through ThreeStrands, so senders still don't see your browser, cookies, or which message you're reading from.
- Newsletters and other emails that center their content in a column now appear centered, as they do in Gmail, instead of hugging the left edge of the reading pane.

## 0.141.0 — 2026-10-16

### New
- Set a **Drive Time Buffer** at the bottom of **Settings → Availability** to reserve time before and after calendar events with a location. Meeting suggestions and conflict checks leave that time free for travel.
- In **Settings → Signatures**, **Import from Gmail…** brings in a signature from a connected Gmail account for preview, naming, and optional use as the account’s default for new messages. You can edit its plain-text alternative separately or regenerate it from the visual signature.
- The **Trust** section in the side panel now spots common email tricks using only what's on your computer: a familiar name sent from a new address, an address or link that imitates a domain you write to, links that hide where they go, and risky attachments from people you haven't written to. It says **Be careful** when something looks wrong, shows **Known sender** for people you write to, and **Show link** scrolls to the link in question. Sender checks, linked sites, and tracking images are under **Details**. **Known sender** also appears when a forwarding or filtering service left out the usual sender check, as long as the email is confirmed to come from the sender's own domain.
- When your inbox is empty, the side panel now shows what's next: your open tasks, people you're due to reconnect with from **Keep in Touch**, and today's agenda when you have a calendar connected. Click any item to open it.

### Improved
- The side panel now shows which person its history is about, with one name at the top of that section and a **2 others** button to switch to anyone else on the conversation. Your own colleagues are listed last. As you scroll or move between messages, the panel follows whoever wrote the message you're reading.
- **Find Times** and **Get Brief** now sit together as one row of buttons at the top of the side panel, and each opens below when it has something to show. **Find Times** works while you're reading a conversation, too: pick the times you want and **Draft Reply With These Times** starts your reply.
- **Upcoming meetings** in the side panel show short dates like **Today**, **Tomorrow**, or **Fri**, so long meeting names wrap onto a second line instead of being cut off. Hover a date for the full day.
- The side panel no longer lists other people at the same company. Grouping by email domain mixed in unrelated people at large companies and shared mail providers.
- **Draft Review** now opens below your message from **Review** in reply and new-message windows. In replies, **Draft Reply** and **Review** sit beside the quoted-conversation toggle, with a single divider above **Send**.
- Replies now hide the signature picker when no signature is applied. Your signature’s hosted images appear automatically while composing, without image removal or resize controls over the logo.
- **Settings → Signatures** now uses a visual editor with a compact formatting toolbar, font and color pickers, and image editing when you click a logo. **Import…** is under **More**, and your imported layouts, hosted images, and separate plain-text alternative are preserved.
- Messages sent to a long list of people now show the first 20 recipients followed by "and N more". Click it to see everyone.
- The **Task details** heading in the **Tasks** side panel and the **Brief** heading in the conversation side panel now have icons, matching the other side-panel headings. AI buttons now show their sparkles in the same color everywhere.
- Reply and new-message windows give more room to writing, with a compact signature picker below the message and **Send later…** in the **Send** menu. Replies also offer **Send & archive** in that menu and a shorter **Draft Reply** button on the right; keyboard hints now match your platform.
- When your inbox is empty, the reading pane now says **Inbox zero** and shows when that account was last checked, or that it needs reconnecting or couldn't be checked, so an empty inbox is never mistaken for a stalled sync. Problems with your other accounts no longer show up there. The inbox header is tidier too: **Main** appears only once you have a split inbox, and Add Split and **Filters** are now compact icon buttons beside the conversation count. When filters hide every conversation, **Clear Filters** brings them back.
- Pasting or importing a signature now keeps hosted HTTPS image URLs by default, including images too large to embed. **Embed Remote Images** is tucked under **Image Options** in the Gmail import dialog when you want to send small images with the message instead.

### Fixed
- The **Trust** section in the side panel no longer warns about links in the quoted earlier emails that are folded away in a reply. Those links are often rewritten by someone else's mail system, so their text and destination differ without anything being wrong.
- In **Settings → Signatures**, dialogs now scroll so you can reach the plain-text field and import controls, previews show logos on a white default background, and **Load Images** lets you see hosted logos while editing. Editing plain text during Gmail import now responds without reprocessing the whole signature, formatted phone numbers are no longer repeated, and the **Choose File** button and its label are centered in the file field. Divider lines in a signature, such as a vertical line beside a logo or a rule above a tagline, now stay in the preview and in the messages you send.

## 0.133.2 — 2026-10-15

### New
- Create reusable email signatures with formatted text, links, and logos in **Settings → Signatures**, and choose defaults for each sending address. Switch or remove signatures while composing, with separate defaults for new messages and replies or forwards.
- A **Sent** folder lists the conversations you've sent messages in, including ones sent from your other devices or from webmail. Choose it from the folder menu or press G then S.
- In **Contacts → Groups**, **Email Group** starts a new message addressed to everyone in the group.
- **Edit as New** starts a fresh message from one you sent before, with its subject, text, and attachments but no recipients, so you can send the same note to new people. Use the button beside **Forward** on any message you sent, or press Shift+C. It works in the new **Sent** folder too.

### Improved
- The **Outbox** now holds only mail that hasn't finished sending: messages you can still undo, scheduled sends, and ones that failed or need a check. Once a message goes out it moves to **Sent**. The Outbox also works like your other folders now: choose a message on the left to read it on the right, with its delivery status and actions such as **Undo Send** and **Reschedule** above it.
- For newsletters and other bulk mail, the side panel now lists the sender's earlier emails in **Recent emails** instead of a separate card, with **Unsubscribe**, **Mute…**, and **New Split…** as small links at the bottom so they don't compete with the email you're reading.
- Buttons that sit side by side, such as **Add Members** and the delete button on a contact group, now line up with each other.
- When adding members to a group, the people you've chosen now appear inside the search field, the search clears after each pick, and Backspace removes the last person.
- A message you **Forward** now stays in the conversation it came from, so you can see what you sent on and read your coworkers' replies alongside the original thread.
- Finding times to meet now happens right in the side panel. With **Draft Assist** turned on in **Settings → AI Provider**, **Find Times** reads the conversation and your draft, so when someone asks to connect next week you get times next week, with a line saying why. Type a change such as "Thursday or Friday afternoon" and click **Adjust**, or narrow times to **Mornings** or **Afternoons**, move to **Later** dates, or click **Show More**, all without a second calendar column squeezing the email you're reading. If a brief already suggested a meeting, Find Times starts from the dates it found. Asking "When am I free Thursday afternoon?" in **Ask About This Conversation** now shows only Thursday afternoons. The **Find a time** section of the day calendar has been retired in favor of this.
- In **Files**, the **File details** heading now has a file icon that lines up with the other icons in the side panel.
- Buttons that send something to your AI provider now all carry the sparkle icon, so you can tell at a glance when AI is involved. AI features you switch off no longer leave reminders in the side panels or the command palette; until you choose an AI provider, the **Brief** section offers a single **Set Up AI** link. The command palette now calls the brief **Get Brief**, as the button does.

### Fixed
- Tables pasted from a spreadsheet, such as a price list, no longer show up as a tall blank box with nothing inside.
- Adding members to a group no longer offers to create a new contact for an address that already belongs to someone in your address book; it picks that person instead. Typing the address of someone already in the group now says so rather than adding them again.
- The folder menu (Inbox, Drafts, Outbox, and the rest) works again while a draft is open, and switching folders saves what you've typed first.
- In **Calendar**, the button that hides the side panel no longer covers the event count next to **Today's agenda**.
- In **Files**, the sender in **File details** no longer has "Opens in Contacts" stuck to the end of their name.
- **Draft Reply With AI** and **Enhance With AI** now say what setup is missing when no API key is configured, instead of doing nothing or failing after you click.

## 0.125.4 — 2026-10-15

### Improved
- Removing a Gmail account or Google Calendar now also signs ThreeStrands out at Google, so the access it had stops working instead of staying active until you revoke it yourself. If ThreeStrands can't reach Google, the account stays put so you can try again. Removing only the mail or only the calendar keeps you signed in while the other is still connected on this computer, and if you sync between devices, **Disconnect this device** leaves your other devices signed in.

### Fixed
- Buttons in some emails, such as security alerts, no longer lose their padding and show their label squeezed against the top edge.
- Some emails no longer show small stray gaps between images, buttons, or blocks the sender placed tightly together.
- In **Settings → Mail Accounts**, the Gmail or IMAP badge under **On Your Other Devices** now lines up with the **Set Up Here** button.

## 0.125.1 — 2026-10-14

### New
- You can now set more than one block of working hours on a day in **Settings → Availability**, for example 9:00–12:00 and 13:00–17:00 to keep your lunch hour free. Suggested meeting times leave the gaps alone.
- Image attachments on a message now show a small preview of the picture, so you can tell them apart without opening each one.
- When an email announces events, such as a school or club calendar, **Get Brief** and **Ask about this conversation** now offer each one as an event you can add to your calendar at its stated time. Events with a date but no time yet are added as all-day events.
- New events can now be marked **All day** and given a location.
- Newsletters and other bulk mail now show who sent them in the side panel: how many emails they've sent, how often, and how many you've read, with one-click **Unsubscribe**, **Archive** for everything still in your Inbox from them, and **New Split…** to give them their own tab. **Mute…** goes further: new mail from that sender is marked read and archived as it arrives, on all your devices, and you can review muted senders in **Settings → Muted Senders**. If you sync between devices, update ThreeStrands on each of them to share muted senders.
- A new **Trust** section shows whether your mail server verified the sender, which sites the links open, and any tracking images. It also appears on any email where a link's text names a different site than it opens, or replies would go to another organization.
- Attachments that could harm your computer, such as programs, Office files with macros, disk images, attached web pages, and files disguised as documents like invoice.pdf.exe, now show a warning and the reason in the message and in **Files**, before you open them.
- **Files** can now mark a file's email as spam with **Mark Spam**, which removes its files from **Files**. **Undo** brings them back.
- On macOS, **Files** now shows a preview of the selected file, such as the first page of a PDF or document, above its details. Click the preview to open the file. Files that could harm your computer are never previewed.

### Improved
- Times you offer or confirm in a reply now end with a familiar time zone abbreviation such as EDT or PST, instead of a name like America/New_York.
- Attachments on a message now say what each part does: click the filename to open it, use the save button to save a copy, and the star at the end keeps it in **Files**. Attachments stacked in a column now line up.
- Suggestions now read up to 10,000 characters of each message, so events further down a long newsletter aren't missed.
- In **Files**, the details panel now lines up with its heading, and the **Star** button has a label like **Open** and **Save as…** beside it. Hover over the sender's name to see their contact card, or click it to open them in **Contacts**. **Open** is now the main button, and **Source conversation** shows just the email's subject instead of repeating the sender and date.

### Fixed
- Returning to **Files** no longer briefly shows files from emails you marked as spam or deleted while you were away.
- Emails written as preformatted text, such as some security and system notices, now wrap long lines to fit the reading pane instead of cutting them off at the edge.
- Small icons in emails that specify only an image height now keep their proportions instead of appearing squeezed beside text.
- Hovering over a message no longer shows a stray "Message content" tooltip.
- An email that lists more than 10 events or to-dos no longer makes suggestions fail. The first 10 are shown, along with a note saying how many more there were.
- Suggested meeting cards no longer flash "Checking your calendar…" from time to time while you read.
- Adding an announced event to your calendar no longer invites the person who sent the email.
- The notice that an account is set up on another device is now a small message in the bottom-left corner, alongside app update notices, instead of a panel filling the window.
- In the side panel's **Files** list, the star no longer covers the date. It now sits after the show-email button, under the date.
- The reply, reply all, and forward buttons beside a sender's name now line up with the name instead of sitting slightly below it.

## 0.116.1 — 2026-10-14

### New
- Accounts you set up on another computer now appear in **Settings → Mail Accounts** under **On Your Other Devices**, instead of showing as broken. Choose **Set Up Here** for the ones you want on this computer, so a personal account doesn't have to follow you to a work laptop.
- Importing an encrypted settings file lets you choose which of its mail accounts to set up on this computer.

### Fixed
- Background images in messages, such as social icons and banner panels, now keep the size and position the sender gave them instead of appearing cropped.
- After installing an update on macOS, ThreeStrands now reopens in front of your other windows instead of behind them.

## Highlights: September to October 2026

ThreeStrands went from its first line of code to its first public releases in about a month. These are the things it can do today.

### New
- **Gmail and IMAP in one inbox.** Connect several Gmail accounts and any IMAP/SMTP server, including Proton Mail through Proton Mail Bridge. Read them together in one inbox or focus on one account at a time.
- **Keyboard-first triage.** Archive, star, label, and undo without leaving the keyboard. Split Inboxes divide your mail into tabs, and the command palette (⌘/Ctrl + K) finds every action by name.
- **Search that understands you.** Narrow searches with `from:`, `to:`, `subject:`, dates, labels, and attachments across every account. **Search All Mail** also asks the server for older mail.
- **Writing tools.** Rich text, snippets, attachments, Send Later, a 10-second undo window, and checks before a message goes out.
- **Tasks and goals.** Turn a conversation into a follow-up and roll your follow-ups up to goals for each account.
- **Calendar.** Connect Google Calendar, plan your week in Day, 3-day, Workweek, or Week view, create events, and share your free times. On macOS, ThreeStrands can open email links and `.ics` invitations.
- **Contacts.** Profiles, groups you can address in one step, birthdays, Keep in Touch reminders, and CSV and vCard import and export.
- **Files.** Every attachment from your mail in one place, with filters for sender, date, type, and account. Star the ones you'll need again.
- **Optional AI assistance.** Bring your own provider key for conversation summaries, thread chat, suggested tasks and meetings, and reply drafts. Nothing is sent until you turn it on.
- **Settings transfer and sync.** Move your setup to a new computer with an encrypted export, or keep several computers in step with end-to-end encrypted sync.
- **A Getting Started checklist** that checks itself off as you connect mail and try the essentials.
- **One-step unsubscribe** from mailing lists that support it, with a confirmation first.

### Improved
- **Mail looks the way the sender designed it.** Messages render faithfully inside a locked-down sandbox, remote images stay behind a proxy until you allow them, and long quoted replies fold out of the way.
- **A calmer, more consistent interface.** Buttons, type, spacing, and icons now follow one design system across mail, tasks, calendar, and settings.
