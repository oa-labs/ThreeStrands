import { useState, type CSSProperties } from "react";
import { hash01 } from "./landscapeRandom";

const PLANTS = [
  "M367 564l-26 -38 29 24 -4 -47 14 45 23 -32 -13 40 36 -13 -26 23Z",
  "M783 578l-25 -23 26 11 3 -29 7 29 18 -17 -10 26Z",
];

// With the base anchored, positive skew moves the tip left. Start at
// the upwind plant and let the downwind plant schedule the next gust.
export function MesaBrush({ fill, seed, night }: { fill: string; seed: number; night: boolean }) {
  const [gust, setGust] = useState(0);
  const route = seed + 60 + gust * 100;
  const lead = night ? 90_000 + hash01(route) * 90_000 : 30_000 + hash01(route) * 60_000;
  const stagger = 500 + hash01(route + 1) * 400;
  const lean = (hash01(route + 2) < .5 ? -1 : 1) * (12 + hash01(route + 3) * 4);
  const first = lean < 0 ? 0 : 1;
  return <>
    {PLANTS.map((d, i) => <g key={`${night}:${gust}:${i}`} className="mesa-brush"
      style={{ "--gust-wait": `${Math.round(i === first ? lead : lead + stagger)}ms`, "--gust-lean": `${lean.toFixed(1)}deg` } as CSSProperties}
      onAnimationEnd={i !== first ? event => {
        if (event.animationName === "mesa-gust") setGust(g => g + 1);
      } : undefined}>
      <path fill={fill} d={d} />
    </g>)}
  </>;
}
