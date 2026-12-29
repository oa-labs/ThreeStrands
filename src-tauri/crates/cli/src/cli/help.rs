//! Per-command help text for the `threestrands` CLI.
//!
//! Every line of every topic is at most 80 columns (asserted in the
//! unit tests). Unknown topics return `None` so the caller can fall
//! back to a usage error naming the topic.

const TOP_HELP: &str = "\
threestrands <command> [options]

Commands:
  status      server version, access level, and tool count
  accounts    list visible mail accounts
  mail        list, search, read, and organize mail
  drafts      list, create, update, send, and discard drafts
  tasks       list, create, and update tasks
  notes       search, read, create, and update notes
  calendar    list events, availability, and RSVPs
  contacts    search contacts and sender history
  meetings    recordings, transcripts, and follow-through
  sync        mail sync status and controls
  proposals   review staged proposals
  events      stream backend events as NDJSON
  tool        list tools, show a schema, call a tool

Global flags (anywhere before --):
  --profile <NAME>, --profile-dir <DIR>, --json, --compact

Bare mail/drafts/tasks/notes/calendar/contacts/meetings
default to list; `ls` aliases list in each group.
Short flags: -n is --limit and -a is --account where offered.

Run `threestrands <command> --help` for command options.";

const STATUS_HELP: &str = "\
status - server info

Prints version, access level, token label, tool
count, and available event topics. No arguments.";

const ACCOUNTS_HELP: &str = "\
accounts - visible accounts

  accounts [list]

Lists the mail accounts visible to the CLI token.";

const MAIL_HELP: &str = "\
mail - read and organize threads

  mail list [--view V] [--split ID] [--account A]
            [--unread] [--starred] [--limit N] [--offset N]
  mail search <QUERY> [--account A] [--limit N]
            [--offset N] [--include-server] [--include-archived]
  mail get <THREAD_ID> [--limit N] [--offset N]
  mail message <MESSAGE_ID> --thread-id <THREAD_ID>
            [--include-quoted]
  mail attachment <MESSAGE_ID> <ATTACHMENT_ID>
  mail labels [--account A]
  mail splits
  mail archive|unarchive|read|unread|star|unstar <ID>...
  mail label <ID>... --add <LABEL> [--remove <LABEL>]
  mail trash <ID>... [--restore]
  mail snooze <ID>... --until <RFC3339|preset|30m|2h|3d>
            presets: later, later-today, tomorrow,
            next-week, next-month (future only);
            durations and local YYYY-MM-DDTHH:MM work too
  mail unsnooze <ID>...
  mail trust <MESSAGE_ID>
  mail sender-history <EMAIL> --account <A> [--limit N]

Views: inbox, starred, sent, snoozed, trash, all_mail,
today (use --view; --starred selects starred).";

const DRAFTS_HELP: &str = "\
drafts - manage drafts

  drafts list [--account A] [--limit N] [--offset N]
  drafts get <DRAFT_ID>
  drafts create [--account A] [--from A] [--mode M]
            [--to A]... [--cc A]... [--bcc A]...
            [--subject S] [--body T|--body-file P|--body-stdin]
            [--body-format text|markdown]
            [--reply-to ID] [--thread-id ID] [--message-id ID]
  drafts update <DRAFT_ID> --expected-revision N [...]
  drafts discard <DRAFT_ID>
  drafts send <DRAFT_ID> --expected-revision N
            [--stage] [--reason R] [--archive]
            [--schedule T] [--schedule-json JSON]
            (T is YYYY-MM-DDTHH:MM, space allowed too;
             zone via --schedule-time-zone/--tz or <T>@<TZ>,
             defaulting to the local zone)
  drafts status [--approval-id ID] [--outbox-id ID]
            (one of the two ids is required)
  drafts cancel [--approval-id ID] [--outbox-id ID]
            (one of the two ids is required)
  drafts snippets

