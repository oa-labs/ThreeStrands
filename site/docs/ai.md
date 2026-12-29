---
title: AI Assistance
nav: AI Assistance
summary: Optional summaries, suggestions, thread chat, reply drafts, draft review, meeting agendas, and Inbox Assistants, using your own provider and API key. Requests need your action unless you opt into Automatic Briefs or scheduled assistants.
reviewed: 0.220.5
---

## How It Works {#how-it-works}

ThreeStrands' built-in AI features use the provider you configure, with requests going directly from your computer to that provider using your own API key. A sparkle button or an Inbox Assistant can send content when you use it. **Automatic Briefs** and scheduled **Inbox Assistants** can submit requests automatically if you enable them.

## Set Up a Provider {#set-up-a-provider}

1. Open **Settings → AI Features → Providers**.
2. Click **Configure** beside OpenAI, Anthropic, OpenRouter, Fireworks, or Straitly, paste your **API Key**, and click **Save Key**. It's stored in your operating system's credential store. For any other compatible service, use **Add custom endpoint** under **Custom Endpoints**.
3. Click **Test Connection** to check the key.
4. Open **Settings → AI Features → Settings & Models** and choose the **Provider** to use.
5. Optionally choose a **Reasoning Model**, and a cheaper **Fast Model** for quick tasks. A custom endpoint needs a model name.
6. Click **Test Connection** to check the provider and model together.

Once a provider is chosen, AI shows up in reading, writing, and contacts. **Meetings** starts off until you enable it.

- **Show AI In:** in **Settings & Models**, switch **Reading**, **Writing**, **Contacts**, and **Meetings** off or on.
- **Automatic Briefs:** choose whether to prepare briefs as you read: **Never** (the default), only for **People I've Emailed**, or for **All Conversations**.

Multiple providers at once:

- Each built-in provider and named custom endpoint stores its own API key independently in your operating system's credential store.
- Saving your first provider activates it automatically.
- Configure several at once — for example, one for mail and chat and another for Cloud Transcription — and switch the active provider or models in **Settings → AI Features → Settings & Models**.

## Features {#features}

<ts-shot scene="thread-assist" alt="An AI brief of a conversation, with suggested tasks to review."></ts-shot>

### Reading {#reading}

- **Brief** — press <kbd>i</kbd> for a summary of what's new in the open conversation, with suggested tasks and meetings:
  - A brief covers the messages since your last reply or your last brief, and reads earlier messages only for context, so it doesn't repeat what you already know. Open **Earlier context** to expand that recap when shown.
  - Open **Brief sources** to inspect the messages behind the brief's status and next steps (**Show message from …**), without repeating lines already in the brief.
  - Each suggestion shows the evidence from the email, and nothing is added until you click **Add Task…** (use **⋯** to **Edit** or **Dismiss**).
  - Press <kbd>Shift + a</kbd> for suggestions alone. Click the **Brief** heading to collapse it.
- **Calendar events** — **Get Brief** and **Ask About This Conversation** can find each event announced in an email at its stated date and time. Dated events without a time keep **All day** unchecked so you can enter the start and end time; review before adding.
- **Ask About This Conversation** — press <kbd>q</kbd> or <kbd>⌘/Ctrl + j</kbd> to ask about the open conversation:
  - Questions only look beyond it when you tick **Search other mail** for that question. Choose **This account** or **All accounts**. Search uses the mail cached on this device.
  - Open a cited passage to see the source message. **Use as Reply** turns an answer into a draft.
  - Ask "When am I free Thursday afternoon?" and the answer shows open times from your calendar, already limited to the days and hours you asked for.
- **Automatic Briefs** — prepares the brief once you stay on a conversation for a few seconds. They skip mailing lists and conversations with no one else in them.

### Writing {#writing}

- **Draft Reply** — in the composer, press <kbd>⌘/Ctrl + j</kbd> to draft a reply from a short instruction and the sending account's Writing Profile. Reply Assist marks the message you're answering and previews the email context and profile before you generate.
- **Draft Review** — click **Review** below your message and feedback appears right away:
  - Use **Apply Edit** on individual suggestions to preserve formatting, or preview and apply the full revision.
  - If the feedback misses the point, add a goal for that email and click **Review Again**.
  - **What was sent** under the feedback shows exactly what went to your provider.
  - To avoid explaining yourself in every goal, fill in your profile for each account under **Settings → Writing Profile**: **About You** says who you are and what you do, and **Review Instructions** says how you want drafts reviewed. Draft Review shows the profile with the rest of what it sends, and suggests using a fact from it only as a suggestion you can see.
