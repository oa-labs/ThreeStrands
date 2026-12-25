import { useState, type CSSProperties } from "react";

/** Deterministic 0-1 hash so a gust schedule is stable across re-renders. */
function hash01(n: number): number {
  const x = Math.sin(n * 127.1 + 311.7) * 43758.5453;
  return x - Math.floor(x);
}

// The two foreground spiky plants from DesertScene, split so CSS can skew
// each one separately. Concatenated they are the original compound path.
const PLANTS = [
  "M367 564l-26 -38 29 24 -4 -47 14 45 23 -32 -13 40 36 -13 -26 23Z",
  "M783 578l-25 -23 26 11 3 -29 7 29 18 -17 -10 26Z",
];

/**
 * Draws the two mesa plants and schedules brief staggered gusts over them.
 * Each plant gets its wait as --gust-wait and the shared signed lean as
 * --gust-lean; the caller supplies the skewX-around-bottom-center CSS. The
 * next gust is scheduled when the last plant's mesa-gust animation ends, so
 * paused or reduced motion simply leaves the plants still. No timers.
 */
export function MesaBrush({ fill, seed, night }: { fill: string; seed: number; night: boolean }) {
  const [gust, setGust] = useState(0);
  const route = seed + gust * 100;
  const lead = night ? 90_000 + hash01(route) * 90_000 : 30_000 + hash01(route) * 60_000;
  const stagger = 500 + hash01(route + 1) * 400;
  const lean = (hash01(route + 2) < .5 ? -1 : 1) * (12 + hash01(route + 3) * 4);
  return <>
    {PLANTS.map((d, i) => <g key={`${gust}:${i}`} className="mesa-brush"
      style={{ "--gust-wait": `${Math.round(lead + i * stagger)}ms`, "--gust-lean": `${lean.toFixed(1)}deg` } as CSSProperties}
      onAnimationEnd={i === PLANTS.length - 1 ? event => {
        if (event.animationName === "mesa-gust") setGust(g => g + 1);
      } : undefined}>
      <path fill={fill} d={d} />
    </g>)}
  </>;
}
