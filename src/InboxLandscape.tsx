import { useId } from "react";
import { skyPhase } from "./backdropPreference";
import { alpinePeaks } from "./landscapes/alpine-peaks";
import { canyonRiver } from "./landscapes/canyon-river";
import { desertMesa } from "./landscapes/desert-mesa";
import { lakeCanoe } from "./landscapes/lake-canoe";
import { lighthouse } from "./landscapes/lighthouse";
import { pineForest } from "./landscapes/pine-forest";
import { prairieBarn } from "./landscapes/prairie-barn";
import { CloudLayer, HEIGHT, Orb, paletteForPhase, StarLayer, WIDTH, type LandscapeScene } from "./landscapes/shared";
import { snowyVillage } from "./landscapes/snowy-village";
import { vineyardHills } from "./landscapes/vineyard-hills";
import { waterfall } from "./landscapes/waterfall";

/**
 * Decorative inbox landscapes: ten original, account-sized local scenes drawn
 * in code, recoloured by the time of day. Device-local choices store these indices.
 * Append new scenes without renumbering existing choices.
 */
export const INBOX_LANDSCAPE_SCENES: readonly LandscapeScene[] = [
  alpinePeaks,
  lighthouse,
  desertMesa,
  pineForest,
  lakeCanoe,
  prairieBarn,
  canyonRiver,
  snowyVillage,
  vineyardHills,
  waterfall,
];

export const INBOX_BACKDROP_OPTIONS = INBOX_LANDSCAPE_SCENES.flatMap((entry, scene) =>
  entry === canyonRiver || entry === waterfall ? [] : [{ label: entry.label, scene }],
);

export const INBOX_BACKDROP_SCENE_LABELS = INBOX_BACKDROP_OPTIONS.map(option => option.label);

/**
 * One decorative landscape for an inbox, chosen by account-sized `scene`
 * index (0-9; out-of-range values wrap, so extra accounts cycle the set).
 * The sky follows `now` through `skyPhase`: a sun climbing toward noon by
 * day, a low moon and a few stars at dusk, and a crescent with a fuller
 * star field at night, with lit windows and beams only after dark. Renders
 * a single `aria-hidden` SVG sized to fill its parent (100% by 100%); the
 * caller owns the box, the crossfade between scenes, and account selection.
 */
export function InboxLandscape({ scene, now }: { scene: number; now: Date }) {
  const phase = skyPhase(now);
  const index = Number.isFinite(scene) ? ((Math.trunc(scene) % INBOX_LANDSCAPE_SCENES.length) + INBOX_LANDSCAPE_SCENES.length) % INBOX_LANDSCAPE_SCENES.length : 0;
  const entry = INBOX_LANDSCAPE_SCENES[index] ?? INBOX_LANDSCAPE_SCENES[0];
  const skyId = useId();
  if (!entry) return null;
  const palette = paletteForPhase(phase, entry.pigment);
  const Scene = entry.Component;
  return <svg
    className="inbox-landscape"
    data-scene={index}
    data-phase={phase}
    viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
    preserveAspectRatio="xMidYMid slice"
    width="100%"
    height="100%"
    aria-hidden="true"
    focusable="false"
  >
    <defs>
      <linearGradient id={skyId} x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" style={{ stopColor: palette.skyTop }} />
        <stop offset="0.32" style={{ stopColor: palette.skyBottom }} />
        <stop offset="0.61" style={{ stopColor: palette.horizon }} />
      </linearGradient>
    </defs>
    <rect width={WIDTH} height={HEIGHT} style={{ fill: `url(#${skyId})` }} />
    {phase === "day" ? null : <StarLayer palette={palette} phase={phase} seed={index + 1} twinkle={Boolean(entry.twinkle)} />}
    <CloudLayer palette={palette} phase={phase} seed={index + 3} />
    <Orb palette={palette} phase={phase} now={now} />
    <Scene palette={palette} phase={phase} lit={phase !== "day"} now={now} />
  </svg>;
}
