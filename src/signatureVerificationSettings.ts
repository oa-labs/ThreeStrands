import { isTauri } from "./runtime";
import { invoke } from "@tauri-apps/api/core";

/**
 * When sender signatures are checked automatically, from
 * **Settings → Privacy → Verify Sender Signatures**. The backend
 * stores the choice on this device only; it is never exported or
 * synced.
 */
export type SignatureVerification = "known" | "all" | "manual";

export const SIGNATURE_VERIFICATION_OPTIONS: { value: SignatureVerification; label: string }[] = [
  { value: "known", label: "Automatically for People You Know" },
  { value: "all", label: "Automatically for Everyone" },
  { value: "manual", label: "Only When I Ask" },
];

// Outside Tauri (browser preview, tests) there's no local database, so this
// only lives in memory for the session.
let demoSignatureVerification: SignatureVerification = "known";

export async function getSignatureVerification(): Promise<SignatureVerification> {
  if (!isTauri()) return demoSignatureVerification;
  return invoke("get_signature_verification");
}

export async function setSignatureVerification(value: SignatureVerification): Promise<void> {
  if (!isTauri()) {
    demoSignatureVerification = value;
    return;
  }
  await invoke("set_signature_verification", { value });
}