Modes: new, reply, replyAll, forward.
reply/replyAll/forward need --thread-id, or
--message-id with --account.
drafts send always stages for review in Inbox Assistants
(--stage is accepted as a no-op).";

const TASKS_HELP: &str = "\
tasks - workspace tasks

  tasks list [--account A] [--status S] [--limit N] [--offset N]
  tasks create <TITLE>... [--account A] [--notes T]
            [--kind action|follow_up|waiting_for]
            [--due-kind none|date|datetime] [--due VALUE]
            [--due-value VALUE] [--time-zone TZ]
            [--repeat-interval-days N] [--thread-id ID]
            [--goal-id ID]
  tasks update <TASK_ID> [--title T] [--notes T] [--kind K]
            [--status open|in_progress|completed|cancelled] [...]
  tasks promises [--account A] [--limit N] [--offset N]
  tasks today [--account A] [--limit N] [--offset N]

--due YYYY-MM-DD implies due-kind date;
a --due with T implies datetime.
--due also takes today/tomorrow/yesterday or
YYYY-MM-DD HH:MM (zone defaults to the local zone).";

const NOTES_HELP: &str = "\
notes - notes and daily notes

  notes list [--filter recent|starred|daily_dates]
            [--from DATE] [--to DATE] [--limit N] [--offset N]
            (daily_dates bounds take today/tomorrow/
             yesterday or YYYY-MM-DD; default last 30 days)
  notes search <QUERY> [--limit N] [--offset N]
  notes get <NOTE_ID>
  notes daily [DATE] (defaults to today;
            today/tomorrow/yesterday also work)
  notes create --title T --body T
            (--body-file P and --body-stdin also work;
             positional TITLE [BODY...] works too;
             title is shown separately — omit a leading # title in body)
  notes update <NOTE_ID> --expected-updated-at TS
            [--title T] [--body T] (title or body required;
             --revision aliases --expected-updated-at)
  notes append-daily [DATE] --text T [--expected-updated-at TS]
            (--body/--content spellings feed the same text;
             date defaults to today, keywords work too;
             --revision aliases --expected-updated-at)
  notes add --thread-id T --message-id M --date-label L
            (--target-note-id N | --new-note-title T)
            [--expected-updated-at TS] [--quote Q]
            [--draft-body T|--draft-body-file P|--draft-body-stdin]
            [--include-source]
            (--revision aliases --expected-updated-at)";

const CALENDAR_HELP: &str = "\
calendar - events and availability

  calendar list [--from T] [--to T] [--time-zone TZ]
            [--today | --yesterday | --week | --days N]
  calendar availability [--from T] [--to T] [--time-zone TZ]
            [--today | --yesterday | --week | --days N]
            [--attendee A]...
            [--duration-minutes N] [--slot-increment-minutes N]
            [--drive-time-buffer-minutes N] [--in-person]
            [--working-window DOW:HH:MM-HH:MM]...
            [--working-window-json JSON]...
  calendar create --title T --start T [--end T | --duration D]
            [--account A] [--calendar C] [--all-day] [--tz TZ]
            [--location L] [--description T] [--attendee A]...
            [--stage] [--reason R]
  calendar update <EVENT_ID> --title T --start T
            (--end T | --duration D) [...]
  calendar respond <EVENT_ID> accepted|declined|tentative

Attendee-emailing writes always stage for review in
Inbox Assistants (--stage is accepted as a no-op).
calendar list/availability default to the next 7 days in
the local timezone; --from/--to accept RFC3339, dates,
today/tomorrow/yesterday, or local datetimes.
Create defaults end to start + 30m (timed) or +1 day
(all-day); --duration (--duration-minutes) takes 30m,
1h, 1h30m, or minutes. Start must precede end. Timed
bounds take RFC3339 or local datetimes; all-day bounds
take dates or keywords.
calendar update replaces fields in full: omitted
optional fields clear, and --all-day resets when omitted.";

const CONTACTS_HELP: &str = "\
contacts - contacts and sender history

  contacts list [--limit N] [--offset N]
  contacts search [QUERY] [--limit N] [--offset N]
  contacts timeline <CONTACT_ID> [--account A]
            [--limit N] [--offset N]
  contacts keep-in-touch [--limit N] [--offset N]
  contacts sender-history <EMAIL> --account <A> [--limit N]";

const MEETINGS_HELP: &str = "\
meetings - recordings and follow-through

  meetings list [--account A] [--calendar C] [--event-id E]
            [--series S] [--limit N] [--offset N]
            (--event-ref-json JSON also works)
  meetings transcript <RECORDING_ID> [--limit N] [--offset N]
  meetings context --account A --calendar C --event-id E
            [--series S]
  meetings save-follow-through --account A --calendar C
            --event-id E --destination-note-id N
            --expected-revision REV --meeting NAME
            [--operation-id ID] [--date YYYY-MM-DD]
            (date defaults to today and operation-id to a
             fresh UUID; today/tomorrow/yesterday work;
             --account-id/-a spell --account;
             --revision aliases --expected-revision)
            [--summary T] [--recording-id ID] [--attach-transcript]
            items: --items-json JSON_ARRAY, or repeatable
            --item JSON, --decision/--task/--checklist/
            --action/--question TEXT, --task-origin O
            (after a --task), one --link-task +
            --link-title pair, one --waiting TEXT with
            --waiting-follow-up DATE --waiting-account A";

const SYNC_HELP: &str = "\
sync - mail synchronization

  sync status [--account A]
  sync now [--account A] [--catch-up]
  sync flush [--account A]";

const PROPOSALS_HELP: &str = "\
proposals - staged proposal review

  proposals list [--source all|mcp|inbox_assistants]
            [--state pending|resolved|all]
            [--account A] [--limit N] [--offset N]
  proposals get <PROPOSAL_ID>
  proposals cancel <PROPOSAL_ID>
  proposals assistants [--account A]";

const EVENTS_HELP: &str = "\
events - stream backend events as NDJSON

  events [--topic TOPIC]... [--account A]
         [--limit N] [--timeout SECS]

Topics: mail.changed, snooze.woke, sync.activity,
labels.changed, recording.changed, drafts.changed,
tasks.changed, notes.changed, calendar.changed,
proposals.changed, sync.replicated.
Exit 124 when --timeout elapses before --limit.";

const TOOL_HELP: &str = "\
tool - raw tool access

  tool list
  tool schema <NAME>
  tool call <NAME> [--args JSON | --args-file PATH | --stdin]";

/// Returns help text for a command-group topic, the top-level
/// summary for `None` / empty topics, or `None` for unknown
/// topics. A trailing subcommand word is ignored (`mail list`
/// answers the `mail` text); singular group names alias their
/// plural (`task`, `note`, ...).
#[allow(dead_code)]
pub fn command_help(topic: Option<&str>) -> Option<&'static str> {
    let Some(topic) = topic else {
        return Some(TOP_HELP);
    };
    let normalized = topic.trim().to_ascii_lowercase();
    let head = normalized.split_whitespace().next().unwrap_or("");
    match head {
        "" | "help" | "top" | "top-level" => Some(TOP_HELP),
        "status" => Some(STATUS_HELP),
        "accounts" | "account" => Some(ACCOUNTS_HELP),
        "mail" => Some(MAIL_HELP),
        "drafts" | "draft" => Some(DRAFTS_HELP),
        "tasks" | "task" => Some(TASKS_HELP),
        "notes" | "note" => Some(NOTES_HELP),
        "calendar" | "cal" => Some(CALENDAR_HELP),
        "contacts" | "contact" => Some(CONTACTS_HELP),
        "meetings" | "meeting" => Some(MEETINGS_HELP),
        "sync" => Some(SYNC_HELP),
        "proposals" | "proposal" => Some(PROPOSALS_HELP),
        "events" | "event" => Some(EVENTS_HELP),
        "tool" | "tools" => Some(TOOL_HELP),
        _ => None,
    }
}

