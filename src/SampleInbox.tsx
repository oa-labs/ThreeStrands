import { Archive, Mail, MailOpen, RotateCcw, Star } from "lucide-react";
import { useCallback, useMemo, useState, type ReactNode } from "react";
import { ActionButton, HoverTooltip } from "./AppChrome";
import { ContextRow, ContextSectionHeader } from "./ContextSections";
import type { Thread } from "./domain";
import { ICON_SIZE } from "./iconSizes";
import { formatShortcut } from "./shortcutLabels";
import { splitSubjectPrefix } from "./subjectPrefix";
import { ThreadList, ThreadRow } from "./ThreadList";
import { useWorkspaceCommands } from "./workspaceCommands";

type SampleContextTask = {
  id: string;
  title: string;
  due: string;
};

type SampleContextEmail = {
  id: string;
  title: string;
  date: string;
  detail: string;
};

type SampleMessage = {
  id: string;
  subject: string;
  snippet: string;
  sender: string;
  paragraphs: string[];
  context: {
    brief: string;
    task?: SampleContextTask;
    recentEmails: SampleContextEmail[];
  };
};

const SAMPLE_MESSAGES: SampleMessage[] = [
  {
    id: "sample-welcome",
    subject: "Welcome to ThreeStrands",
    snippet: `Press ${formatShortcut("j")} and ${formatShortcut("k")} to move between conversations in your inbox.`,
    sender: "ThreeStrands",
    paragraphs: [
      "Welcome to ThreeStrands — fast, private mail stored on this device and built for the keyboard.",
      `Press ${formatShortcut("j")} and ${formatShortcut("k")} (or the arrow keys) to move through these sample conversations, and press ${formatShortcut("Mod+k")} at any time to open the command palette.`,
    ],
    context: {
      brief: "Introduces keyboard navigation and the command palette across your inbox.",
      task: {
        id: "sample-task-archive",
        title: "Try archiving a sample conversation",
        due: "Today",
      },
      recentEmails: [
        {
          id: "sample-recent-1",
          title: "Try keyboard triage",
          date: "Today",
          detail: "Shortcuts for archiving, starring, and read status",
        },
        {
          id: "sample-recent-2",
          title: "Private and stored on this device",
          date: "Today",
          detail: "On-device database for fast offline search",
        },
      ],
    },
  },
  {
    id: "sample-triage",
    subject: "Try keyboard triage",
    snippet: `Press ${formatShortcut("e")} to archive, ${formatShortcut("Shift+e")} to undo, ${formatShortcut("s")} to star, and ${formatShortcut("u")} to mark unread.`,
    sender: "Keyboard Guide",
    paragraphs: [
      "Work through your inbox without leaving the keyboard:",
      `Press ${formatShortcut("e")} to archive this conversation, ${formatShortcut("Shift+e")} to bring it back, ${formatShortcut("s")} to star it, or ${formatShortcut("u")} to toggle read and unread.`,
    ],
    context: {
      brief: "Quick reference for single-key inbox actions and instant undo.",
      task: {
        id: "sample-task-palette",
        title: "Open the Command Palette",
        due: "Today",
      },
      recentEmails: [
        {
          id: "sample-recent-3",
          title: "Welcome to ThreeStrands",
          date: "Today",
          detail: "Getting oriented with keyboard navigation",
        },
      ],
    },
  },
  {
    id: "sample-local",
    subject: "Private and stored on this device",
    snippet: "Your mail, notes, and contacts live on this device.",
    sender: "ThreeStrands",
    paragraphs: [
      "ThreeStrands stores your mail in an encrypted on-device database so search and inbox actions stay fast even offline.",
      "Whenever you're ready to use your real inbox, choose Connect Mail Account above.",
    ],
    context: {
      brief: "Explains how on-device storage keeps search instant and private without a cloud relay.",
      recentEmails: [
        {
          id: "sample-recent-4",
          title: "Welcome to ThreeStrands",
          date: "Today",
          detail: "Getting oriented with keyboard navigation",
        },
        {
          id: "sample-recent-5",
          title: "Try keyboard triage",
          date: "Today",
          detail: "Shortcuts for archiving, starring, and read status",
        },
      ],
    },
  },
];

function buildSampleThreads(): Thread[] {
  const now = Date.now();
  return SAMPLE_MESSAGES.map((item, index) => {
    const timestamp = new Date(now - index * 12 * 60_000).toISOString();
    return {
      id: item.id,
      providerThreadId: item.id,
      subject: item.subject,
      snippet: item.snippet,
      participants: [item.sender],
      lastMessageAt: timestamp,
      lastReceivedAt: timestamp,
      unread: index === 0,
      starred: false,
      archived: false,
      trashed: false,
      labels: ["INBOX"],
      accountId: "sample",
      summary: null,
      summaryGeneratedAt: null,
      summaryRevision: null,
      hasAttachments: false,
    };
  });
}