- **Find Times** — beside **Get Brief** at the top of the side panel, reads the conversation and your draft for when to meet, such as "next week" or "Thursday afternoon":
  - The app then finds open times on your calendar. Select times while reading and choose **Draft Reply With These Times**, or insert them into an open draft.
  - Your calendar is never sent to the AI provider.

### Contacts {#contacts}

- **Enhance With AI** on a contact suggests empty profile details (including name, role, company, phone number, location, bio, and link) from your email for you to accept.

### Meetings {#meetings}

- Enable **Meetings** under **Settings → AI Features → Settings & Models → Show AI In** (off by default).
- Any note checked **Exclude from AI** in **Note Details** is kept out of AI requests and disabled in source review.

To prepare an agenda:

1. In a meeting's **Preparation** panel, click **Prepare Agenda…** (or **Refresh Agenda…**) to review pre-selected local sources (**Invitation**, **Notes**, **Conversations**, **Open promises**, **Open commitments**, **Files**) within the character budget.
2. Click **Generate Agenda** to create a source-cited **Suggested Agenda**.
3. Insert it into your meeting note via **Add Selected to Note** (with **Undo**).

- Buttons marked with the sparkle icon, such as **Get Brief** and **Review**, are the ones that send something to your AI provider.
- Underneath a brief, a short note tells you whether it focused on the newest message(s) with earlier messages as background (or if new messages arrived since the brief).
- Areas you switch off disappear from the app, along with their commands. Until you choose an AI provider, the **Brief** section beside a conversation is the one place that offers **Set Up AI**.

## Usage and Cost {#usage-and-cost}

- **Usage:** **Settings → AI Features → Activity** shows requests, tokens, and estimated cost for today and the last seven days.
- **Limits and prices:** set the daily spending limit and **Model Prices** under **Settings → AI Features → Settings & Models**. With OpenRouter or Straitly, model prices are filled in from the provider's model list; for other providers, add your model's prices to get accurate estimates. You can change a filled-in price.
- **Recent requests:** the **Activity** page lists the conversation, date, provider and model, message count, and tokens used. It's kept on this device and never includes email text.

To cancel running AI work, use its feature panel or **Active Requests** in **Settings → AI Features → Activity**:

- Cancellation stops queued work or the app's in-flight request.
- Up to two requests execute at once, with a bounded queue.
- Short rate-limit and temporary server failures retry at most twice; authentication failures and ambiguous network timeouts do not retry automatically.

> **Warning** Material already sent cannot be recalled and may still be billed.

**Request Provenance**, on the same page:

- Lists recent attempts with source references and generation fingerprints.
- Keeps up to 30 days, 500 attempts, and 8 MB on this device, without mail text or provider replies.
- If the controls file cannot be read, **Recover AI Controls** preserves the unreadable file and lets you explicitly reset the controls and unknown reservations.

## What Is Shared {#what-is-shared}

