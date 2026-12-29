---
title: Meeting Recording (macOS)
nav: Meeting Recording
summary: Record meetings on your Mac, transcribe them on the device or in the cloud, and save their decisions and actions to your notes.
reviewed: 0.215.0
---

## Requirements and Setup {#requirements-and-setup}

Meeting recording is available on **macOS only** and is **off by default**.

1. Open **Settings → Meeting Recording → Recording & Menu Bar** and turn on **Record Meetings**.
2. Allow **Microphone** access when macOS asks.
3. On **macOS 14.4 or later**, also allow **System Audio Recording** so the other participants are recorded along with your microphone. Earlier versions of macOS record your microphone only.

Choose a **Microphone** there, or keep **System Default**. A Bluetooth headset used as the microphone can lower the quality of call audio; your Mac's built-in microphone avoids that.

## Start, Pause, and Stop a Recording {#start-pause-and-stop}

Start a recording from any of these places:

- **Menu bar:** the ThreeStrands menu offers **Record “…”** for each meeting that is under way or starts within 10 minutes, and **Start Recording** for anything else.
- **Calendar and Today:** **Record** appears in a meeting's **Event details** and on its row in **Today**, from 10 minutes before it starts until it ends.
- **Command palette:** press <kbd>⌘ + k</kbd> and run **Start Recording**.

The first recording on a Mac asks you to confirm, because recording laws differ by place. With **Remind Me to Tell Participants** on (the default), every recording starts with a reminder to tell the people in the meeting. ThreeStrands never posts to a meeting's chat or invitation.

<ts-shot scene="meeting-recording" alt="Calendar with the recording controls open from the sidebar, showing the meeting title, elapsed time, microphone and system audio activity, and Pause and Stop."></ts-shot>

While recording, a red dot at the bottom of the sidebar opens the recording controls: elapsed time, whether the microphone and system audio are picking up sound, and **Pause**, **Resume**, and **Stop**. The menu bar menu and the command palette have the same controls.

A recording stops on its own, keeping the audio recorded so far, when:

- it reaches **4 hours**,
- free disk space drops below **2 GB**,
- your Mac goes to sleep, or
- both the microphone and system audio stop working.

Closing the window doesn't stop it. ThreeStrands keeps running in the menu bar. Quitting asks **Stop Recording and Quit?** first.

If ThreeStrands closes unexpectedly while recording, such as after a crash or a forced restart, the recording is marked **Interrupted** at the next launch.

When you record that meeting again:

- **Continue Recording** continues into the same recording, so the whole meeting ends up as one recording and one transcript.
- **Start New Recording** instead keeps the interrupted recording and the new one separate.

A continuable recording also offers **Continue Recording** in its meeting's **Recording** section.

## The Menu Bar {#menu-bar}

The text beside the ThreeStrands icon shows what's next:

| Menu bar shows | Meaning |
| --- | --- |
| “Design Review · in 12m” or “18m left” | A meeting starts within two hours, or is under way. |
| A dot on the icon | ThreeStrands is offering to record a meeting or call. |
| “12:34” or “Paused · 12:34” | A recording is running or paused. |
| “12:34 · Next: Design Review in 14m” | A recording is running and another meeting starts within 15 minutes. |
| “12:34 · Stop?” | The meeting seems to be over (see [Offers to Record and Stop](#offers)). |

The menu lists today's remaining meetings, or tomorrow's first when today is free. Click one to join its call, or to open it in ThreeStrands when it has no call link.

- When nothing is recording, a meeting with a call link that is under way or starts within 10 minutes also offers **Join & Record “…”**. It starts recording and then opens the call.
- Below the meetings are the recording controls, transcription progress, and **Review “…”** for each recording that's ready to review.
- Recordings waiting there show their length, such as **Review “Weekly Sync” · 32 min**, so two recordings of the same meeting are easy to tell apart.

To show less, turn off **Show Upcoming Meetings in Menu Bar** or set **Menu Bar Countdown** to **Time only** or **Icon only** under **Recording & Menu Bar**.

## Offers to Record and Stop {#offers}

With **Offer to Record Meetings** on (the default), ThreeStrands suggests when to start and stop. It never starts or stops a recording for you.

- **A meeting is about to start:** for a meeting with a call link, a **Meeting starting** notification arrives a minute before it begins and offers **Join & Record**, **Record**, or **Dismiss**. **Join & Record** starts recording and opens the call in one step.
- **A meeting begins:** for a meeting with attendees but no call link, a **Meeting started** notification offers **Record** or **Dismiss** during its first 5 minutes.
- **A call starts:** when a conferencing app such as Zoom, Teams, Slack, or FaceTime uses your microphone and nothing is on your calendar, a **Call detected** notification offers to record it. A browser counts only while a scheduled meeting is under way or about to start.
- **A meeting seems over:** when the call ends, or the meeting runs past its scheduled end, and the audio goes quiet, **Still recording “…”?** offers **Stop Recording** or **Keep Recording**. After **Keep Recording**, it asks again in 10 minutes if it's still quiet.

**Dismiss** stops notifications for that meeting or call; the menu bar menu still offers it. If notifications for ThreeStrands are off in macOS, the menu bar shows the same offers.

## Transcription {#transcription}

ThreeStrands transcribes each recording on your Mac, by default while the meeting is still going, so the transcript is ready soon after you stop. Choose how under **Settings → Meeting Recording → Transcription & Vocabulary**:

- **Transcription Model:** **Apple On-Device** (macOS 26 and later) needs no download. **Whisper Fast** (English only) and **Whisper Accurate** (many languages, larger and slower) are downloaded once.
- **Transcription Language:** **Auto**, or the language the meeting is in.
- **Transcribe During Meetings:** turn it off to keep your Mac's memory and processor free during meetings; transcription then starts when you stop.
- **Custom Vocabulary:** add up to 100 names, acronyms, and product terms so they're spelled correctly. **Suggest from Sent Mail** offers terms that recur in your sent mail for you to pick from.

Recordings waiting to be transcribed show why, such as **Waiting for available memory**, **Waiting for a transcription model**, or **Waiting for the current recording to stop**. Click **Transcribe Now** beside a waiting recording in a meeting's **Recording** section, or choose **Transcribe Now · “…”** in the menu bar menu, to move it to the front of the queue.

**Cloud Transcription** is off by default. When you turn it on, you can transcribe with OpenRouter, OpenAI, Fireworks, or a custom endpoint from **Settings → AI Features → Providers**.

- It sends the microphone and system audio tracks and your Custom Vocabulary to that provider, and counts toward your daily AI budget.
- **Diarize Remote Speakers** labels the different voices on the other end of the call.
- Leave **Use Cloud by Default** off to keep transcribing on your Mac, and use **Re-transcribe with Cloud** in a recording's transcript for the calls you choose.

> **Warning** Audio leaves your Mac only when you use Cloud Transcription.

## Review a Recording {#review-a-recording}

A meeting's **Recording** section, in its details in Calendar and in [meeting preparation](calendar.html#prepare-for-a-meeting), lists its recordings with their status, such as **Transcribing… 40%** or **32 min · Transcribed**. Once a recording is transcribed:

- **Show Transcript** shows what was said, when, and by whom (**You** or **Others**), with **Copy**.
- **Review** opens **Review Follow-through** with the transcript to draw on. See [Follow Through After a Meeting](calendar.html#follow-through).

You can also choose **Review “…”** in the menu bar menu, or run **Review Last Recording** in the command palette.

In the review:

1. **Summarize** uses your [AI provider](ai.html) to draft a summary and suggested decisions, actions, and open questions from the transcript. Each suggestion shows the transcript lines it came from. Edit or remove any before saving.
2. Check **Include My Notes** to send your notes about the meeting too.
3. Check **Attach Transcript** to add the whole transcript to the note as a file.
4. Choose a note under **Save To**, and click **Save Follow-through**.

For a recording you started without a calendar event, pick one of today's meetings, or save it to a new meeting note or your daily note.

If a recording isn't worth a note:

- Choose **Don't Review** in the review to dismiss it. The recording, its audio, and its transcript stay, and its meeting's **Recording** section still offers **Review**. It leaves the menu bar's Review list, **Review Last Recording**, and automatic summaries.
- Choose **Delete Recording** there instead to remove the recording, its audio, and its transcript from this Mac, after confirming.

- To have a summary waiting when you open the review, turn on **Summarize with AI** under **Settings → Meeting Recording → Summaries**. These automatic summaries never include your notes.
- If you open the review while one is still running, it shows **Summarizing…** and fills in the summary, decisions, and actions when it finishes, unless you've already started writing your own.
- **Summary Instructions** there change what summaries emphasize, starting from presets such as **Executive Brief** and **1:1 & Coaching**.

## Storage, Retention, and Deletion {#storage-retention-and-deletion}

Recordings stay on your Mac in `~/Library/Application Support/app.threestrands.mail/recordings/` with owner-only file permissions. Audio leaves your Mac only when you use Cloud Transcription.

> **Note** Recordings and recording settings are never sent over [cross-device sync](sync.html) or included in [settings exports](settings-and-sync.html#where-your-data-goes). The exception is **Summary Instructions**, which sync across your devices.

- **Keep Audio:** choose how long recorded audio is kept: **7 Days** (the default), **30 Days**, **Until Deleted**, or **Until Transcribed**.
- **Delete recordings:** choose **Delete Recording** on a recording or in its transcript, or clear everything under **Recording & Menu Bar → Recordings on This Mac** with **Delete All Audio** or **Delete All Recordings**.

## Troubleshooting {#troubleshooting}

- **“Microphone only” or no other voices:** recording other participants needs **macOS 14.4 or later** and **System Audio Recording** permission. If the recording controls say **System audio is silent**, choose **Check Permission**.
- **Microphone blocked:** turn on ThreeStrands under **System Settings → Privacy & Security → Microphone** and start the recording again.
- **Recording stopped early:** the notice says why: the 4-hour limit, less than 2 GB of free disk space, your Mac going to sleep, or the audio stopping. The audio recorded so far is kept.
- **“Waiting for a transcription model”:** download the Whisper model chosen under **Transcription & Vocabulary**, or choose **Apple On-Device**.
- **Transcription failed:** choose **Retry Transcription** on the recording.
- **No offers to record:** check that **Offer to Record Meetings** is on, and allow notifications for ThreeStrands in **System Settings → Notifications**. The menu bar offers work either way.

See [Calendar](calendar.html#prepare-for-a-meeting), [Privacy](privacy.html#meeting-recording), and [Compatibility](compatibility.html#platforms) for related details.
