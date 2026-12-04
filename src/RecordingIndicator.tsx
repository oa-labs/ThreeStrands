import { AlertTriangle, Mic, Pause, Play, Square, Volume2 } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { HoverTooltip } from "./AppChrome";
import { mailClient } from "./data/client";
import type { RecordingStatus } from "./domain";
import { useTopModal } from "./modalStack";
import { ICON_SIZE } from "./iconSizes";
import { formatElapsed } from "./recordingPolicy";
import { useEscapeDismiss } from "./useEscapeDismiss";

/** How often the displayed clock advances. */
const TICK_MS = 1000;

/**
 * The elapsed time of a recording. The native side reports `elapsedMs` as of
 * the moment it emitted the state, so while recording the clock advances here
 * from when that state arrived; while paused it holds still.
 */
export function useRecordingElapsed(status: RecordingStatus): number {
  const anchor = useMemo(() => ({ elapsedMs: status.elapsedMs, at: Date.now() }), [status]);
  const [, setTick] = useState(0);
  const running = status.state === "recording";
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => setTick((tick) => tick + 1), TICK_MS);
    return () => window.clearInterval(timer);
  }, [running, anchor]);
  return running ? anchor.elapsedMs + Math.max(0, Date.now() - anchor.at) : status.elapsedMs;
}

/**
 * Shown at the bottom of the sidebar rail only while a recording is under way:
 * a single rail button that opens a popover with the meeting title, elapsed
 * time, passive Mic/System monitors, warnings, and Pause/Resume/Stop controls.
 * Never takes focus when it appears or when an attention state opens it.
 */