| Feature | Trigger and context | Your control |
| --- | --- | --- |
| Brief and suggestions | On request; conversation messages, with earlier messages as context | Review proposed tasks and events before adding |
| Automatic Briefs | Opt-in after staying on a qualifying conversation | Choose Never, People I've Emailed, or All Conversations |
| Thread chat | Your question, conversation and chat context, open task context; other mail only with Search other mail | Choose attachment text to share; review replies and proposals |
| Draft Reply | Your instruction, reply context, and sending account Writing Profile | Review and send the draft yourself |
| Draft Review | Subject, authored text, goal, and account Writing Profile | What was sent shows the payload; apply revisions yourself |
| Find Times with AI | Conversation and draft to interpret the requested meeting range | Calendar availability is computed locally; calendar contents are not sent |
| Verify commitments with AI | Opt-in; for each possible promise in your recent sent mail, its subject, the sentence, and up to 800 characters of what you wrote, checked once | Turn it on or off under **Settings & Models**; promises are still found on your computer without it |
| Enhance With AI | Requested contact enrichment from correspondence | Accept suggested profile changes yourself |
| Suggest Formatting with AI | On request from **Cleanup formatting** in Notes; the open note’s text | Preview suggested headings, bullets, numbered lists, and quotes before applying. **Exclude from AI** keeps a note local. |
| Meeting Preparation | On request (**Prepare Agenda…**); checked invitation, notes, conversations, promises, commitments, and file metadata | Review and uncheck sources before **Generate Agenda**; **Exclude from AI** blocks private notes |
| Cloud Transcription (macOS) | Opt-in; microphone and system audio tracks plus your Custom Vocabulary when enabled | Off by default; stays on-device when using Whisper or Apple On-Device |
| Meeting Summaries (macOS) | On request (**Summarize** / **Summarize with AI**); the meeting transcript, plus your notes only when you check **Include My Notes** | Review the summary before saving or sharing |
| Inbox Assistants | Manual or scheduled (**Daily** / **Weekly**); candidate emails (plus related threads and calendar events for Sweeper); Sender Hygiene Advisor sends nothing; Stale Reads Digest sends batches of up to 15 emails (about 1,500 characters each) only when a provider is set | Enable, configure, pause, or run manually; review every suggestion before acting |

Draft Review excludes recipient fields, separately stored quoted history, and attachments. Text you put inside the authored draft itself is part of what it reviews. **Settings → AI Features → Activity** records which provider, model, and message count each request used; a brief can be limited to recent messages rather than the entire history.

### Share an Attachment in Chat {#share-an-attachment-in-chat}

1. Type `@` in **Ask About This Conversation** and choose a readable attachment.
2. Send your question to share the extracted text with your provider. The text stays available for follow-up questions in that chat.

- Attachments are not automatically shared just because they belong to the email.
- Unsupported or unreadable PDF/text files fail safely without affecting the app. An unreadable PDF is skipped on later questions in the same chat.
- Large files may be truncated, and the answer may miss later content.

> **Note** Review the listed sources and do not assume an answer covers a whole file.

### Provider Accounts and Billing {#provider-accounts-and-billing}

Requests go directly to the provider you choose. Its API billing, model access, and data-handling terms apply; a consumer chat subscription may not include API access. Check those terms in your provider account before sharing sensitive content.

- Usage estimates are not a bill. Your provider's bill may differ.
- **Request Controls** offers an optional daily estimated spending limit for this device; enter model prices first.
- Requests reserve their full output allowance before sending, and uncertain or cancelled billing keeps that reservation.

