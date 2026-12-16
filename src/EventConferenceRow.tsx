import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, Copy } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { ICON_SIZE } from "./iconSizes";

/** The event's video call link when it is https; anything else is not offered. */
export function conferenceLink(value: string | null | undefined): URL | null {
  if (!value) return null;
  try {
    const url = new URL(value);
    return url.protocol === "https:" && url.host ? url : null;
  } catch {
    return null;
  }
}

/** Join and copy for an event's existing video call link, in the event editor. */
export function EventConferenceRow({ url }: { url: URL }) {
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => () => { if (timer.current) clearTimeout(timer.current); }, []);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(url.href);
      setCopied(true);
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => setCopied(false), 1500);
    } catch {
      setCopied(false);
    }
  };
  return (
    <div className="calendar-event-conference">
      <div className="calendar-event-conference-text">
        <a className="btn-link" href={url.href} onClick={(click) => { click.preventDefault(); void openUrl(url.href); }}>Join Video Call</a>
        <span className="calendar-event-conference-host">{`${url.host}${url.pathname === "/" ? "" : url.pathname}`}</span>
      </div>
      <button type="button" className="btn-icon btn-icon-sm" aria-label={copied ? "Copied Video Link" : "Copy Video Link"} title="Copy video link" onClick={() => { void copy(); }}>
        {copied ? <Check size={ICON_SIZE.sm} aria-hidden="true" /> : <Copy size={ICON_SIZE.sm} aria-hidden="true" />}
      </button>
    </div>
  );
}