export function SampleInbox({
  onConnectMail,
  onArchive,
  onboardingPanel,
}: {
  onConnectMail(): void;
  onArchive(): void;
  onboardingPanel?: ReactNode;
}) {
  const [threads, setThreads] = useState<Thread[]>(buildSampleThreads);
  const [selectedId, setSelectedId] = useState<string>(SAMPLE_MESSAGES[0]?.id ?? "");
  const [archivedStack, setArchivedStack] = useState<string[]>([]);
  const [completedTaskIds, setCompletedTaskIds] = useState<ReadonlySet<string>>(() => new Set());

  const visibleThreads = useMemo(() => threads.filter((thread) => !thread.archived), [threads]);
  const selectedThread = useMemo(
    () => visibleThreads.find((thread) => thread.id === selectedId) ?? visibleThreads[0] ?? null,
    [visibleThreads, selectedId],
  );
  const selectedBody = useMemo(
    () => SAMPLE_MESSAGES.find((item) => item.id === selectedThread?.id) ?? null,
    [selectedThread],
  );
  const subjectParts = selectedThread ? splitSubjectPrefix(selectedThread.subject) : null;

  const selectRelative = useCallback((delta: number) => {
    if (visibleThreads.length === 0) return;
    const currentIndex = selectedThread ? visibleThreads.findIndex((thread) => thread.id === selectedThread.id) : -1;
    const nextIndex = currentIndex === -1
      ? 0
      : Math.max(0, Math.min(visibleThreads.length - 1, currentIndex + delta));
    setSelectedId(visibleThreads[nextIndex]!.id);
  }, [visibleThreads, selectedThread]);

  const archiveSelected = useCallback(() => {
    if (!selectedThread) return;
    const currentIndex = visibleThreads.findIndex((thread) => thread.id === selectedThread.id);
    const nextSelection = visibleThreads[currentIndex + 1]?.id ?? visibleThreads[currentIndex - 1]?.id ?? "";
    setThreads((current) => current.map((item) => (
      item.id === selectedThread.id ? { ...item, archived: true } : item
    )));
    setArchivedStack((current) => [...current, selectedThread.id]);
    if (nextSelection) setSelectedId(nextSelection);
    onArchive();
  }, [selectedThread, visibleThreads, onArchive]);

  const unarchiveLast = useCallback(() => {
    const lastId = archivedStack[archivedStack.length - 1];
    if (!lastId) return;
    setArchivedStack((current) => current.slice(0, -1));
    setThreads((current) => current.map((item) => (
      item.id === lastId ? { ...item, archived: false } : item
    )));
    setSelectedId(lastId);
  }, [archivedStack]);

  const toggleStarSelected = useCallback(() => {
    if (!selectedThread) return;
    setThreads((current) => current.map((item) => (
      item.id === selectedThread.id ? { ...item, starred: !item.starred } : item
    )));
  }, [selectedThread]);

  const toggleReadSelected = useCallback(() => {
    if (!selectedThread) return;
    setThreads((current) => current.map((item) => (
      item.id === selectedThread.id ? { ...item, unread: !item.unread } : item
    )));
  }, [selectedThread]);

  const restoreSampleInbox = useCallback(() => {
    setThreads(buildSampleThreads());
    setArchivedStack([]);
    setSelectedId(SAMPLE_MESSAGES[0]?.id ?? "");
  }, []);

  const toggleSampleTask = useCallback((taskId: string) => {
    setCompletedTaskIds((current) => {
      const next = new Set(current);
      if (next.has(taskId)) next.delete(taskId);
      else next.add(taskId);
      return next;
    });
  }, []);

  useWorkspaceCommands("mail", {
    "thread.next": () => selectRelative(1),
    "thread.previous": () => selectRelative(-1),
    "thread.archive": selectedThread ? archiveSelected : undefined,
    "thread.unarchive": archivedStack.length > 0 ? unarchiveLast : undefined,
    "thread.star": selectedThread ? toggleStarSelected : undefined,
    "thread.read": selectedThread ? toggleReadSelected : undefined,
  });

  return (
    <>
      <section id="inbox-panel" className="thread-column" aria-label="Inbox">
        <div className="sample-inbox-banner" role="region" aria-label="Sample Inbox">
          <div className="sample-inbox-banner-text">
            <strong>Sample Inbox</strong>
            <span>Try keyboard shortcuts and the context panel before connecting mail.</span>
          </div>
          <button type="button" className="btn btn-primary btn-sm" onClick={onConnectMail}>
            Connect Mail Account
          </button>
        </div>
        <header className="thread-header">
          <div className="thread-header-title">
            <div className="mailbox-heading">
              <div className="mailbox-heading-context" />
              <div className="mailbox-title-row">
                <h1>{visibleThreads.length} {visibleThreads.length === 1 ? "conversation" : "conversations"}</h1>
              </div>
            </div>
          </div>
        </header>
        <ThreadList role="listbox" aria-label="Inbox">
          {visibleThreads.length === 0 ? (
            <div className="sample-inbox-empty">
              <p>You’ve cleared the sample inbox.</p>
              <div className="sample-inbox-empty-actions">
                <button type="button" className="btn btn-primary" onClick={onConnectMail}>
                  Connect Mail Account
                </button>
                <button type="button" className="btn" onClick={restoreSampleInbox}>
                  <RotateCcw size={ICON_SIZE.sm} aria-hidden="true" />
                  Restore Sample Inbox
                </button>
              </div>
            </div>
          ) : (
            visibleThreads.map((thread) => (
              <ThreadRow
                key={thread.id}
                thread={thread}
                selected={thread.id === selectedThread?.id}
                checked={false}
                showAccount={false}
                onSelect={setSelectedId}
                onToggleCheck={() => {}}
              />
            ))
          )}
        </ThreadList>
      </section>

      <section className="reader" aria-label="Conversation">
        {selectedThread && selectedBody ? (
          <>
            <header className="reader-header">
              <div className="reader-heading">
                <div className="reader-eyebrow" />
                <div className="subject-row">
                  <h2 title={selectedThread.subject}>{subjectParts?.prefix ? <span className="subject-prefix">{subjectParts.prefix}</span> : null}{subjectParts?.remainder}</h2>
                  <div className="reader-actions">
                    <div className="reader-action-group">
                      <HoverTooltip label={selectedThread.starred ? "Unstar" : "Star"} shortcut="s" placement="bottom">
                        <ActionButton
                          label={selectedThread.starred ? "Unstar" : "Star"}
                          shortcut="s"
                          onClick={toggleStarSelected}
                        >
                          <Star size={ICON_SIZE.lg} fill={selectedThread.starred ? "currentColor" : "none"} />
                        </ActionButton>
                      </HoverTooltip>
                      <HoverTooltip label={selectedThread.unread ? "Mark read" : "Mark unread"} shortcut="u" placement="bottom">
                        <ActionButton
                          label={selectedThread.unread ? "Mark Read" : "Mark Unread"}
                          shortcut="u"
                          onClick={toggleReadSelected}
                        >
                          {selectedThread.unread ? <MailOpen size={ICON_SIZE.lg} /> : <Mail size={ICON_SIZE.lg} />}
                        </ActionButton>
                      </HoverTooltip>
                    </div>
                    <div className="reader-action-group">
                      <HoverTooltip label="Archive" shortcut="e" placement="bottom">
                        <ActionButton label="Archive" shortcut="e" onClick={archiveSelected}>
                          <Archive size={ICON_SIZE.lg} />
                        </ActionButton>
                      </HoverTooltip>
                    </div>
                  </div>
                </div>
              </div>
            </header>
            <div className="message-stack">
              <article className="message sample-message">
                <header>
                  <div className="message-header-details">
                    <div className="message-sender-row">
                      <strong>{selectedBody.sender}</strong>
                    </div>
                    <div className="message-recipients">to You</div>
                  </div>
                </header>
                <div className="sample-message-body">
                  {selectedBody.paragraphs.map((paragraph, index) => (
                    <p key={index}>{paragraph}</p>
                  ))}
                </div>
              </article>
            </div>
          </>
        ) : (
          <div className="inbox-zero-empty">
            <p className="inbox-zero-title">Sample inbox cleared</p>
            <p className="inbox-zero-subtitle">Connect your mail account or restore the sample threads to keep exploring.</p>
          </div>
        )}
      </section>

      <aside id="mail-side-panel" className="context-panel" aria-label="Conversation Context">
        {onboardingPanel}
        {selectedBody ? (
          <>
            <section className="context-section thread-assist" aria-label="Brief">
              <ContextSectionHeader title="Brief" />
              <p className="thread-assist-summary thread-assist-summary-paragraph">{selectedBody.context.brief}</p>
            </section>
            {selectedBody.context.task ? (
              <section className="context-section" aria-label="Tasks">
                <ContextSectionHeader title="Tasks" count={1} />
                <ContextRow
                  className={completedTaskIds.has(selectedBody.context.task.id) ? "context-task context-task-done" : "context-task"}
                  control={
                    <input
                      type="checkbox"
                      aria-label={selectedBody.context.task.title}
                      checked={completedTaskIds.has(selectedBody.context.task.id)}
                      onChange={() => toggleSampleTask(selectedBody.context.task!.id)}
                    />
                  }
                  title={selectedBody.context.task.title}
                  wrapTitle
                  date={`Due ${selectedBody.context.task.due}`}
                />
              </section>
            ) : null}
            {selectedBody.context.recentEmails.length > 0 ? (
              <section className="context-section" aria-label="Recent Emails">
                <ContextSectionHeader title="Recent Emails" count={selectedBody.context.recentEmails.length} />
                {selectedBody.context.recentEmails.map((item) => (
                  <ContextRow
                    key={item.id}
                    title={item.title}
                    date={item.date}
                    detail={item.detail}
                  />
                ))}
              </section>
            ) : null}
          </>
        ) : null}
      </aside>
    </>
  );
}