Use [AI troubleshooting](troubleshooting.html#ai-is-unavailable-or-failing) for connection failures.

## Inbox Assistants {#inbox-assistants}

Open **Agents** (<kbd>7</kbd>) to configure, enable, or pause an assistant.

- **Review old mail** with **Stale Reads Summarizer**, **Expired & Already-Handled Sweeper**, or **Stale Reads Digest**.
- **Follow up** with **Aging Reply Drafter** or **Unanswered Sent Follow-Up**.
- **Review senders** with **Sender Hygiene Advisor**.

Assistants use the provider under **Settings → AI Features → Settings & Models**. The sweeper's completed-task checks, Sender Hygiene, and the digest's preview-text mode run locally without AI. Assistants prepare proposals for review. You decide what to archive or send.

See [Inbox Assistants](inbox-assistants.html) for full controls and actions.

## Connected Assistants {#connected-assistants}

1. Open **Settings → Connected Assistants** (**Access & Permissions**, **Client Setup & Remote**, and **Tokens & Activity**).
2. On **Access & Permissions**, turn on **Allow AI assistants on this computer to use ThreeStrands** (off by default).
3. Choose what assistants can access:
   - **Access Level** — what assistants can do
   - **Mail Accounts** — which accounts they can see
   - **What Assistants Can See** — access to Calendar, Tasks, Notes, and Contacts. Notes marked **Exclude from AI** stay hidden.

- ThreeStrands asks you to approve each email or invitation an assistant wants to send.
- In **Tokens & Activity → Connected Clients**, **Disconnect** closes an assistant's current sessions, while **Forget** requires a fresh approval the next time it connects.

### Connect via MCP {#connect-via-mcp}

On **Client Setup & Remote**, choose your client under **Set Up a Client**:

- **Claude Desktop** — click **Add to Claude Desktop** (when installed), or copy the JSON configuration.
- **Claude Code** — copy the command from Settings, or run:

  ```sh
  claude mcp add threestrands -- "/Applications/ThreeStrands.app/Contents/MacOS/threestrands" mcp --launch
  ```

- **Codex** — copy the command from Settings, or run:

  ```sh
  codex mcp add threestrands -- "/Applications/ThreeStrands.app/Contents/MacOS/threestrands" mcp --launch
  ```

- **Cursor / VS Code** — copy the JSON configuration from Settings into your MCP config.

When an assistant first connects interactively, review its request in ThreeStrands before granting access.

### Use the CLI and Headless Daemon {#use-the-cli-and-headless-daemon}

On macOS, choose **Install CLI Command** in **Settings → Connected Assistants → Client Setup & Remote**, or run `"/Applications/ThreeStrands.app/Contents/MacOS/threestrands" install-cli`. Either adds a link to `threestrands` in `~/.local/bin` without admin privileges.

For scripts, scheduled jobs, or shell-based assistants:

1. Create a revocable **Access Token** on **Tokens & Activity**. Tokens are capped at **Read Only** or **Read and Organize** — tokens can never send mail.
2. Set `THREESTRANDS_MCP_TOKEN` and run CLI commands:

   ```sh
   export THREESTRANDS_MCP_TOKEN="ts_tok_..."
   threestrands status
   threestrands tasks today
   ```

- Use `threestrands daemon` to run a profile headlessly without opening a window.
- Use `threestrands --help` or `threestrands events` for structured JSON commands and event streams.
- From the CLI, `drafts send` and attendee-emailing calendar writes automatically stage proposals in **Inbox Assistants** for your review.

### Give Your Agent the ThreeStrands Skill {#give-your-agent-the-threestrands-skill}

Install the built-in `SKILL.md` guide so your agent knows the ThreeStrands workflows, safety rules, and CLI/MCP conventions without needing a repository checkout:

```sh
threestrands skill install                          # ~/.agents/skills/threestrands/SKILL.md
threestrands skill install --target claude          # ~/.claude/skills/threestrands/SKILL.md
threestrands skill install --target codex           # ~/.codex/skills/threestrands/SKILL.md
threestrands skill install --target cursor          # ~/.cursor/skills/threestrands/SKILL.md
```

Run `threestrands skill` to print the guide to stdout, or click **Copy SKILL.md** in **Settings → Connected Assistants → Client Setup & Remote**. The source file also lives in `skills/threestrands/SKILL.md` in the repository.

### Connect Remote Assistants (Grok Bot / Streamable HTTP) {#connect-remote-assistants}

Remote assistants such as Grok Bot connect over **Streamable HTTP** with Bearer token authentication. ThreeStrands can serve an optional **loopback-only** endpoint (`127.0.0.1:<port>/mcp`) while your desktop app or headless daemon runs:

1. Create an **Access Token** (**Read Only** or **Read and Organize**) in **Settings → Connected Assistants → Tokens & Activity** (or offline with `threestrands token create`).
2. Select **Remote Assistant (Grok Bot / Streamable HTTP)** on **Client Setup & Remote** and turn on **Enable local Streamable HTTP MCP listener (127.0.0.1 only)** (default port `8787`), or run:

   ```sh
   threestrands daemon --http 127.0.0.1:8787
   ```

3. Expose `http://127.0.0.1:8787` over HTTPS with your own tunnel, such as Cloudflare Tunnel or Tailscale Funnel:

   ```sh
   cloudflared tunnel --url http://127.0.0.1:8787
   # or
   tailscale funnel 8787
   ```

4. In Grok Bot, add a Streamable HTTP MCP server pointing at `https://<your-tunnel>/mcp` with the header `Authorization: Bearer ts_tok_...`.

The listener:

- Refuses non-loopback bind addresses and rejects cross-origin browser requests.
- Requires a valid unrevoked token on every call.

> **Warning** It never allows blind unattended sends — outbound drafts and attendee invitations must use `stageForReview: true` and wait in **Inbox Assistants**.
