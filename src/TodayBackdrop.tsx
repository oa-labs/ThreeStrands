import { useEffect, useId, useState } from "react";
import { backdropShowsIn, skyPhase, sunHeight, useBackdropScope, type BackdropScene, type SkyPhase } from "./backdropPreference";

/** The scene's own coordinate space per viewport, scaled to the header's width and height. */
const WIDTH = 1200;
const HEIGHT = 200;
/** Where the sun sits on the horizon at its lowest, and how far it climbs by noon. */
const HORIZON_Y = HEIGHT * 0.95;
const SUN_CLIMB = HEIGHT * 0.7;
const SUN_X = WIDTH * 0.86;
const SUN_RADIUS = 26;
/** The moon has its own square viewport on Today, so the wide sky's vertical crop cannot cut it off. */
const MOON = { x: 32, y: 32, radius: 24 };
/** Keep sky art out of the left-aligned heading text zone in every workspace header. */
const TEXT_SAFE_X = WIDTH * 0.42;

/** Horizontal offset of each workspace's slice into the shared panoramic sky (sidebar order). */
export const PANORAMA_OFFSETS: Record<Exclude<BackdropScene, "mail">, number> = {
  today: 0,
  calendar: 650,
  tasks: 1300,
  notes: 1950,
  contacts: 2600,
  files: 3250,
  agents: 3900,
};

/** Continuous cloud ellipses across the 5100-unit panorama. The first three match Today's original sky. */
const PANORAMA_CLOUDS: ReadonlyArray<readonly [number, number, number, number]> = [
  [WIDTH * 0.62, HEIGHT * 0.3, 90, 16],
  [WIDTH * 0.68, HEIGHT * 0.38, 60, 12],
  [WIDTH * 0.95, HEIGHT * 0.75, 70, 12],
  [1480, HEIGHT * 0.32, 84, 15],
  [1560, HEIGHT * 0.4, 54, 11],
  [1920, HEIGHT * 0.68, 76, 13],
  [2310, HEIGHT * 0.26, 88, 16],
  [2390, HEIGHT * 0.35, 58, 11],
  [2760, HEIGHT * 0.72, 72, 12],
  [3140, HEIGHT * 0.3, 92, 16],
  [3230, HEIGHT * 0.39, 62, 12],
  [3620, HEIGHT * 0.66, 78, 13],
  [3980, HEIGHT * 0.28, 86, 15],
  [4060, HEIGHT * 0.37, 56, 11],
  [4440, HEIGHT * 0.74, 74, 12],
  [4820, HEIGHT * 0.32, 88, 16],
  [4900, HEIGHT * 0.4, 58, 11],
];

/** Fixed dusk stars across the panorama. The first five match Today's original dusk sky. */
const DUSK_STARS = [[0.6, 0.55], [0.68, 0.28], [0.79, 0.16], [0.93, 0.62], [0.97, 0.22]] as const;
const PANORAMA_DUSK_STARS: ReadonlyArray<readonly [number, number]> = [
  ...DUSK_STARS.map(([x, y]) => [WIDTH * x, HEIGHT * y] as const),
  [1360, HEIGHT * 0.28], [1540, HEIGHT * 0.68], [1720, HEIGHT * 0.22],
  [1990, HEIGHT * 0.56], [2180, HEIGHT * 0.24], [2410, HEIGHT * 0.72],
  [2690, HEIGHT * 0.3], [2910, HEIGHT * 0.62], [3120, HEIGHT * 0.2],
  [3380, HEIGHT * 0.54], [3610, HEIGHT * 0.26], [3830, HEIGHT * 0.7],
  [4090, HEIGHT * 0.28], [4320, HEIGHT * 0.6], [4560, HEIGHT * 0.22],
  [4810, HEIGHT * 0.66], [5010, HEIGHT * 0.34],
];

/** Late-night sky keeps every dusk star and adds more, still at fixed places. */
const NIGHT_STARS_TODAY = [
  [0.52, 0.2], [0.56, 0.78], [0.64, 0.12], [0.73, 0.7], [0.76, 0.42], [0.83, 0.82],
  [0.9, 0.12], [0.95, 0.45], [0.99, 0.8], [0.46, 0.5], [0.42, 0.18], [0.7, 0.9],
] as const;
const PANORAMA_NIGHT_STARS: ReadonlyArray<readonly [number, number]> = [
  ...PANORAMA_DUSK_STARS,
  ...NIGHT_STARS_TODAY.map(([x, y]) => [WIDTH * x, HEIGHT * y] as const),
  [1290, HEIGHT * 0.76], [1420, HEIGHT * 0.14], [1610, HEIGHT * 0.44], [1790, HEIGHT * 0.82], [1860, HEIGHT * 0.32],
  [2060, HEIGHT * 0.16], [2250, HEIGHT * 0.78], [2340, HEIGHT * 0.46], [2510, HEIGHT * 0.22], [2590, HEIGHT * 0.86],
  [2790, HEIGHT * 0.14], [2980, HEIGHT * 0.8], [3050, HEIGHT * 0.42], [3220, HEIGHT * 0.68], [3310, HEIGHT * 0.2],
  [3490, HEIGHT * 0.84], [3690, HEIGHT * 0.46], [3760, HEIGHT * 0.14], [3920, HEIGHT * 0.78], [4010, HEIGHT * 0.42],
  [4190, HEIGHT * 0.16], [4390, HEIGHT * 0.82], [4480, HEIGHT * 0.44], [4670, HEIGHT * 0.72], [4740, HEIGHT * 0.18],
  [4910, HEIGHT * 0.82], [4980, HEIGHT * 0.5], [5060, HEIGHT * 0.18],
];

