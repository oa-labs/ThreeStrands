import { useEffect, useState } from "react";
import { ContextRow, ContextSection } from "./ContextSections";
import { mailClient } from "./data/client";
import type { OpenPromise, ThreadTask } from "./domain";
import { parseAddress } from "./emailAddress";
import { readDismissedPromises } from "./openPromises";
import { formatDue, isActiveTaskStatus } from "./taskViews";

export function useContactCommitments(contactId: string | null, accountId: string | null, addresses: string[], refreshKey?: string) {
  const [result, setResult] = useState<{ contactId: string; tasks: ThreadTask[] }>();
  const [openPromises, setOpenPromises] = useState<OpenPromise[]>([]);
  useEffect(() => {
    let active = true;
    void mailClient.listOpenPromises(accountId ?? undefined).then(
      promises => { if (active) setOpenPromises(promises); },
      () => { if (active) setOpenPromises([]); },
    );
    return () => { active = false; };
  }, [accountId, refreshKey]);
  useEffect(() => {
    if (!contactId) return;
    let active = true;
    void mailClient.listContactTasks(contactId).then(
      tasks => { if (active) setResult({ contactId, tasks }); },
      () => { if (active) setResult({ contactId, tasks: [] }); },
    );
    return () => { active = false; };
  }, [contactId, refreshKey]);
  if (!contactId || result?.contactId !== contactId) return undefined;
  const tasks = result.tasks.filter(task =>
    isActiveTaskStatus(task.status) && (!accountId || task.accountId === accountId));
  const emails = new Set(addresses.map(address => address.toLowerCase()));
  const dismissed = new Set(readDismissedPromises());
  const tracked = new Set(tasks.map(task => task.sourceMessageId));
  const promises = openPromises.filter(promise =>
    !dismissed.has(promise.messageId) && !tracked.has(promise.messageId) &&
    promise.recipients.some(recipient => emails.has(parseAddress(recipient).email.toLowerCase())));
  return tasks.length || promises.length ? { tasks, promises } : undefined;
}

export function ContactCommitments({ tasks, promises, onOpenTask, onOpenThread }: {
  tasks: ThreadTask[];
  promises: OpenPromise[];
  onOpenTask?(id: string): void;
  onOpenThread(id: string): void;
}) {
  const rows = tasks.map(task => {
    const due = formatDue(task);
    const threadId = task.threadId;
    return <ContextRow key={task.id} title={task.title} wrapTitle
      date={due ? `Due ${due}` : undefined}
      detail={task.kind === "waiting_for" ? "Waiting on them" : "I owe them"}
      onActivate={onOpenTask ? () => onOpenTask(task.id) : threadId ? () => onOpenThread(threadId) : undefined} />;
  });
  for (const promise of promises) {
    rows.push(<ContextRow key={promise.messageId} title={promise.excerpt} wrapTitle
      detail="I owe them · Promise from sent mail" onActivate={() => onOpenThread(promise.thread.id)} />);
  }
  return <ContextSection id="contact-open-commitments" title="Open Commitments" count={rows.length} rows={rows} />;
}
