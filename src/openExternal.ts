import { invoke } from "@tauri-apps/api/core";

/**
 * Opens an http(s), mailto, or tel link in its default external application.
 * The Rust `open_external_url` command enforces the scheme allowlist again at
 * the native boundary.
 */
export function openUrl(url: string): Promise<void> {
  return invoke<void>("open_external_url", { url });
}