/**
 * Optional sky art behind workspace headers: between sunrise and sunset a
 * daytime sky whose sun stands higher toward noon on Today; a twilight sky
 * with a moon on Today and stars around it; and a dark late-night sky with more
 * stars and a brighter moon from 9 pm to 5 am. Other workspaces step across
 * the same horizontal panorama; Mail renders only the quiet gradient strip.
 * Original art drawn in code from theme tokens, hidden from assistive
 * technology, with no motion beyond a soft fade when the view switches that
 * reduced motion turns off.
 */
export function TodayBackdrop({ now, scene = "today" }: { now: Date; scene?: BackdropScene }) {
  const moonCutoutId = useId();
  const phase = skyPhase(now);
  if (scene === "mail") {
    return <div className="today-backdrop today-backdrop-gradient" data-phase={phase} data-scene="mail" aria-hidden="true" />;
  }
  const offset = PANORAMA_OFFSETS[scene];
  const artMinX = offset + TEXT_SAFE_X;
  const maxX = offset + WIDTH;
  const clouds = PANORAMA_CLOUDS.filter(([cx, , rx]) => cx - rx >= artMinX && cx - rx <= maxX);
  const stars = (phase === "night" ? PANORAMA_NIGHT_STARS : PANORAMA_DUSK_STARS).filter(([cx]) => cx >= artMinX && cx <= maxX);
  const showSun = phase === "day" && SUN_X - SUN_RADIUS >= artMinX && SUN_X - SUN_RADIUS <= maxX;
  return <div className="today-backdrop" data-phase={phase} data-scene={scene} aria-hidden="true">
    <svg viewBox={`${offset} 0 ${WIDTH} ${HEIGHT}`} preserveAspectRatio="xMaxYMid slice" focusable="false">
      {phase === "day" ? <>
        {clouds.map(([cx, cy, rx, ry]) => <ellipse key={`${cx}:${cy}`} className="today-backdrop-cloud" cx={cx} cy={cy} rx={rx} ry={ry} />)}
        {showSun ? <circle className="today-backdrop-sun" data-height={sunHeight(now).toFixed(2)} cx={SUN_X} cy={HORIZON_Y - SUN_CLIMB * sunHeight(now)} r={SUN_RADIUS} /> : null}
      </> : null}
    </svg>
    {phase !== "day" ? <svg className="today-backdrop-stars" focusable="false">
      {stars.map(([cx, cy], index) => <circle
        key={`${cx}:${cy}`}
        className="today-backdrop-star"
        cx={`${(((cx - offset) / WIDTH) * 100).toFixed(2)}%`}
        cy={`${((cy / HEIGHT) * 100).toFixed(2)}%`}
        r={index % 3 === 0 ? 1.4 : index % 3 === 1 ? 1.1 : 0.85}
      />)}
    </svg> : null}
    {phase !== "day" && scene === "today" ? <svg className="today-backdrop-moon-scene" viewBox="0 0 64 64" preserveAspectRatio="xMidYMid meet" focusable="false">
      <defs>
        <clipPath id={moonCutoutId} clipPathUnits="userSpaceOnUse">
          {/* Subtract the offset circle from the viewport so the real sky shows through. */}
          <path clipRule="evenodd" d="M0 0H64V64H0Z M44 4a22 22 0 1 0 0 44a22 22 0 1 0 0-44Z" />
        </clipPath>
      </defs>
      <circle className="today-backdrop-moon" cx={MOON.x} cy={MOON.y} r={MOON.radius} clipPath={`url(#${moonCutoutId})`} />
    </svg> : null}
  </div>;
}

/** Shared hook for workspace headers to subscribe to the Header Backdrop preference and clock. */
export function useWorkspaceBackdrop(scene: BackdropScene, nowOverride?: Date) {
  const scope = useBackdropScope();
  const enabled = backdropShowsIn(scope, scene);
  const [tick, setTick] = useState(() => new Date());
  useEffect(() => {
    if (!enabled || nowOverride) return;
    setTick(new Date());
    const timer = window.setInterval(() => setTick(new Date()), 60_000);
    return () => window.clearInterval(timer);
  }, [enabled, nowOverride]);
  const now = nowOverride ?? tick;
  const phase: SkyPhase = skyPhase(now);
  const darkSky = enabled && phase !== "day";
  return {
    enabled,
    phase,
    darkSky,
    skyAttr: darkSky ? ("dark" as const) : undefined,
    backdrop: enabled ? <TodayBackdrop now={now} scene={scene} /> : null,
  };
}
