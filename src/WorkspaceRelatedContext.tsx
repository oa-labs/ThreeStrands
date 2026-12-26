import { useEffect, useRef, useState } from "react";
import { MessageSquareText } from "lucide-react";
import { mailClient } from "./data/client";
import type { WorkspaceContextTarget, WorkspaceConversation, WorkspaceFile } from "./domain";
import { ContextRow, ContextSection } from "./ContextSections";
import { AttachmentIcon } from "./AttachmentIcon";
import { FileStarButton, FILES_CHANGED } from "./FileStarButton";
import { CONTEXT_POLICY, contextQuery, meetingFiles, rankContext, sharedReason } from "./workspaceContextPolicy";
import { errorMessage } from "./errors";
import { formatHistoryDate } from "./contactContext";
import { formatAttachmentSize } from "./threadPresentation";
import { ICON_SIZE } from "./iconSizes";
import { attachmentMeetingTitle } from "./invitationTitle";

export function WorkspaceFileRow({ file, showReason = true, onOpenThread }: { file: WorkspaceFile; showReason?: boolean; onOpenThread(id: string): void }) {
  const [error, setError] = useState<string | null>(null);
  return <>
    <ContextRow icon={<AttachmentIcon filename={file.attachment.filename} mimeType={file.attachment.mimeType} size="sm" />}
      title={attachmentMeetingTitle(file) ?? file.attachment.filename} date={formatHistoryDate(file.sentAt)} detail={`${showReason && file.reason ? `${file.reason} · ` : ""}${formatAttachmentSize(file.attachment.size)} · ${file.accountId}`}
      onActivate={() => { void mailClient.openAttachment(file.messageId, file.attachment.id).catch((reason) => setError(errorMessage(reason))); }}
      actions={[
        <button key="show" type="button" className="btn-icon btn-icon-sm" aria-label={`Show the email with ${file.attachment.filename}`} onClick={() => onOpenThread(file.threadId)}><MessageSquareText size={ICON_SIZE.sm} /></button>,
        <FileStarButton key="star" accountId={file.accountId} messageId={file.messageId} attachmentId={file.attachment.id} filename={file.attachment.filename} starred={file.starred} />,
      ]} />
    {error ? <p className="form-error" role="alert">{error}</p> : null}
  </>;
}

/** The conversation a task came from, shown first in Conversations instead of as its own section. */
export type WorkspaceContextSource = { threadId: string; subject: string | null; excerpt: string | null };

