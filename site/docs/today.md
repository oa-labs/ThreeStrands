---
title: Plan Your Day with Today
nav: Today
summary: Plan from an inbox of tasks, emails, contacts, commitments, and meetings beside the day's agenda or daily note, and prepare for meetings alongside their notes.
reviewed: next
---

## Open Today {#open-today}

Click **Today** in the sidebar or press <kbd>0</kbd>.

- **Start on Today every time:** choose **Today** under **Settings → Appearance → Start With**. Otherwise the app remembers the view you last used.
- **Header sky:** for an optional backdrop that follows the time of day, see [Add a Header Backdrop](appearance.html#today-backdrop).

<ts-shot scene="today" alt="Today with the Planning Inbox of tasks, emails, and contacts on the left and the day's agenda on the right."></ts-shot>

Today has two columns:

- **Planning Inbox** (left), with a **Done Today** card below it on today and past days.
- **Agenda** (right), the larger column. Switch it to that day's **Daily Note** with <kbd>Tab</kbd> or <kbd>Shift + Tab</kbd>, or click the hint beside the date controls. Click **Open in Notes** to jump into the full note editor. While you're writing in the note, press <kbd>Escape</kbd> first.

Pull down on Today to refresh it. Your filter, selection, and unfinished edits stay as they were.

Today shortcuts:

- <kbd>←</kbd> / <kbd>→</kbd> or <kbd>[</kbd> / <kbd>]</kbd> — move between filters
- <kbd>j</kbd> / <kbd>k</kbd> — move through items
- <kbd>Enter</kbd> or <kbd>o</kbd> — open
- <kbd>e</kbd> — mark done or dismiss
- <kbd>s</kbd> — schedule
- <kbd>a</kbd> — add to or remove from today's plan
- <kbd>#</kbd> — remove from today's plan or dismiss
- <kbd>d</kbd> — create a task
- <kbd>t</kbd> — return to today
- <kbd>b</kbd> or <kbd>Shift + n</kbd> — create an event
- <kbd>Escape</kbd> — clear focus or step out of editing

## Read Your Day {#read-your-day}

Browse other days with **Previous Day** and **Next Day** beside the date, or press <kbd>-</kbd> and <kbd>=</kbd>. Press **Today** to return.

- Today keeps the day you picked until midnight, and the date controls stay in the same place on every day.
- **Open Calendar** opens the full calendar at that date.
The agenda needs a [calendar connection](calendar.html#connect-google-calendar) (Google Calendar or Microsoft Calendar).

- The agenda shows the day as a time grid with a **Now** line. It opens on your working hours (the **Default** profile in **Settings → Availability → Profiles**), starting a little before now once the working day has begun, and shades the time outside them. Without working hours, it opens on now. When meetings are scrolled out of view above or below, a small button takes you to them.
- Finished and declined meetings are dimmed. A short meeting shows its start time after its title. A meeting that starts well after another has begun sits on top of it, so both keep readable titles.
- Your Google Calendar working location, such as *Office*, isn't a meeting, so it doesn't take up the agenda or count as one.
- Click a meeting’s title to open it in Calendar. Each meeting’s note icon opens its existing note, or adds the meeting to its daily note and opens it. On macOS, a **Record** button starts [meeting recording](meeting-recording.html). See [Meeting Notes](notes.html#meeting-notes) and [Get Ready for Meetings](#get-ready-for-meetings).
- Time you booked for a task shows a task button that opens the task.
- In a narrow window, the agenda gives way to a list of the day's events, which marks overlapping meetings and says when a session will be **Recorded**. Dragging onto the day isn't available there; **Schedule** still works.

### Add Events {#add-events}

Click or drag on the agenda to create an event at that time, or click **+** beside the date controls. Either opens the calendar form on the day you're viewing.

## Plan Your Day {#plan-your-day}

The **Planning Inbox** is one list of active, unscheduled work.

- Items you chose for today come first; other tasks, emails, and contacts follow.
- An item appears once, even when it is both planned and offered by another source.
- Scheduled work moves to the agenda without completing its source.
- Task actions appear when you point at a task, and overdue dates are marked.

### Work through the Planning Inbox {#work-through-the-planning-inbox}

- Type in the **Add a task** field at the end of the list and press <kbd>Enter</kbd> to create a task.
- Check a task off on its card. Click a card to open its task, note, conversation, or contact.
- Check an email suggestion off to record its work as a completed task:
  - **Starred conversation:** opens the task form first. **Cancel** leaves it alone.
  - **Promise:** creates a task linked to its sent message and completes that task.
  - Neither flow changes the email's read, star, or archive state, adds it to the plan, or books time.
  - Completed work from the current message stops being suggested. A later message can offer new work.
- The **Schedule** icon reserves the next free half hour today, on the quarter hour, within your working hours and around meetings.
  - If no half hour is left, Today says so. If the calendar couldn't be read, free time is unknown.
  - **Undo** removes the block and returns the item to the inbox.
- The card’s **⋯** menu holds secondary actions:
  - **Add to Today's Plan** and **Remove from Today's Plan**.
  - **Write Email** on tasks, starting a **Done by email** compose draft.
  - For a promise, **Make a Task** and **Dismiss**.
  - Removing an item from the plan keeps its source task, email, or contact.
  - When you send an email started from a task or check-in, check-ins finish automatically and tasks show a **Mark Done** notice in case you want to complete them.

The plan remains the **Plan** section of today's daily note in [Notes](notes.html). Planning something never changes its due date, and hiding a scheduled card never completes or deletes its source.

### Filter the Inbox {#add-to-the-plan}

Use the filters above the list:

- **All** combines tasks, emails, and contacts, with each item appearing once.
- **Tasks** includes open tasks, including goal tasks and tasks in any note. Square `[ ]` checklists stay local to their notes.
- **Emails** includes starred conversations and promises not yet turned into tasks. A conversation that already has an open task appears under **Tasks**. Scheduling a starred conversation opens its task form first; **Cancel** writes nothing and books no time.
- **From Meetings** includes tasks suggested by meeting recaps, so they no longer crowd **All** and **Tasks**.
- **Contacts** includes people due for a check-in, and says when you're up to date with your keep-in-touch goals. Sending an email to someone due for a check-in marks that check-in complete.
- **Commitments** shows recent promises, tracked commitments, follow-ups due, and possible replies to starred conversations.
  - Open a row for its source or task, turn a promise into a task, or add it to your plan. Use **⋯** to draft a reply or dismiss a suggestion.
  - Dismissal is device-local and applies to that message.
  - Reply suggestions can use a Brief you already ran and work with local mail even when AI is off.
- **Meetings** shows the day's meetings alongside quick actions to open notes or start preparation.

The count follows the active filter. A plus means **Show More** can load more items. Booked work appears on the agenda. Use the arrow keys, <kbd>Home</kbd>, and <kbd>End</kbd> to switch filters. Today remembers your choice.

### Book Time by Dragging {#book-time-by-dragging}

Drag a card onto the agenda to reserve half an hour at that time. This works on today or a future day you've browsed to, including outside working hours when you choose to.

- A small label follows the pointer while you drag. Press <kbd>Escape</kbd> to cancel.
- Scheduling also adds the item to that day's plan.
- A contact card books a check-in without creating a task.
- If the plan can't be changed, the time stays booked. Use **Open Note** to resolve the note.
- **Schedule** offers the same booking from the keyboard.

### Done Today {#done-today}

On today and past days, the **Done Today** card under the Planning Inbox lists what you finished on the day the agenda shows:

- Tasks you completed, emails you sent, notes you created, and starred notes you edited.
- Its title reads **Done** on other days, and it hides on future days.
- It has its own filters, independent of the Planning Inbox filter.
- Uncheck a task to reopen it. When you check something off, its title briefly carries over into the card.

## Get Ready for Meetings {#get-ready-for-meetings}

Use the note icon on a meeting in the **Agenda** to open its existing note, or start its entry in the daily note. Press <kbd>p</kbd> on Today for the meeting in focus, or the next meeting if none is focused. The note opens at the meeting’s link.

- In a daily note, click **Prepare** next to a meeting in the **Agenda** list (or the **Prepare Meeting** icon in **Links**) to open [preparation](calendar.html#prepare-for-a-meeting) in the side panel. The editor stays visible, so you can write while reviewing previous notes, related conversations, files, open promises, and commitments.
- **Close Preparation** or <kbd>Escape</kbd> returns to note details. If you open a source, **Back to Meeting** restores the original note and its preparation.
- Working locations, such as **Home** or **Office**, aren't meetings, so they offer no **Prepare** or **Add Note**; clicking one opens it in Calendar.

Email and ordinary task candidates follow the selected mail account. The agenda shows all selected calendars.

## You Said You Would {#you-said-you-would}

In the **Emails** and **Commitments** filters, **You Said You Would** finds promises in your own sent mail from the last two weeks, such as “I'll send the report over,” when you have not written to that person since.

- Click one to open its conversation, turn it into a task, add it to your plan, or dismiss it.
- Review the suggestion; it may not know you already finished the work elsewhere.

> **Note** Detection runs on your computer without AI.

Turn on **Verify commitments with AI** under **Settings → AI Features → Settings & Models** to catch more ways of phrasing a promise and filter out remarks that aren't commitments. Your [fast model](ai.html) checks each possible commitment once before it appears.
