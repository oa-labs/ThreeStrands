import { useCallback, useEffect, useRef, useState } from "react";
import { readAiFeatures, readAiProvider, readAiRequestConfig } from "./aiSettings";
import { mailClient } from "./data/client";
import type { CommitmentReply, ContactProfile, OpenPromise, ThreadTask, TodayMail } from "./domain";
import { errorMessage, logBackgroundFailure } from "./errors";
import { isKeepInTouchDue } from "./keepInTouch";
import { readDismissedPromises } from "./openPromises";
import type { InboxFilter } from "./PlanningInbox";
import { compareTasksForDisplay, isActiveTaskStatus } from "./taskViews";
import { refreshSyncedData } from "./refreshSyncedData";

/**
 * Today's parallel sources: mail, tasks, Keep in Touch contacts and open
 * promises, read together with stale-response guards, plus the reply
 * suggestions for the commitments filter and the writes that track or
 * complete a task from those sources.
 */
export function useTodaySources({
  accountId, refreshKey, taskRefreshKey, cachedCommitmentAi, inboxFilter, planRevision,
  reloadPlan, reloadSchedule, reloadShownSchedule, onTasksChanged, onEditTask,
}: {
  /** The mail account in view, or null for all accounts. */
  accountId: string | null;
  refreshKey: string;
  taskRefreshKey: number;
  cachedCommitmentAi: boolean;
  inboxFilter: InboxFilter;
  /** The daily plan's revision, part of the key that rereads the inbox sources. */
  planRevision: string;
  reloadPlan: () => Promise<void>;
  reloadSchedule?: () => Promise<void>;
  reloadShownSchedule?: () => Promise<void>;
  onTasksChanged(): void;
  onEditTask(task: ThreadTask): void;
}) {
  const accountRef = useRef(accountId);
  accountRef.current = accountId;
  const loadVersion = useRef(0);
  const [mail, setMail] = useState<{ threads: TodayMail[]; total: number } | null>(null);
  const [inboxRevision, setInboxRevision] = useState(0);
  const bumpInboxRevision = useCallback(() => { setInboxRevision((value) => value + 1); }, []);
  const [loadingSources, setLoadingSources] = useState(true);
  const [sourceErrors, setSourceErrors] = useState<{ tasks?: string; promises?: string; contacts?: string }>({});
  const [loadedTasks, setTasks] = useState<ThreadTask[] | null>(null);
  const tasks = loadedTasks ?? [];
  const [announcement, setAnnouncement] = useState("");
  const [reconnect, setReconnect] = useState<ContactProfile[]>([]);
  const [hasKeepInTouchContacts, setHasKeepInTouchContacts] = useState<boolean | null>(null);
  const [promises, setPromises] = useState<OpenPromise[]>([]);
  /** Every completed task with a completion time; the Done card keeps the ones finished on the shown day. */
  const [completedTasks, setCompletedTasks] = useState<ThreadTask[]>([]);
  const [dismissed, setDismissed] = useState(readDismissedPromises);
  const [replyCandidates, setReplyCandidates] = useState<{ accountId: string | null; cachedAi: boolean; rows: CommitmentReply[]; error: string | null } | null>(null);
  const loadOpenPromises = useCallback(async (targetAccountId: string | undefined): Promise<OpenPromise[]> => {
    if (readAiFeatures().commitmentVerification && readAiProvider() !== "none") {
      try {
        const config = readAiRequestConfig("verifying commitments", "commitmentVerification");
        return await mailClient.verifyOpenPromises(targetAccountId, config);
      } catch (reason) {
        logBackgroundFailure("Commitment verification")(reason);
      }
    }
    return mailClient.listOpenPromises(targetAccountId);
  }, []);
  const load = useCallback(async () => {
    const version = ++loadVersion.current;
    setLoadingSources(true);
    const results = await Promise.allSettled([
      mailClient.listTodayMail(accountId ?? undefined),
      mailClient.listTasks(accountId ?? undefined),
      mailClient.listKeepInTouch(),
      loadOpenPromises(accountId ?? undefined),
    ]);
    if (version !== loadVersion.current || accountRef.current !== accountId) return;
    setLoadingSources(false);
    const [mailResult, taskResult, contactResult, promiseResult] = results;
    setSourceErrors({
      tasks: taskResult.status === "rejected" ? errorMessage(taskResult.reason) : undefined,
      promises: promiseResult.status === "rejected" ? errorMessage(promiseResult.reason) : undefined,
      contacts: contactResult.status === "rejected" ? errorMessage(contactResult.reason) : undefined,
    });
    if (mailResult.status === "fulfilled") setMail(mailResult.value);
    if (taskResult.status === "fulfilled") {
      setTasks(taskResult.value.filter((task) => isActiveTaskStatus(task.status)).sort(compareTasksForDisplay));
      setCompletedTasks(taskResult.value.filter((task) => task.status === "completed" && task.completedAt));
    }
    if (contactResult.status === "fulfilled") {
      setHasKeepInTouchContacts(contactResult.value.length > 0);
      setReconnect(contactResult.value.filter((profile) => isKeepInTouchDue(profile))
        .sort((left, right) => (left.keepInTouchDueAt ?? "").localeCompare(right.keepInTouchDueAt ?? "")));
    }
    if (promiseResult.status === "fulfilled") setPromises(promiseResult.value);
    const failed = results.find((result) => result.status === "rejected");
    if (failed?.status === "rejected") throw failed.reason;
  }, [accountId, loadOpenPromises]);
  const cancelLoads = useCallback(() => { loadVersion.current++; }, []);
  useEffect(() => {
    void load().catch(logBackgroundFailure("Today refresh"));
    return cancelLoads;
  }, [load, refreshKey, taskRefreshKey, cancelLoads]);

  const refreshToday = useCallback(async () => {
    const results = await Promise.allSettled([
      mailClient.listAccounts().then((accounts) => accounts.length ? mailClient.sync(accountId ? { accountId, catchUp: false } : { catchUp: false }) : undefined),
      refreshSyncedData(),
      reloadSchedule?.(),
      reloadShownSchedule?.(),
    ]);
    if (accountRef.current !== accountId) return;
    try { await mailClient.reconcileTasks(); } finally {
      await Promise.all([load(), reloadPlan()]).finally(() => {
        if (accountRef.current === accountId) bumpInboxRevision();
      });
    }
    const failed = results.find((result) => result.status === "rejected");
    if (failed?.status === "rejected") throw failed.reason;
  }, [accountId, reloadSchedule, reloadShownSchedule, load, reloadPlan, bumpInboxRevision]);
  const openPromises = promises.filter((promise) => !dismissed.includes(promise.messageId));

  const inboxRefreshKey = `${refreshKey}:${taskRefreshKey}:${planRevision}:${inboxRevision}`;
  useEffect(() => {
    if (inboxFilter !== "commitments") return;
    let live = true;
    mailClient.listCommitmentReplies(accountId, cachedCommitmentAi).then(
      (rows) => { if (live) setReplyCandidates({ accountId, cachedAi: cachedCommitmentAi, rows, error: null }); },
      (reason: unknown) => { if (live) setReplyCandidates({ accountId, cachedAi: cachedCommitmentAi, rows: [], error: errorMessage(reason) }); },
    );
    return () => { live = false; };
  }, [inboxFilter, accountId, cachedCommitmentAi, inboxRefreshKey]);
  const currentReplies = replyCandidates?.accountId === accountId && replyCandidates.cachedAi === cachedCommitmentAi ? replyCandidates : null;

  /** The existing Make a Task flow: an action task from the promise, opened for editing. */
  const trackPromise = useCallback(async (promise: OpenPromise, edit = true): Promise<ThreadTask | null> => {
    try {
      const created = await mailClient.createTask({
        accountId: promise.thread.accountId,
        threadId: promise.thread.id,
        sourceMessageId: promise.messageId,
        subjectSnapshot: promise.thread.subject || "(no subject)",
        title: promise.excerpt,
        kind: "action",
        evidenceText: promise.excerpt,
      });
      // The task now tracks it, so the native list leaves it out from here on.
      setPromises((current) => current.filter((candidate) => candidate.messageId !== promise.messageId));
      setTasks((current) => [...(current ?? []).filter((task) => task.id !== created.id), created].sort(compareTasksForDisplay));
      setAnnouncement(`Task added: ${created.title}`);
      onTasksChanged();
      if (edit) onEditTask(created);
      return created;
    } catch (reason) {
      setAnnouncement(errorMessage(reason));
      return null;
    }
  }, [onTasksChanged, onEditTask]);
  const applyTaskUpdate = useCallback((updated: ThreadTask) => {
    setTasks((current) => [...(current ?? []).filter((candidate) => candidate.id !== updated.id), updated].sort(compareTasksForDisplay));
    setCompletedTasks((current) => [...current.filter((candidate) => candidate.id !== updated.id), ...(updated.status === "completed" ? [updated] : [])]);
  }, []);
  // Successful completion moves the task to Completed, where it can be reopened.
  const toggleDone = useCallback(async (task: ThreadTask) => {
    const done = isActiveTaskStatus(task.status);
    try {
      const updated = await mailClient.setTaskStatus(task.id, done ? "completed" : "open");
      applyTaskUpdate(updated);
      setAnnouncement(`${done ? "Completed" : "Reopened"}: ${task.title}`);
      onTasksChanged();
      void reloadPlan();
      return done ? `task:${updated.id}` : null;
    } catch (reason) {
      setAnnouncement(errorMessage(reason));
      return null;
    }
  }, [applyTaskUpdate, onTasksChanged, reloadPlan]);

  return {
    mail, tasks, loadedTasks, completedTasks, reconnect, hasKeepInTouchContacts, promises, openPromises,
    dismissed, setDismissed, loadingSources, sourceErrors, announcement, setAnnouncement,
    inboxRevision, bumpInboxRevision, inboxRefreshKey, currentReplies,
    refreshToday, trackPromise, applyTaskUpdate, toggleDone,
  };
}