export function WorkspaceRelatedContext({ target, accountIds, onOpenThread, source, pinnedAttachments = [] }: { target: WorkspaceContextTarget; accountIds: string[]; onOpenThread(id: string): void; source?: WorkspaceContextSource; /** Task files pinned from mail, already shown with the task; their mail originals stay out of Files. */ pinnedAttachments?: readonly { sourceMessageId?: string; sourceAttachmentId?: string }[] }) {
  const [conversations, setConversations] = useState<WorkspaceConversation[]>([]);
  const [files, setFiles] = useState<WorkspaceFile[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [fileError, setFileError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [revision, setRevision] = useState(0);
  const requestKey = JSON.stringify(contextQuery(target, accountIds));
  // A different target clears at once; a same-target reload (revision bump) keeps its rows.
  const lastRequestKey = useRef(requestKey);
  if (lastRequestKey.current !== requestKey) { lastRequestKey.current = requestKey; setConversations([]); setFiles([]); setError(null); setFileError(null); setLoading(true); }
  const sourceMessage = target.kind === "task" ? target.task.sourceMessageId : target.event.sourceMessageId;
  const meeting = target.kind === "meeting";
  useEffect(() => {
    const changed = () => setRevision((value) => value + 1);
    window.addEventListener(FILES_CHANGED, changed);
    return () => window.removeEventListener(FILES_CHANGED, changed);
  }, []);
  useEffect(() => {
    let active = true;
    setError(null); setFileError(null); setLoading(true);
    const timer = window.setTimeout(() => {
      const query = JSON.parse(requestKey) as ReturnType<typeof contextQuery>;
      void mailClient.contextCandidates(query).then(async (candidates) => {
        const related = rankContext(candidates, query);
        if (!active) return;
        setConversations(related);
        try {
          const page = await mailClient.listFiles({ accountIds: query.accountIds, threadIds: related.map((item) => item.threadId), priorityMessageId: sourceMessage ?? undefined, prioritizeStarred: true, limit: CONTEXT_POLICY.files });
          const pageFiles = meeting ? meetingFiles(page.files) : page.files;
          if (active) setFiles(pageFiles.map((file) => ({ ...file, reason: related.find((item) => item.threadId===file.threadId)?.reason }))
            .sort((a,b) => Number(b.messageId===sourceMessage)-Number(a.messageId===sourceMessage) || Number(b.starred)-Number(a.starred) || b.sentAt.localeCompare(a.sentAt)));
        } catch (reason) { if (active) setFileError(errorMessage(reason)); }
      }).catch((reason) => { if (active) setError(errorMessage(reason)); }).finally(() => { if (active) setLoading(false); });
    }, CONTEXT_POLICY.debounceMs);
    return () => { active = false; window.clearTimeout(timer); };
  }, [requestKey, revision, sourceMessage, meeting]);
  const pinnedKeys = new Set(pinnedAttachments.flatMap((pinned) => pinned.sourceMessageId && pinned.sourceAttachmentId ? [JSON.stringify([pinned.sourceMessageId, pinned.sourceAttachmentId])] : []));
  const visibleFiles = pinnedKeys.size ? files.filter((file) => !pinnedKeys.has(JSON.stringify([file.messageId, file.attachment.id]))) : files;
  const fileReason = sharedReason(visibleFiles);
  // The source conversation has its own first row, so it is not listed again.
  const conversationRows = source ? conversations.filter((item) => item.threadId !== source.threadId) : conversations;
  const conversationReason = sharedReason(conversationRows);
  return <>
    {loading && !conversations.length && !visibleFiles.length && !source ? <p className="context-status" role="status">Finding related information…</p> : null}
    {error ? <p className="form-error" role="alert">{error}<button type="button" className="btn-link" onClick={() => setRevision((value) => value + 1)}>Try Again</button></p> : null}
    {fileError ? <p className="form-error" role="alert">{fileError}<button type="button" className="btn-link" onClick={() => setRevision((value) => value + 1)}>Try Again</button></p> : null}
    {visibleFiles.length ? <ContextSection id="workspace-files" title="Files" count={visibleFiles.length} limit={CONTEXT_POLICY.rows} note={fileReason} rows={visibleFiles.map((file) => <WorkspaceFileRow key={`${file.messageId}:${file.attachment.id}`} file={file} showReason={!fileReason} onOpenThread={onOpenThread} />)} /> : null}
    {conversations.length || source ? <ContextSection id="workspace-conversations" title="Conversations" count={conversationRows.length + (source ? 1 : 0)} note={conversationReason} rows={[
      ...(source ? [<div key="source" className="task-source-conversation">
        <ContextRow icon={<MessageSquareText size={ICON_SIZE.sm} />} title={source.subject || "Source conversation"} detail="Source conversation" onActivate={() => onOpenThread(source.threadId)} />
        {source.excerpt ? <details><summary>Source excerpt</summary><blockquote>{source.excerpt}</blockquote></details> : null}
      </div>] : []),
      ...conversationRows.map((item) => <ContextRow key={item.threadId} icon={<MessageSquareText size={ICON_SIZE.sm} />} title={item.subject} date={formatHistoryDate(item.sentAt)} detail={conversationReason || !item.reason ? item.accountId : `${item.reason} · ${item.accountId}`} onActivate={() => onOpenThread(item.threadId)} />),
    ]} /> : null}
    {!loading && !error && !fileError && !conversations.length && !source ? <p className="context-status">No related information found in synchronized mail.</p> : null}
  </>;
}