export function RecordingIndicator({
  status,
  onStop,
  onPause,
  onResume,
}: {
  status: RecordingStatus;
  onStop(): void;
  onPause?(): void;
  onResume?(): void;
}) {
  const elapsed = useRecordingElapsed(status);
  const [open, setOpen] = useState(false);
  const modalOpen = useTopModal() !== undefined;
  const popoverOpen = open && !modalOpen;
  const anchorRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const prevAttentionKey = useRef("");

  const active = status.state !== "idle";
  const paused = status.state === "paused";
  const hasWarning = active && status.systemAudioSilentWarning;
  const hasNudge = active && Boolean(status.stillRecordingNudge && !paused);
  const hasAttention = hasWarning || hasNudge;
  const attentionKey = `${hasWarning ? "w" : ""}${hasNudge ? "n" : ""}`;

  useEffect(() => {
    if (!active) {
      setOpen(false);
      prevAttentionKey.current = "";
      return;
    }
    const prev = prevAttentionKey.current;
    const gainedAttention = [...attentionKey].some((flag) => !prev.includes(flag));
    prevAttentionKey.current = attentionKey;
    if (gainedAttention) setOpen(true);
  }, [active, attentionKey]);

  useEffect(() => {
    if (!popoverOpen) return;
    const handlePointerDown = (event: MouseEvent) => {
      if (anchorRef.current?.contains(event.target as Node)) return;
      setOpen(false);
    };
    document.addEventListener("mousedown", handlePointerDown);
    return () => document.removeEventListener("mousedown", handlePointerDown);
  }, [popoverOpen]);

  useEscapeDismiss(() => {
    setOpen(false);
    triggerRef.current?.focus();
  }, popoverOpen && active);

  if (!active) return null;

  const micTrack = status.tracks.find((entry) => entry.track === "mic");
  const systemTrack = status.tracks.find((entry) => entry.track === "system");
  const showMonitors = !paused && (micTrack?.state === "active" || systemTrack?.state === "active");
  const triggerLabel = status.title
    ? `${paused ? "Recording paused" : "Recording"}: ${status.title}`
    : paused
      ? "Recording paused"
      : "Recording";
  const tooltipLabel = `${paused ? "Paused" : "Recording"} · ${formatElapsed(elapsed)}${status.title ? ` · ${status.title}` : ""}`;

  return (
    <div
      ref={anchorRef}
      className={`recording-indicator-anchor${popoverOpen ? " open" : ""}`}
      role="group"
      aria-label="Recording"
    >
      <HoverTooltip label={tooltipLabel} placement="right">
        <button
          ref={triggerRef}
          type="button"
          className={`nav-button recording-indicator-trigger${paused ? " paused" : ""}${hasAttention ? " attention" : ""}${popoverOpen ? " active" : ""}`}
          aria-label={triggerLabel}
          aria-haspopup="dialog"
          aria-expanded={popoverOpen}
          onClick={() => setOpen((current) => !current)}
        >
          {paused
            ? <Pause size={ICON_SIZE.md} aria-hidden="true" />
            : <span className="recording-indicator-dot" aria-hidden="true" />}
          {hasAttention ? <span className="recording-indicator-alert-dot" aria-hidden="true" /> : null}
        </button>
      </HoverTooltip>
      {popoverOpen ? (
        <div className="recording-popover" role="region" aria-label="Recording Controls">
          <div className="recording-popover-header">
            <span className={`recording-indicator-dot${paused ? " paused" : ""}`} aria-hidden="true" />
            <div className="recording-popover-meta">
              <div className="recording-popover-title">{status.title || (paused ? "Paused" : "Recording")}</div>
              <div className="recording-popover-time" role="timer" aria-label={paused ? "Recording paused" : "Recording time"}>
                {paused ? `${formatElapsed(elapsed)} · Paused` : formatElapsed(elapsed)}
              </div>
            </div>
          </div>
          {showMonitors ? (
            <div className="recording-popover-monitors" aria-label="Audio track signals">
              {micTrack?.state === "active" ? (
                <span
                  className={`recording-monitor${micTrack.signalActive ? " active" : ""}`}
                  aria-label={micTrack.signalActive ? "Microphone signal active" : "Microphone silent"}
                >
                  <Mic size={ICON_SIZE.xs} aria-hidden="true" />
                  <span>Mic</span>
                  <span className="recording-monitor-dot" aria-hidden="true" />
                </span>
              ) : null}
              {systemTrack?.state === "active" ? (
                <span
                  className={`recording-monitor${systemTrack.signalActive ? " active" : ""}`}
                  aria-label={systemTrack.signalActive ? "System audio signal active" : "System audio silent"}
                >
                  <Volume2 size={ICON_SIZE.xs} aria-hidden="true" />
                  <span>System</span>
                  <span className="recording-monitor-dot" aria-hidden="true" />
                </span>
              ) : null}
            </div>
          ) : null}
          {hasWarning ? (
            <div className="recording-popover-warning" role="status">
              <div className="recording-popover-warning-text">
                <AlertTriangle size={ICON_SIZE.xs} aria-hidden="true" />
                <span>System audio is silent</span>
              </div>
              <button type="button" className="btn btn-sm" onClick={() => void mailClient.openSystemAudioSettings()}>
                Check Permission
              </button>
            </div>
          ) : null}
          {hasNudge ? (
            <div className="recording-popover-nudge" role="status">
              <AlertTriangle size={ICON_SIZE.xs} aria-hidden="true" />
              <span>Still recording?</span>
            </div>
          ) : null}
          <div className="recording-popover-actions">
            {paused && onResume ? (
              <button type="button" className="btn btn-sm" aria-label="Resume Recording" onClick={onResume}>
                <Play size={ICON_SIZE.sm} aria-hidden="true" />
                Resume
              </button>
            ) : !paused && onPause ? (
              <button type="button" className="btn btn-sm" aria-label="Pause Recording" onClick={onPause}>
                <Pause size={ICON_SIZE.sm} aria-hidden="true" />
                Pause
              </button>
            ) : null}
            <button type="button" className="btn btn-sm btn-danger" aria-label="Stop Recording" onClick={onStop}>
              <Square size={ICON_SIZE.sm} aria-hidden="true" />
              Stop
            </button>
          </div>
        </div>
      ) : null}
    </div>
  );
}