#[cfg(test)]
#[cfg(desktop)]
mod tests {
    use super::*;

    const TOPICS: &[Option<&str>] = &[
        None,
        Some(""),
        Some("help"),
        Some("status"),
        Some("accounts"),
        Some("mail"),
        Some("drafts"),
        Some("tasks"),
        Some("notes"),
        Some("calendar"),
        Some("contacts"),
        Some("meetings"),
        Some("sync"),
        Some("proposals"),
        Some("events"),
        Some("tool"),
    ];

    #[test]
    fn every_topic_has_help_within_80_columns() {
        for topic in TOPICS {
            let text =
                command_help(*topic).unwrap_or_else(|| panic!("missing help for topic {topic:?}"));
            assert!(!text.is_empty(), "empty help for {topic:?}");
            for line in text.lines() {
                assert!(
                    line.chars().count() <= 80,
                    "line over 80 columns for {topic:?}: {line:?} ({} chars)",
                    line.chars().count()
                );
            }
        }
    }

    #[test]
    fn unknown_topics_return_none() {
        assert_eq!(command_help(Some("bogus")), None);
        assert_eq!(command_help(Some("mailbox")), None);
        assert_eq!(command_help(Some("--bogus")), None);
    }

    #[test]
    fn aliases_and_subcommand_topics_resolve() {
        assert_eq!(command_help(Some("mail list")), command_help(Some("mail")));
        assert_eq!(command_help(Some("  MAIL  ")), command_help(Some("mail")));
        assert_eq!(command_help(Some("task")), command_help(Some("tasks")));
        assert_eq!(command_help(Some("draft")), command_help(Some("drafts")));
        assert!(command_help(None).expect("top-level help").contains("mail"));
    }

