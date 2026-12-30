import { isTauri } from "./runtime";
import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { readAiCustomEndpointId, resolveAiPrice, type AiProvider } from "./aiSettings";
import { invokeWithPolicy, WAIT_FOR_NATIVE_COMPLETION } from "./invoke";

export type AiRequestPolicy = { dailyBudgetUsd: number | null };
export type AiSourceReference = { path: string; sourceId: string | null; revision: string; characters: number; truncated: boolean };
export type AiRequestRecord = {
  attemptId: string; requestId: string; at: string; feature: string; provider: string; model: string;
  promptVersion: number; schemaVersion: number; promptRevision: string; schemaRevision: string | null;
  context: { version: number; payloadRevision: string; scope: { accountIds: string[]; recordId: string | null; revision: string | null }; sources: AiSourceReference[] };
  responseRevision: string | null; outcome: string; requestOutcome: string; chargedUsd: number;
};
export type AiRequestSnapshot = { policy: AiRequestPolicy; day: string; chargedUsd: number; active: { requestId: string; feature: string }[]; records: AiRequestRecord[]; maxConcurrent: number; maxPending: number };
export type PendingAiRequest = { requestId: string; command: string; owner: string | null };
let pending: PendingAiRequest[] = [];
const listeners = new Set<() => void>();
const publish = () => listeners.forEach((listener) => listener());
const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };
export function usePendingAiRequests() { return useSyncExternalStore(subscribe, () => pending); }

/** Commands in `commands/ai.rs` whose provider, model, endpoint, custom
 * endpoint ID, reasoning, and request control travel as one nested `config`
 * (`AiInvocationConfig`). Callers still pass those options flat; `invokeAi`
 * groups them under `config` and leaves every other argument top-level. */
export type AiConfigCommand =
  | "ai_test_connection"
  | "ai_summarize_thread"
  | "ai_analyze_thread"
  | "ai_thread_chat"
  | "ai_brief_thread"
  | "ai_enrich_contact"
  | "ai_find_times"
  | "ai_review_draft"
  | "ai_draft_email_note"
  | "ai_suggest_note_layout"
  | "ai_generate_reply"
  | "ai_verify_commitments"
  | "summarize_recording";

/** Commands outside `ai.rs` that keep the flat provider/model/endpoint/
 * customEndpointId/reasoning/control fields. */
export type AiFlatCommand = "prepare_meeting_brief";

function nestedConfigPayload(
  args: Record<string, unknown>,
  defaultCustomEndpointId: string | null | undefined,
  control: { requestId: string; price: unknown },
): Record<string, unknown> {
  const { provider, model, endpoint, customEndpointId, reasoning, control: _suppliedControl, ...rest } = args;
  const config: Record<string, unknown> = {};
  if ("provider" in args) config.provider = provider;
  if ("model" in args) config.model = model;
  if ("endpoint" in args) config.endpoint = endpoint;
  if ("customEndpointId" in args) config.customEndpointId = customEndpointId;
  if (defaultCustomEndpointId) config.customEndpointId = defaultCustomEndpointId;
  if ("reasoning" in args) config.reasoning = reasoning;
  config.control = control;
  return { ...rest, config };
}

/** Retain the native promise until cancellation is acknowledged; rejecting a
 * webview promise alone cannot abort a provider request. No payloads are kept. */
async function invokeAiRequest<T>(command: string, args: Record<string, unknown>, owner: string | undefined, nested: boolean): Promise<T> {
  const requestId = crypto.randomUUID();
  const request = args.request as { threadId?: string; sourceMessageId?: string } | undefined;
  const target = owner ?? (args.threadId as string | undefined) ?? request?.threadId ?? request?.sourceMessageId ?? (args.id as string | undefined) ?? null;
  const defaultCustomEndpointId = args.provider === "custom" && args.customEndpointId === undefined
    ? readAiCustomEndpointId()
    : undefined;
  const suppliedCustomEndpointId = args.customEndpointId === undefined
    ? defaultCustomEndpointId
    : (args.customEndpointId as string | null);
  const effectiveCustomEndpointId = args.provider === "custom" && typeof suppliedCustomEndpointId === "string"
    && suppliedCustomEndpointId.trim()
    ? suppliedCustomEndpointId.trim()
    : undefined;
  const price = resolveAiPrice(args.provider as AiProvider, String(args.model ?? ""), effectiveCustomEndpointId ?? null);
  const control: { requestId: string; price: unknown; customEndpointId?: string } = {
    requestId,
    price: price ?? null,
    ...(effectiveCustomEndpointId ? { customEndpointId: effectiveCustomEndpointId } : {}),
  };
  const payload = nested
    ? nestedConfigPayload(args, defaultCustomEndpointId, control)
    : defaultCustomEndpointId
      ? { ...args, customEndpointId: defaultCustomEndpointId, control }
      : { ...args, control };
  pending = [...pending, { requestId, command, owner: target }]; publish();
  try {
    return await invokeWithPolicy<T>(command, payload, WAIT_FOR_NATIVE_COMPLETION);
  } finally {
    pending = pending.filter((request) => request.requestId !== requestId); publish();
  }
}

export function invokeAi<T>(command: AiConfigCommand, args: Record<string, unknown>, owner?: string): Promise<T> {
  return invokeAiRequest(command, args, owner, true);
}

export function invokeAiFlat<T>(command: AiFlatCommand, args: Record<string, unknown>, owner?: string): Promise<T> {
  return invokeAiRequest(command, args, owner, false);
}
export function cancelAiRequest(requestId: string): Promise<void> { return invoke("cancel_ai_request", { requestId }); }
const demoSnapshot: AiRequestSnapshot = { policy: { dailyBudgetUsd: null }, day: "", chargedUsd: 0, active: [], records: [], maxConcurrent: 2, maxPending: 8 };
export function aiRequestSnapshot(includeHistory = false): Promise<AiRequestSnapshot> {
  return isTauri() ? invoke("ai_request_snapshot", { includeHistory }) : Promise.resolve(demoSnapshot);
}
export function setAiRequestPolicy(policy: AiRequestPolicy): Promise<void> {
  if (isTauri()) return invoke("set_ai_request_policy", { policy });
  demoSnapshot.policy = policy; return Promise.resolve();
}

export function recoverAiRequests(): Promise<void> { return invoke("recover_ai_requests"); }

export async function testAiConnection(
  provider: AiProvider,
  model: string | null,
  endpoint: string,
  customEndpointId?: string | null,
): Promise<void> {
  if (!isTauri()) return;
  const args: Record<string, unknown> = {
    provider,
    model: model?.trim() || null,
    endpoint: endpoint.trim() || null,
  };
  if (provider === "custom" && customEndpointId) args.customEndpointId = customEndpointId;
  await invokeAi("ai_test_connection", args);
}
