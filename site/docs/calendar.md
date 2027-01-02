---
title: Calendar
nav: Calendar
summary: Connect Google Calendar or Microsoft Calendar (Outlook.com / Microsoft 365) to see your day beside your mail, plan the week, create events, take meeting notes, answer invitations, and share free times.
reviewed: next
---

## Connect Google Calendar {#connect-google-calendar}

Calendar connects separately from mail. You can use it on its own or alongside Gmail or IMAP. ThreeStrands’ default Google sign-in asks for calendar access and the email address that identifies your Google account.

1. Open **Settings → Calendar Accounts**.
2. Click **Connect Calendar** and allow calendar access in your browser. **ThreeStrands (default)** works for both personal and work Google accounts. Personal `@gmail.com` and `@googlemail.com` calendars always use ThreeStrands’ default sign-in.
3. Under **Calendars shown in the sidebar**, choose which calendars to show and pick their colors.
4. Expand **Calendars used for availability** to choose which calendars count when ThreeStrands looks for free time. Primary calendars are used by default, and holiday calendars are always included when available. This doesn't change which calendars are shown.

With two or more calendar accounts, use the **Reorder accounts** arrows to move them up or down. The **Calendar** sidebar follows the same order.

### Connect a Workspace calendar with your organization’s app {#connect-workspace-calendar}

Organization setups are optional for Google Workspace accounts.

