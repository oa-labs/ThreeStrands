import type {
  ActionAnalysis,
  AiActivity,
  AiUsageDay,
  DraftReviewResult,
  ReplyAssistContext,
  ReplyAssistResult,
  SummaryResult,
  Thread,
  ThreadBriefResult,
  ThreadDetail,
  ThreadChatReply,
  TimeSearch,
} from "../domain";
import type { MailClient } from "./clientTypes";
import type { DemoDataset } from "./demoDataset";

type AiSources = {
  threads(): Thread[];
  setThreads(next: Thread[]): void;
  aiFixtures: DemoDataset["aiFixtures"];
  getThread: MailClient["getThread"];
  threadForMessage(messageId: string): Promise<ThreadDetail>;
  listDrafts: MailClient["listDrafts"];
};

/** In-memory thread AI (summaries, analyses, chat and reply help) for the browser demo. */
export function createDemoAi(sources: AiSources): Pick<MailClient,
  | "summarizeThread" | "analyzeThread" | "removeThreadSuggestion" | "threadChat"
  | "aiUsageSummary" | "aiDiagnostics" | "setAiDiagnosticCapture" | "clearAiDiagnostics"
  | "openLogsFolder" | "aiActivity" | "briefThread" | "replyAssistContext" | "draftEmailNote"
  | "suggestNoteLayout" | "reviewDraft" | "findTimes" | "generateReply"> {
  /** Thread id to the suggestions saved for its newest message, as the native client keeps them. */
  const savedAnalyses = new Map<string, { revision: string; analysis: ActionAnalysis }>();
  const saveAnalysis = (threadId: string, revision: string, analysis: ActionAnalysis) => {
    savedAnalyses.set(threadId, { revision, analysis: structuredClone(analysis) });
    return analysis;
  };
  const generateAnalysis = async (threadId: string): Promise<ActionAnalysis> => {
    const detail = await sources.getThread(threadId);
    const latest = detail.messages.at(-1);
    if (!latest) return { proposals: [], hiddenCount: 0 };
    await new Promise((resolve) => setTimeout(resolve, 400));
    const fixture = sources.aiFixtures?.[threadId]?.analysis;
    if (fixture) return structuredClone(fixture);
    return { hiddenCount: 0, proposals: [{
      type: "task",
      kind: "action",
      title: `Review: ${detail.thread.subject}`,
      notes: detail.thread.snippet,
      dueKind: "none",
      dueValue: null,
      timeZone: null,
      repeatIntervalDays: null,
      confidence: 0.72,
      evidence: {
        sourceMessageId: latest.id,
        excerpt: latest.bodyText.slice(0, 240),
      },
    }] };
  };
  return {
    async summarizeThread(threadId): Promise<SummaryResult> {
      const thread = sources.threads().find((candidate) => candidate.id === threadId);
      if (!thread) throw new Error("Thread not found");
      await new Promise((resolve) => setTimeout(resolve, 400));
      const summary = sources.aiFixtures?.[threadId]?.summary ?? [
        `- ${thread.subject}`,
        `- Latest message from ${thread.participants[0] ?? "a participant"}`,
        `- ${thread.snippet}`,
      ].join("\n");
      const generatedAt = new Date().toISOString();
      const revision = thread.lastMessageAt;
      sources.setThreads(sources.threads().map((candidate) =>
        candidate.id === threadId ? { ...candidate, summary, summaryGeneratedAt: generatedAt, summaryRevision: revision } : candidate,
      ));
      return { summary, generatedAt, revision };
    },
    async analyzeThread(threadId): Promise<ActionAnalysis> {
      // Like the native client, reuse suggestions saved for the thread's newest message.
      const detail = await sources.getThread(threadId);
      const saved = savedAnalyses.get(threadId);
      if (saved && saved.revision === detail.thread.lastMessageAt) return structuredClone(saved.analysis);
      return saveAnalysis(threadId, detail.thread.lastMessageAt, await generateAnalysis(threadId));
    },
    async removeThreadSuggestion(threadId, revision, proposal): Promise<boolean> {
      const saved = savedAnalyses.get(threadId);
      if (!saved || saved.revision !== revision) return false;
      const target = JSON.stringify(proposal);
      const index = saved.analysis.proposals.findIndex((candidate) => JSON.stringify(candidate) === target);
      if (index < 0) return false;
      saved.analysis.proposals.splice(index, 1);
      return true;
    },
    async threadChat(request): Promise<ThreadChatReply> {
      const detail = await sources.getThread(request.threadId);
      await new Promise((resolve) => setTimeout(resolve, 400));
      const wantsReply = /\b(draft|write|reply)\b/i.test(request.question);
      const wantsTimes = /\b(free|available|availability|when can|find a time)\b/i.test(request.question);
      const now = new Date();
      const candidate = sources.aiFixtures?.[request.threadId]?.chat;
      const fixture = !request.searchCurrentAccountOnly || candidate?.searched.every((source) => source.accountId === detail.thread.accountId)
        ? candidate : undefined;
      return {
        availability: wantsTimes
          ? {
            rangeStart: now.toISOString(), rangeEnd: new Date(now.getTime() + 7 * 86_400_000).toISOString(), durationMinutes: 30,
            weekdays: [],
            dayStart: /\bafternoons?\b/i.test(request.question) ? "12:00" : null,
            dayEnd: /\bmornings?\b/i.test(request.question) ? "12:00" : null,
          }
          : null,
        answer: (request.searchMailbox ? fixture?.answer : undefined) ?? `In the demo, answers come from “${detail.thread.subject}”: ${detail.thread.snippet}`,
        analysis: request.includeProposals && fixture ? structuredClone(fixture.analysis) : { proposals: [], hiddenCount: 0 },
        replyDraft: fixture?.replyDraft ?? (wantsReply ? "Thanks for the update. I'll take a look and get back to you soon." : null),
        sources: request.searchMailbox && fixture ? structuredClone(fixture.sources) : [],
        searched: request.searchMailbox && fixture ? structuredClone(fixture.searched) : [],
        attachments: request.attachments.flatMap((reference) => {
          const attachment = detail.messages
            .find((message) => message.id === reference.messageId)
            ?.attachments.find((candidate) => candidate.id === reference.attachmentId);
          return attachment ? [{ ...reference, filename: attachment.filename, truncated: false }] : [];
        }),
      };
    },
    async aiUsageSummary(): Promise<AiUsageDay[]> {
      // The demo never calls a provider, so there is no usage to report.
      return [];
    },
    async aiDiagnostics() { return { entries: [], captureUntil: null }; },
    async setAiDiagnosticCapture() { throw new Error("Detailed capture is available in the desktop app."); },
    async clearAiDiagnostics() { return { entries: [], captureUntil: null }; },
    async openLogsFolder() { throw new Error("Application logs are available in the desktop app."); },
    async aiActivity(): Promise<AiActivity[]> {
      return [];
    },
    async briefThread(threadId, _userTimeZone, provider, model, endpoint): Promise<ThreadBriefResult> {
      // A brief always asks again and replaces the saved suggestions, as the native client does.
      const [summary, analysis, detail] = await Promise.all([
        this.summarizeThread(threadId, provider, model, endpoint),
        generateAnalysis(threadId),
        sources.getThread(threadId),
      ]);
      return { summary, analysis: saveAnalysis(threadId, detail.thread.lastMessageAt, analysis) };
    },
    async replyAssistContext(draftId): Promise<ReplyAssistContext> {
      const replyDraft = (await sources.listDrafts()).find((candidate) => candidate.id === draftId);
      if (!replyDraft || !["reply", "replyAll"].includes(replyDraft.mode) || !replyDraft.sourceId) {
        throw new Error("Reply Assist is only available for reply drafts");
      }
      const detail = await sources.threadForMessage(replyDraft.sourceId);
      return {
        subject: detail.thread.subject,
        sourceMessageId: replyDraft.sourceId,
        messages: detail.messages.map((message) => ({
          id: message.id,
          sender: message.sender,
          sentAt: message.sentAt,
          bodyText: message.bodyText,
        })),
      };
    },
    async draftEmailNote() { throw new Error("Drafting email notes with AI needs the ThreeStrands app."); },
    async suggestNoteLayout() { return []; },
    async reviewDraft(request): Promise<DraftReviewResult> {
      await new Promise((resolve) => setTimeout(resolve, 400));
      return {
        assessment: "Demo review: make the next step easy for the recipient to answer.",
        suggestions: [{ title: "Clarify the next step", field: "body", excerpt: request.body,
          reason: "A direct question gives the recipient a clear way to respond.",
          replacement: `${request.body.trim()}\n\nWould you be open to a brief conversation?` }],
        revisedSubject: request.subject,
        revisedBody: `${request.body.trim()}\n\nWould you be open to a brief conversation?`,
      };
    },
    // A keyword stand-in for the provider: "next week" in the conversation or
    // draft searches next Monday to Sunday, and an adjustment narrows the
    // current search to mornings or afternoons.
    async findTimes(request): Promise<TimeSearch> {
      await new Promise((resolve) => setTimeout(resolve, 400));
      if (request.instruction && request.current) {
        const text = request.instruction.toLowerCase();
        if (text.includes("afternoon")) return { ...request.current, dayStart: "12:00", dayEnd: null, reason: "Afternoons, as you asked." };
        if (text.includes("morning")) return { ...request.current, dayStart: null, dayEnd: "12:00", reason: "Mornings, as you asked." };
        return request.current;
      }
      const conversation = request.sourceMessageId ? (await sources.threadForMessage(request.sourceMessageId)).messages.map((message) => message.bodyText).join("\n") : "";
      const now = new Date();
      if (/next week/i.test(`${conversation}\n${request.draftText}`)) {
        const monday = new Date(now.getFullYear(), now.getMonth(), now.getDate() + ((8 - now.getDay()) % 7 || 7));
        const end = new Date(monday.getFullYear(), monday.getMonth(), monday.getDate() + 7);
        return { rangeStart: monday.toISOString(), rangeEnd: end.toISOString(), durationMinutes: null, weekdays: [], dayStart: null, dayEnd: null, reason: "The conversation asks to meet next week." };
      }
      return {
        rangeStart: now.toISOString(), rangeEnd: new Date(now.getTime() + 7 * 86_400_000).toISOString(),
        durationMinutes: null, weekdays: [], dayStart: null, dayEnd: null, reason: "No particular days were mentioned, so this is the coming week.",
      };
    },
    async generateReply(context, instruction): Promise<ReplyAssistResult> {
      await new Promise((resolve) => setTimeout(resolve, 400));
      const request = instruction.trim();
      const latest = context.messages.at(-1);
      return {
        body: request
          ? `Thanks for the update. ${request}`
          : `Thanks for the update${latest ? `, ${(latest.sender.split("<")[0] ?? latest.sender).trim()}` : ""}. I'll follow up shortly.`,
      };
    },
  };
}