    #[test]
    fn help_documents_refused_and_required_flags() {
        let mail = command_help(Some("mail")).expect("mail help");
        assert!(!mail.contains("--label"), "{mail}");
        assert!(mail.contains("--include-archived"), "{mail}");
        assert!(!mail.contains("mail splits [--account"), "{mail}");
        assert!(mail.contains("later-today"), "{mail}");

        let drafts = command_help(Some("drafts")).expect("drafts help");
        assert!(
            drafts.contains("one of the two ids is required"),
            "{drafts}"
        );
        assert!(!drafts.contains("drafts snippets [--account"), "{drafts}");
        assert!(
            !drafts.contains("drafts discard <DRAFT_ID> [--expected-revision"),
            "{drafts}"
        );

        let notes = command_help(Some("notes")).expect("notes help");
        assert!(notes.contains("daily_dates bounds take"), "{notes}");
        assert!(notes.contains("title or body required"), "{notes}");
        assert!(notes.contains("--draft-body-file"), "{notes}");
        assert!(notes.contains("--draft-body-stdin"), "{notes}");

        let calendar = command_help(Some("calendar")).expect("calendar help");
        assert!(calendar.contains("--working-window-json"), "{calendar}");
        assert!(calendar.contains("optional fields clear"), "{calendar}");
        assert!(calendar.contains("--yesterday"), "{calendar}");
        assert!(calendar.contains("--duration"), "{calendar}");
        assert!(calendar.contains("start + 30m"), "{calendar}");

        let meetings = command_help(Some("meetings")).expect("meetings help");
        assert!(meetings.contains("--task-origin"), "{meetings}");
        assert!(meetings.contains("defaults to today"), "{meetings}");

        assert!(mail.contains("30m"), "{mail}");
        assert!(notes.contains("[DATE]"), "{notes}");
        let top = command_help(None).expect("top-level help");
        assert!(top.contains("`ls`"), "{top}");
    }
}