- If your organization requires its own OAuth app, ask your administrator for a client with the Google Calendar API enabled.
- Choose **Use Workspace Setup…** to select an existing organization client, or import the OAuth JSON or organization join code from your administrator.
- Sign in with your Workspace account, even if you already use it for mail. See [Google Workspace setup](google-workspace.html#enable-google-calendar).

> **Note** Personal `@gmail.com` and `@googlemail.com` calendars cannot use an organization setup. They always use ThreeStrands’ default sign-in.

Official GitHub Releases include ThreeStrands’ default client. Only self-built development builds lack it unless configured. If a build lacks the default client, **Connect Calendar** opens the Workspace setup picker instead, and personal `@gmail.com` calendars report that ThreeStrands Calendar sign-in is unavailable in that build.

For an existing Google Workspace calendar, open **More actions (`⋯`) → Change Google Sign-in Setup…** in **Settings → Calendar Accounts** and sign in again with the same Google account. **ThreeStrands (default)** is pre-selected when available.

## Connect Microsoft Calendar {#connect-microsoft-calendar}

Microsoft Calendar connects Outlook.com and Microsoft 365 calendars via Microsoft Graph, separately from mail. It has its own OAuth grant and credential, so connecting mail does not automatically connect your calendar, and vice versa.

1. Open **Settings → Calendar Accounts**.
2. Click **Connect Microsoft Calendar**.
3. Choose **Built-in Microsoft Sign-In** (when available in your build) or **Add Microsoft Entra Client…** / select a saved organization Entra client.
4. Click **Connect Microsoft Calendar** and allow access in the browser.

Saved Microsoft Entra clients are shared between **Settings → Mail Accounts** and **Settings → Calendar Accounts**, so a client you add for mail can be reused for calendar and vice versa. For an existing Microsoft calendar, open **More actions (`⋯`) → Change Microsoft Entra Client…** in **Settings → Calendar Accounts** to switch its Entra client.

Version 1 limitations for Microsoft calendars: **Include coworkers** / guest availability checks are not yet available for Microsoft calendars (guests show **Availability unknown**), and deleting a repeating Microsoft event supports **This Event** and **All Events** (not **This and Following Events** yet).

CalDAV is not yet supported.

## Schedule {#schedule}

<ts-shot scene="today-schedule" alt="The day's schedule beside the inbox, with free time marked against working hours."></ts-shot>

Press <kbd>t</kbd> to switch the column on the right of your mail between the conversation's details and the day's schedule. Press <kbd>-</kbd> or <kbd>=</kbd> to move between days. ThreeStrands remembers which one you chose, even after you visit another view or restart the app.

- Set your available hours in **Settings → Availability → Profiles**. Set your timezone and **Drive Time Buffer** under **Shared Settings** on the same page.
- A day can have several blocks, such as 9:00–12:00 and 13:00–17:00. Suggestions leave the lunch gap free.
- Click or drag on the day to add an event at that time, as in **Calendar**. Overlapping meetings sit side by side.
- **Drive Time Buffer** reserves time before and after timed events with a location when suggesting times or checking conflicts.

## Find Times Beside a Conversation {#find-times-beside-a-conversation}

Find Times works without AI, using your calendar and working hours. Connect a calendar first and set your timezone and available hours in **Settings → Availability → Profiles**.

Each conversation has one **Availability** section in its side panel. Meeting suggestions, Thread Chat answers about when you're free, times an email offers, and an invitation's **Suggest a different time** all show their times there.

Your adjustments stay when you switch to another conversation and back, or when a new message arrives.

1. Open a conversation or a reply draft.
2. Click **Find Times** in the side panel. It appears when the conversation has a meeting to arrange, offered times, or a task to schedule, and whenever you're writing a reply.
3. Choose **Flexible Windows** to offer stretches of free time, such as “Tuesday 1pm to 4pm”, or **Specific Times** to offer exact start times someone can say yes to. ThreeStrands remembers your choice. Windows start on the quarter hour; a window only as long as the meeting reads as a plain time, such as 12pm to 1pm. Lunch and other in-person meetings use simple local times, such as 11:30am to 2pm.
4. Check the box beside each time or window you want to offer. Click the time itself to see that day below it: the meetings just before and after, where they are, and how much free time is between them. **Show Full Day** lists the rest of the day.
5. While reading, click **Draft Reply With N Times** or **Draft Reply With N Windows** (matching the number of checked options) to start a reply. While composing, use **Insert N Times** or **Insert N Windows**. Windows can be shared only after every selected calendar has been checked.
6. Review the wording and recipients before sending.

Find Times leaves at least an hour of notice by default. Change **Minimum Notice** under **Shared Settings** in **Settings → Availability → Profiles**. Also under **Shared Settings**:

- **Break Between Meetings** keeps that much time free before and after other meetings when suggesting times.
- **Daily Meeting Limit** stops Find Times offering times on a day that already has that many meetings.

Offered times with little break beside another meeting are marked **Tight**. In **Flexible Windows**, a window is marked when the meeting can't fit in it with a break.

Once the reply is sent, ThreeStrands holds the times and windows it offered for seven days. Holds stay in ThreeStrands — and on your other devices when sync is on. They are never added to your calendar.

- When you find times in another conversation, a held time shows **Offered to** and who you offered it to. Other times are suggested first. You can still check it and offer it again.
- The conversation you offered the times in shows **Holding N times for …** with **Release**. Its ⋯ menu releases one time at a time.
- Adding the meeting to your calendar from the conversation releases its held times.
- If another meeting now overlaps a held time, the card says so and offers to release it.

### Adjust Dates and Times {#adjust-dates-and-times}

Choose **Mornings** or **Afternoons** to narrow the slots, **Later** for the following week, or **Show N More** for additional times (including later days) from the same search.

- When the email names days, such as "Tuesday or Thursday", only those days are offered. **Show All Days** shows the rest.
- With an AI provider and **Writing** enabled under **Show AI In**, Find Times reads the conversation and draft to understand requests such as “next week.” Type “Thursday or Friday afternoon” or “first two weeks of January” and click **Adjust** to change the search, without starting a reply.
- If a brief already suggested a meeting, Find Times starts with those dates.
- If the conversation or your draft changes after the search — for example, you type "Friday works best" — a **Re-read** link appears after the explanation above the times. It reads them again and starts a new search.
- Meeting suggestions and **Ask About This Conversation** answers offer the same calendar choices.

> **Note** Your calendar is not sent to the AI provider.

### Check Times Someone Offered {#check-offered-times}

With an AI provider, when an email offers several meeting times, such as "1. Tuesday at 10 or 2. Wednesday at 3", its brief picks them up. Find Times lists each option with its number from the email.

- Every exact option is checked against your calendars and marked **Free** or **Conflict**, or **Outside your usual hours**.
- Conflicts, evenings, and weekends stay in the list so you can see why a time doesn't work.

An email can also offer dates with no times, such as "Dinner: Jan. 9, 15, 16". Each date is checked against the hours and default meeting length of the profile for that meal or coffee — or your account's profile when the email names none.

- A date that fits shows every free opening long enough for the meeting. One that doesn't says so.
- Tick a free date to offer it in your reply. A wholly free day is named by its date alone. A partly free day lists its free openings with their timezone.
- If the meal or coffee has no associated profile, choose hours on the card before the dates are checked.

1. Select the free times or dates you want to accept.
2. Click **Draft Reply With Selected Times** (or **Draft Reply With Selected Dates** when only dates are selected), or **Insert Selected Times** (**Insert Selected Dates**) while composing. The times are checked again first; if your calendar changed, the list updates for you to review.

- **Take one time:** select just that one and click **Accept & Add to Calendar**. The new event opens already filled in. Once you save it, a reply confirming the time you saved is drafted for you, even if you changed it.
- **Take one date:** select just that one and click **Choose a Time & Add to Calendar**. The new event opens at the first free time that day. Change it if you like. The reply confirms the time you saved, or only the date if you save an all-day event.

If the times don't look right, check the timezone and retry.

- If the email doesn't name a timezone, use **Change** beside **Times in …** to switch to the sender's timezone.
- **Check Again** repeats the check. **Find Other Times** searches your usual hours instead.
- If the offered times couldn't be verified, the brief still appears with a warning, and **Find Times** retries.

### Include Coworkers {#include-coworkers}

When writing to people at your work domain, **Include coworkers** lists them. Check who should be free too; the app checks their primary calendars alongside yours. A failure names the calendar and account; **Calendar check details** explains why. Unknown availability is not a promise that someone is free.

### Use Different Hours for Each Account {#availability-profiles}

If you meet at different times for different parts of your life, such as work hours on your work account and evenings for a personal one, keep a profile for each:

1. In **Settings → Availability → Profiles**, click **Add Profile**. The new profile starts with your current hours.
2. Name it, then set its **Available Hours**, and **Default Duration** (15 to 120 minutes, including 75).
3. In **Settings → Availability → Account Defaults**, choose the profile each mail account usually uses.

Find Times, checks of times someone offered, and **Find a time** in the event editor then use the profile of the account the email or event belongs to.

- To use other hours for one conversation or message, choose a profile under **Hours** in Find Times. The choice lasts until you quit ThreeStrands.
- Accounts without a profile of their own use the default one. **Make Default** changes which one that is.
- Timezone, **Drive Time Buffer**, and **Slot Increment**, under **Shared Settings**, apply to every profile, including meals and coffee profiles.
- Every calendar used for availability still counts as busy, whichever profile is in use. **Drive Time Buffer** reserves time before and after timed events with a location when suggesting times or checking conflicts.

For invitations to lunch, breakfast, dinner, or coffee, associate a profile in **Settings → Availability → Meeting Types**. **Edit Profile** there opens that profile’s hours.

- For example, keep lunch out of your normal meeting hours and create a Lunch profile containing only the times you want to offer for lunch.
- When Find Times with AI recognizes a lunch invitation, it uses that profile’s hours and shows **Hours: Lunch** above the time controls. Calendar conflicts and buffers still apply.
- If a recognized meeting type has no associated profile, choose hours on the card before searching. You can change the hours for that conversation or draft. **Use Automatic Hours** returns to automatic selection.
- If the selected hours have no openings, ThreeStrands shows no times rather than offering a different part of your day.

<ts-shot scene="find-times" alt="Find Times shows open calendar slots beside the conversation, with selected times ready for a reply."></ts-shot>

## Plan the Week {#plan-the-week}

Press <kbd>2</kbd> for the Calendar view. Choose **Day**, **3-Day**, **Workweek**, or **Week** — or press <kbd>-</kbd> and <kbd>=</kbd> to step backward and forward, and <kbd>t</kbd> to return to today. ThreeStrands remembers your choice.

- **Today** jumps back to the current date. **Calendars** shows or hides individual calendars.
- To jump to a date, click the month title or press <kbd>Shift+T</kbd>, type a date such as “Feb 12” and press <kbd>Enter</kbd>, or pick a day. Days that already have events carry a dot.
- When an account has every calendar turned off, the header says how many accounts are showing, such as *1 of 3 accounts*. **Calendars** shows the same count.
- **Show All** in that list turns each hidden account's primary calendar back on and leaves its other calendars alone.
- The schedule beside your mail shows the same calendars, says the same count, and has the same **Show All**.

The side panel beside the week resizes from its left edge. Drag it past that edge or press <kbd>\\</kbd> to hide it, and press <kbd>\\</kbd> again to bring it back.

<ts-shot scene="calendar-week" alt="A workweek calendar view across several calendars."></ts-shot>

## Create and Edit Events {#create-and-edit-events}

Press <kbd>b</kbd> in Mail, **Today**, or Calendar to create an event, or press <kbd>Shift+N</kbd> in Calendar or **Today**. You can also drag across the grid or click **New Event…**. Fill in the event, then click **Create event** or press <kbd>⌘/Ctrl + Enter</kbd>.

<ts-shot scene="calendar-create" alt="The Brightwater renewal call with Marcus invited, ready to create."></ts-shot>

- Events imported or extracted with a date but no specific time default to a regular timed slot, with **All day** unchecked until you mark it all-day.
- The **Calendar** list shows each account's primary calendar at the top.
- An event added from an email's Brief starts on the primary calendar of the account the email arrived on.
- An event opened from an email lets you jump back to the source email from its details.

As you type a **Location**, ThreeStrands suggests places:

- Your guests' contact locations and your own come ahead of places from your calendar events, each with the person's name before the address.
- Click the empty field, press <kbd>↓</kbd>, or type a space to see them all. Type part of a guest's name or address to narrow the list.
- Choose one with the arrow keys and <kbd>Enter</kbd>, or keep typing your own.
- A contact's **Location** suggests places from your calendar events as you type, the same way.

**Invite People** suggests your contacts and contact groups as you type:

- Suggestions include your contacts and contact groups, ranked by how often you email them, with saved contacts before people who are only in your mail history.
- Once someone is invited, the people you usually email with them come first, marked **Often emailed with**, ahead of pinned contacts.
- Press **Enter** or click a suggestion to add someone, or choose a group to invite everyone in it.
- Text that isn't an email address stays in the field with a note until you fix it.

When an email announces several events, **Get Brief** and **Ask About This Conversation** can offer each as an event at its stated time. Review each suggestion before adding it. A dated event without a time leaves **All day** unchecked by default.

Click **Find a time** while creating or editing an event with guests to see each guest's busy times beside yours for the week, with **Suggested times** inside your working hours. Guests whose calendars can't be checked are marked **Availability unknown**.

- Open an event you manage to edit or delete it. Moving the start moves the end with it, keeping the event's length.
- Choose **Reschedule** on a meeting you organize to open the editor with guests' availability already showing. Guests are notified of changes.
- Event details show who has answered: the guest count adds a tally such as "2 going, 1 not going", and each guest is marked **Going**, **Not going**, **Maybe**, or **Awaiting**.
- Click an event's address to open it in Google Maps in your browser. Placeholders like "TBD" and online meetings like "Zoom" stay plain text.

When you edit a repeating event you organize, choose **This Event** or **All Events** beside **Save Changes**. Changing all events updates every occurrence; occurrences you changed one at a time keep those changes. Deleting a repeating event offers **This Event**, **This and Following Events**, or **All Events**.

Drag a timed meeting you organize in the week view onto another day or time to reschedule it, keeping its length. Drops land only on a future start time. When the meeting has guests or repeats, confirm the new time first — for a repeating meeting, choose **This Event** or **All Events** — and guests are notified of the new time.

## Take Meeting Notes {#take-meeting-notes}

Use **Add Note** in the agenda or event details to add a line to that day's note, linking the event and its attendees.

- **Open Note** in event details opens the existing meeting note.
- **Series notes** lists notes from other events in a recurring series. Event details show notes about the current meeting too.
- **Record** starts [meeting recording](meeting-recording.html) on macOS.

See [Meeting Notes](notes.html#meeting-notes) for the writing and linking options.

## Prepare for a Meeting {#prepare-for-a-meeting}

Click **Prepare** in an event's details or beside an event in the agenda, or press <kbd>p</kbd> (also **Prepare for Meeting** in the command palette) while an event's details are open. Press <kbd>p</kbd> or <kbd>Escape</kbd> to close it. On **Today**, the meeting’s note icon opens its notes; in a daily note, click **Prepare** beside the meeting in the **Agenda** list (or **Prepare Meeting** on the event link in **Notes**) to prepare beside the editor.

<ts-shot scene="meeting-prep" alt="Preparation for the Brightwater renewal call with Marcus’s contact notes beside the calendar."></ts-shot>

Preparation lists:

- **This meeting**: the part of a note about this meeting, such as its line in a daily note and what you wrote under it, and the meeting note it links. Other entries in the same note are left out.
- **Previous meetings**: notes from earlier meetings in the same recurring series, newest first. A different event with the same title is never counted.
- **Related notes**: other non-series notes that link the meeting or mention the same attendees or topic.
- **Conversations**: the message the invitation came from, conversations whose subject names the meeting, such as its invitation, and recent mail with the attendees that shares a distinctive word with the meeting's title or includes all of them, from the last 90 days, in the calendar's own mail account. Other mail with the attendees is often about something else with the same colleagues, so it waits under **Other mail with attendees**, closed until you open it. Choose **Mail Accounts…** to look in other accounts; when the calendar has no matching mail account, choose one first.
- **Open promises**: promises found in your sent mail involving the attendees or topic.
- **Open commitments**: open tasks in this meeting's notes and on the invitation's conversation. Tasks on other conversations with attendees are listed separately under **Possibly related**, since they may be about something else.
- **Files**: attachments and files shared in those conversations or linked notes.

Opening Preparation reads local data without contacting the mail server or an AI provider or changing notes or events. Long lists say how many items they omit.

- **Add Note** in **This meeting** gives a meeting its first note.
- With [AI assistance](ai.html) enabled, **Prepare Agenda…** can generate a draft agenda from the sources you review, excluding notes marked **Exclude from AI**. Review the draft before inserting it into the meeting note.

## Follow Through After a Meeting {#follow-through}

**Follow-through** at the top of preparation says whether the meeting has been reviewed, and when. Click **Review Follow-through**, before or after the meeting, to write down its decisions and actions:

- Type them, or pick lines from the meeting's notes with **Add as Decision** and **Add as Task**.
- **Link Task** points at a task you already have instead of making another.
- Each action can be a **Task** (appears in **Tasks**), a **Checklist** item (stays in the note), **Waiting On** (becomes a waiting task with a follow-up date that the **Planning Inbox** shows only once that date arrives), or **Not Tracked** (for something someone else will do).

Nothing is filled in for you, and nobody is assigned anything.

Choose which of the meeting's notes to save to under **Save To**. The form shows exactly what it will add, and where:

- In a daily note, it goes right after the meeting's line.
- In a meeting note, it goes at the end, naming the meeting.
- Saving adds that one section and changes nothing else in the note.

**Undo** in the message that follows removes it, as long as the note hasn't changed since. If the meeting has no note yet, click **Add Note** first; what you typed is kept. A review you close without saving is kept on this computer for 14 days, so you can pick it up again, even after quitting, or click **Discard**.

A meeting counts as reviewed once one of its notes has a follow-through section, so it shows as reviewed on every device your notes sync to.

Click **Draft Follow-up** to write to the attendees. Review these before sending:

- The account to send from.
- The recipients: the meeting's other attendees, never your own addresses, and no Bcc.
- The subject and message, which starts from the decisions and actions you reviewed.

Choose a conversation under **Reply To** to reply there instead of starting a new message. **Open Draft** saves any message you were writing, then opens the follow-up in the composer, where you finish and send it as usual. Nothing is sent before you send it.

- Opening **Draft Follow-up** again for the same meeting resumes that draft. If it was sent or discarded, it says so and offers **New Draft**.
- Without a mail account, **Copy Text** copies the follow-up to paste elsewhere.

## Book Time for Tasks {#book-time-for-tasks}

Beside the week, under **Today's agenda**, **Open tasks** lists:

- Tasks in your **To Do** and **In Progress** columns.
- Open tasks from your notes, shown as "Note · " and the note's title.

Overdue and soonest due come first. Drag a task onto the calendar to block 30 minutes to work on it at that time, on its account's calendar. A task from a note goes on your default calendar.

- Click **Undo** in the message that follows to remove the block. Open the event and edit it to change its length.
- A task with time booked in the week you're viewing says when, such as "Booked Wed 10:00 am".
- Click a task instead to open **New Event** with its title, ready to pick a time yourself.
- Check the box beside a task to mark it done. It stays a moment, struck through, so you can uncheck it. Or click **Undo** in the message that follows.

Open the booked event to see its task under **Task**, and tick it off there when you're done.

- Removing the event leaves the task alone.
- Finishing the task leaves the event on your calendar.

## Answer Invitations {#answer-invitations}

When you read an invitation email, its card in the side panel offers:

- **Accept**, **Maybe**, and **Decline**, with your current answer selected.
- **Suggest a different time**, which prepares a reply with other times for you to review.

Unanswered invitations say **Not responded.** The card links the meeting and expands to show the event details. If your calendar doesn't return a matching invitation — for example, one it hides until you respond — click **Check Again**.

When an invitation looks like an event you already added, the **That day** section beside it marks the event **Same meeting?**.

- Click **Same Meeting** to stop showing it as a conflict, or **Different Meeting** to keep it visible.
- **Undo** reverses the choice.

In **Calendar**, open an event and choose **Going**, **Maybe**, or **Not going** under **Going?**, or click **That day** (or press <kbd>t</kbd>) in event details to jump the grid to the event's date.

You can make ThreeStrands the app that opens `.ics` invitation files in **Settings → Default Apps**. On Windows, that opens Windows Settings, where you choose ThreeStrands. An opened invitation shows whether it's already on your calendar, lets you answer it, or offers **Add to Calendar**.
