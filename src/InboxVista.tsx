import { useEffect, useState } from "react";
import { INBOX_BACKDROP_SCENE_LABELS, InboxLandscape } from "./InboxLandscape";

/** Return a picker position, resolving collisions independently of sidebar order. */
export function inboxScene(accounts: string[], active: string | null) {
  const target = active ?? (accounts.length === 1 ? accounts[0] : null);
  if (!target) return 0;
  const count = INBOX_BACKDROP_SCENE_LABELS.length;
  const taken = new Set<number>();
  for (const email of [...accounts].sort()) {
    let scene = 0;
    for (const char of email) scene = (scene * 31 + char.charCodeAt(0)) % count;
    while (taken.size < count && taken.has(scene)) scene = (scene + 1) % count;
    if (email === target) return scene;
    taken.add(scene);
  }
  return 0;
}

export function InboxVista({ scene }: { scene: number }) {
  const [now, setNow] = useState(() => new Date());
  const [paused, setPaused] = useState(() => document.hidden || !document.hasFocus());
  useEffect(() => {
    const onVisibility = () => setPaused(document.hidden || !document.hasFocus());
    window.addEventListener("blur", onVisibility);
    window.addEventListener("focus", onVisibility);
    document.addEventListener("visibilitychange", onVisibility);
    const interval = window.setInterval(() => setNow(new Date()), 60_000);
    return () => {
      window.removeEventListener("blur", onVisibility);
      window.removeEventListener("focus", onVisibility);
      document.removeEventListener("visibilitychange", onVisibility);
      window.clearInterval(interval);
    };
  }, []);
  return <div className="inbox-vista" data-paused={paused || undefined} aria-hidden="true">
    <InboxLandscape scene={scene} now={now} />
  </div>;
}
