import { useId, useState, type CSSProperties, type ReactNode } from "react";
import { hash01 } from "../landscapeRandom";
import { sunHeight, type SkyPhase } from "../backdropPreference";

export const WIDTH = 1200;
export const HEIGHT = 675;

export type Palette = {
  horizon: string;
  skyTop: string;
  skyBottom: string;
  orb: string;
  star: string;
  cloud: string;
  far: string;
  mid: string;
  near: string;
  fore: string;
  pale: string;
  water: string;
  snowFar: string;
  snowNear: string;
  snowFore: string;
  snowDot: string;
  accent: string;
  glow: string;
};

export type SceneCtx = { palette: Palette; phase: SkyPhase; lit: boolean; now: Date };

export type LandscapeScene = {
  id: string;
  label: string;
  pigment: string;
  twinkle?: boolean;
  flock?: boolean;
  meteor?: boolean;
  sceneSelectors?: readonly string[];
  Component: (ctx: SceneCtx) => ReactNode;
};

export const mix = (base: string, other: string, percent: number) => `color-mix(in srgb, ${base} ${percent}%, ${other})`;

export function paletteForPhase(phase: SkyPhase, pigment: string): Palette {
  const day = phase === "day";
  const dusk = phase === "dusk";
  const skyTop = day ? "var(--backdrop-sky-top)" : dusk ? "var(--backdrop-dusk-top)" : "var(--backdrop-night-top)";
  const skyBottom = day ? "var(--backdrop-sky-bottom)" : dusk ? "var(--backdrop-dusk-bottom)" : "var(--backdrop-night-bottom)";
  const moon = dusk ? "var(--backdrop-dusk-moon)" : "var(--backdrop-night-moon)";
  const amber = "var(--landscape-amber)";
  const twilight = "var(--backdrop-night-top)";
  const terrain = `var(--landscape-${pigment})`;
  const horizon = day ? mix(skyBottom, "var(--landscape-haze)", 42) : dusk ? "var(--landscape-afterglow)" : mix(skyBottom, terrain, 60);
  const mid = mix(terrain, skyBottom, day ? 89 : dusk ? 46 : 24);
  const shade = day ? twilight : dusk ? skyTop : mix(twilight, "black", 45);
  const snow = mix(skyBottom, "white", day ? 22 : dusk ? 46 : 57);
  return {
    skyTop, skyBottom, horizon,
    orb: day ? mix(amber, "white", 74) : moon,
    star: dusk ? "var(--backdrop-dusk-star)" : "var(--backdrop-night-star)",
    cloud: day ? "var(--backdrop-cloud)" : mix(skyBottom, "white", dusk ? 62 : 79),
    far: mix(mid, day ? "var(--landscape-haze)" : dusk ? horizon : "var(--backdrop-night-star)", day ? 62 : dusk ? 70 : 85),
    mid,
    near: mix(mid, shade, 63),
    fore: mix(mid, shade, 26),
    pale: mix(snow, skyBottom, 75),
    water: mix("var(--landscape-water)", skyBottom, day ? 78 : dusk ? 42 : 29),
    snowFar: snow,
    snowNear: mix(snow, mid, 75),
    snowFore: mix(snow, mid, 54),
    snowDot: mix(snow, "white", 52),
    accent: mix("var(--landscape-terracotta)", skyBottom, day ? 94 : dusk ? 73 : 40),
    glow: day ? amber : mix(moon, amber, 26),
  };
}

/** A soft pool of light without a blur filter on the full-size illustration. */
export function Glow({ x, y, radius, color }: { x: number; y: number; radius: number; color: string }) {
  const id = useId();
  return <g>
    <defs>
      <radialGradient id={id}>
        <stop stopColor={color} stopOpacity=".55" />
        <stop offset=".38" stopColor={color} stopOpacity=".2" />
        <stop offset="1" stopColor={color} stopOpacity="0" />
      </radialGradient>
    </defs>
    <circle cx={x} cy={y} r={radius} fill={`url(#${id})`} />
  </g>;
}

// Pick highlights from the fixed sky, clear of the moon and recap.
// The first 14 positions are also visible at twilight.
const starDiamond = "M0 -8C1 -2.5 2 -1 7 0C2 1 1 2.5 0 8C-1 2.5 -2 1 -7 0C-2 -1 -1 -2.5 0 -8Z";
function twinklingStar(i: number, x: number, y: number, r: number, color: string) {
  const kind = [4, 17].includes(i) ? "sparkle" : [2, 12, 15, 26, 31].includes(i) ? "diamond"
    : [3, 6, 11, 18, 20, 21, 24, 29, 33].includes(i) ? "round" : "dot";
  const position = `translate(${x} ${y})`;
  if (kind === "dot") {
    return <circle key={i} className="inbox-landscape-star" data-star={kind} transform={position}
      r={r * .65} fill={mix(color, "black", 48 + Math.round(hash01(i + 3) * 44))} />;
  }
  const size = kind === "sparkle" ? 1.35 : .72 + r * .14;
  const style = {
    animationDuration: `${12 + hash01(i) * 11}s`,
    animationDelay: `-${hash01(i + 1) * 12}s`,
    "--star-peak": kind === "round" ? 1.15 : kind === "diamond" ? 1.24 : 1.3,
  } as CSSProperties;

  return <g key={i} className="inbox-landscape-star" data-star={kind} transform={`${position} scale(${size})`}
    fill={kind === "round" ? color : mix(color, "white", 35)}>
    {/* A steady pinprick remains as the tapered rays fade back into the sky. */}
    {kind !== "round" && <circle r="1.55" opacity=".8" />}
    <g className="vista-twinkle" style={style}>
      {kind === "round" ? <circle r="2.35" /> : <path d={starDiamond} />}
      {kind === "sparkle" && <path d={starDiamond} transform="rotate(45) scale(.74)" opacity=".8" />}
    </g>
  </g>;
}

export function StarLayer({ palette, phase, seed, twinkle }: { palette: Palette; phase: SkyPhase; seed: number; twinkle: boolean }) {
  const count = phase === "night" ? 36 : 14;
  return <g>
    {Array.from({ length: count }, (_, i) => {
      const x = 30 + hash01(seed * 100 + i * 3) * (WIDTH - 60);
      const y = 24 + hash01(seed * 100 + i * 3 + 1) * 300;
      const r = 1 + hash01(seed * 100 + i * 3 + 2) * 1.5;
      if (twinkle) return twinklingStar(i, x, y, r, palette.star);
      return <circle key={`${seed}:${i}`} className="inbox-landscape-star" cx={x} cy={y} r={r}
        opacity={0.4 + hash01(seed + i) * 0.6} style={{ fill: palette.star }} />;
    })}
  </g>;
}

export function CloudLayer({ palette, phase, seed }: { palette: Palette; phase: SkyPhase; seed: number }) {
  // Two high banks framing the text, then a thin shelf of haze at the horizon.
  return <g opacity={phase === "day" ? 0.9 : phase === "dusk" ? 0.48 : 0.25} fill={palette.cloud}>
    {[0, 1, 2].map(i => {
      const x = ([110, 1120, 240][i] ?? 0) + hash01(seed + i) * 64;
      const y = ([87, 190, 248][i] ?? 0) + hash01(seed * 5 + i) * 45;
      const s = 0.76 + hash01(seed * 7 + i) * 0.45;
      return <g key={i} transform={`translate(${x} ${y}) scale(${i === 1 ? -s : s} ${i === 2 ? 0.42 : s})`}
        fill={i === 2 && phase === "day" ? mix(palette.cloud, palette.horizon, 40) : undefined}
        opacity={i === 2 ? 0.68 : undefined}>
        <path d="M-185 0 Q-176 -7 -136 -9 Q-122 -28 -89 -24 C-76 -55 -15 -66 3 -28 Q34 -35 53 -15 C90 -16 94 -7 115 -6 L174 0 Q72 5 -185 0Z" />
        <path opacity=".52" d="M-90 10h126l-92 4ZM63 15l74 -1 -32 3Z" />
      </g>;
    })}
  </g>;
}

export function Orb({ palette, phase, now }: { palette: Palette; phase: SkyPhase; now: Date }) {
  const clipId = useId();
  if (phase === "day") {
    const cy = 365 - 220 * sunHeight(now);
    return <g data-orb="sun">
      <Glow x={958} y={cy} radius={92} color={palette.orb} />
      <circle cx="958" cy={cy} r="40" fill="none" stroke={palette.orb} opacity=".48" strokeWidth="2" />
      <circle cx="958" cy={cy} r="34" style={{ fill: palette.orb }} />
    </g>;
  }
  if (phase === "dusk") {
    return <g data-orb="moon">
      <Glow x={966} y={253} radius={66} color={palette.orb} />
      <circle cx="966" cy="253" r="30" style={{ fill: palette.orb }} />
      <circle cx="956" cy="243" r="6" opacity="0.18" style={{ fill: palette.skyTop }} />
      <circle cx="978" cy="263" r="4" opacity="0.18" style={{ fill: palette.skyTop }} />
    </g>;
  }
  return <g data-orb="moon">
    <defs>
      <clipPath id={clipId}>
        <path clipRule="evenodd" d="M886 32h168v200h-168Z M986 122 m-25 0 a25 25 0 1 0 50 0 a25 25 0 1 0 -50 0" />
      </clipPath>
    </defs>
    <Glow x={966} y={132} radius={66} color={palette.orb} />
    <circle cx="966" cy="132" r="31" clipPath={`url(#${clipId})`} style={{ fill: palette.orb }} />
  </g>;
}

export function Birds({ palette, points }: { palette: Palette; points: ReadonlyArray<readonly [number, number, number]> }) {
  return <g className="landscape-birds" fill="none" strokeWidth="3" strokeLinecap="round" opacity="0.65" style={{ stroke: palette.fore }}>
    {points.map(([x, y, s]) => <path key={`${x}:${y}`} transform={`translate(${x} ${y}) scale(${s})`} d="M-14 0 Q-6 -7 0 0 Q6 -7 14 0" />)}
  </g>;
}

export const PINE_PATH = "M0 -70 Q-2 -58 -8 -49 L-4 -50 L-14 -36 L-8 -38 L-19 -23 L-12 -26 L-24 -10 L-17 -12 L-29 2 L-2 -2 L-2 14 H2 V-2 L26 3 L16 -12 L23 -10 L11 -26 L18 -24 L8 -39 L13 -37 L4 -51 L7 -50Z";

export function Pine({ x, y, s, fill, opacity = 1 }: { x: number; y: number; s: number; fill: string; opacity?: number }) {
  return <path transform={`translate(${x} ${y}) scale(${s})`} opacity={opacity} fill={fill} d={PINE_PATH} />;
}

/** A continuous tree line. The small silhouettes share a path, even on a long ridge. */
export function Grove({ x, y, width, height, fill }: { x: number; y: number; width: number; height: number; fill: string }) {
  const count = Math.ceil(width / (height * 0.27));
  const step = width / count;
  const trees = Array.from({ length: count }, (_, i) => {
    const h = Math.round(height * (0.34 + hash01(i + x) * 0.66));
    const w = Math.round(step * (0.65 + hash01(i + y) * 0.6));
    const bough = Math.round(w * 0.7);
    const inset = Math.round(w * 0.26);
    const tip = w - bough + inset;
    const crown = Math.round(h * 0.57);
    return `M${Math.round(i * step)} 0l${bough} -${crown}h-${inset}l${tip} -${h - crown}l${tip} ${h - crown}h-${inset}l${bough} ${crown}Z`;
  });
  return <path transform={`translate(${x} ${y})`} d={trees.join("")} fill={fill} />;
}

/** Receding glitter on the water, with a broken path of light under the orb. */
export function Ripples({ palette: p, y, depth, shimmer = false }: { palette: Palette; y: number; depth: number; shimmer?: boolean }) {
  return <g fill="none" strokeLinecap="round">
    {Array.from({ length: 36 }, (_, i) => {
      const t = (i + 1) / 36;
      const light = i % 3 === 0;
      const x = light ? 958 - 45 * t + (hash01(i) - 0.5) * 120 * t : hash01(i) * WIDTH;
      const w = (10 + hash01(i + 12) * 90) * (0.35 + t);
      const ripple = <path key={i} d={`M${x} ${y + t * depth} h${w}`} stroke={light ? p.orb : p.snowDot}
        strokeWidth={1 + t * 2} opacity={light ? 0.7 - t * 0.45 : 0.25} />;
      if (!shimmer || (!light && i % 4 !== 1)) return ripple;
      return <g key={i} className="lake-glint" style={{ animationDelay: `-${hash01(i + 20) * 8}s` }}>{ripple}</g>;
    })}
  </g>;
}

export function Fireflies({ points, color, className }: {
  points: ReadonlyArray<readonly [number, number]>;
  color: string;
  className: string;
}) {
  return points.map(([x, y], i) =>
    <g key={x} transform={`translate(${x} ${y})`} fill={color} opacity={0.58 + hash01(i) * 0.42}>
      <g className={className} style={{
        "--firefly-duration": `${(5.4 + hash01(i + 11) * 4.2).toFixed(2)}s`,
        animationDelay: `${-(hash01(i + 23) * 8).toFixed(2)}s`,
        "--firefly-x": `${Math.round((hash01(i + 31) < .5 ? -1 : 1) * (8 + hash01(i + 41) * 8))}px`,
        "--firefly-y": `${Math.round((hash01(i + 53) < .5 ? -1 : 1) * (6 + hash01(i + 61) * 7))}px`,
      } as CSSProperties}>
        <Glow x={0} y={0} radius={17} color={color} />
        <circle r={2 + hash01(i)} />
      </g>
    </g>);
}

// The last bird's exit starts the next quiet interval. CSS delays pause with
// the scene, so leaving the window never builds up a queue of encounters.
export function SkyFlock({ fill, seed, dusk, kind }: { fill: string; seed: number; dusk: boolean; kind?: "gulls" | "eagles" }) {
  const [pass, setPass] = useState(0);
  const route = seed + pass * 100;
  const size = hash01(route);
  const count = dusk || kind === "eagles" ? (size < .7 ? 1 : 2)
    : size < .18 ? 1 : size < .63 ? 2 : size < .84 ? 3 : size < .95 ? 4 : 5;
  const gap = hash01(route + 1);
  const wait = pass === 0 ? 2000 + gap * 2600 : dusk ? 45_000 + gap * 45_000 : 20_000 + gap * 25_000;
  const reverse = hash01(route + 2) < .5;
  const spacing = 440 + hash01(route + 3) * 180;
  const straggler = count > 1 && hash01(route + 4) < .25 ? 1300 : 0;
  const lastLag = (count - 1) * spacing + straggler;
  // Budget the stagger inside the 12–22 second crossing, even with a straggler.
  const duration = 12_000 + Math.floor(hash01(route + 5) * (10_000 - Math.ceil(lastLag)));
  const height = Math.round(hash01(route + 6) * 30);

  return <g key={pass} className="vista-flock" fill={fill}
    transform={`translate(${reverse ? WIDTH : 0} ${height}) scale(${reverse ? -1 : 1} 1)`}
    style={{ "--duration-vista-flight": `${duration}ms`, "--climb": `${140 + hash01(route + 7) * 55}px` } as CSSProperties}>
    {Array.from({ length: count }, (_, i) => {
      const last = i === count - 1;
      const lag = last ? lastLag : i * spacing;
      const rise = i === 0 ? 0 : Math.round(hash01(route + 10 + i) * 40 - 22);
      const scale = i === 0 ? 1 : .7 + hash01(route + 20 + i) * .3;
      const style = {
        "--takeoff": `${Math.round(wait + lag)}ms`,
        "--wing-lag": `${Math.round(hash01(route + 30 + i) * 1500)}ms`,
      } as CSSProperties;
      return <g key={i} className="vista-flight" style={style}
        onAnimationEnd={event => {
          if (last && event.animationName === "vista-cross") setPass(pass + 1);
        }}>
        <g className="vista-soar">
          <g transform={`translate(0 ${rise}) scale(${scale})`}>
            <path d="M-7 2L-1 -1Q2 -4 4 -1L7 0L2 1L-2 1L-7 4Z" />
            <g className="vista-wings">
              <path d={kind === "eagles"
                ? "M0 1L-13 -1L-22 -6L-16 -5L-21 -8L-14 -6Q-6 -7 0 -2Q6 -7 14 -6L21 -8L16 -5L22 -6L13 -1Z" : kind === "gulls"
                ? "M0 1Q-9 -6 -20 -2Q-10 -10 0 -2Q10 -10 20 -2Q10 -6 0 1Z"
                : "M0 1Q-6 -4 -15 -6Q-6 -7 0 -2Q5 -8 15 -7Q6 -5 1 1Z"} />
            </g>
          </g>
        </g>
      </g>;
    })}
  </g>;
}

export function SkyMeteor({ fill, seed, reflect = false }: { fill: string; seed: number; reflect?: boolean }) {
  const [pass, setPass] = useState(0);
  const route = seed + 50 + pass * 100;
  // Streak outwards on either side of the recap, with a tapered tail behind the head.
  const direction = hash01(route) < .5 ? -1 : 1;
  const x = WIDTH / 2 + direction * (135 + hash01(route + 1) * 65);
  // Keep the bright part of the trail in view even in a panoramic crop.
  const y = 137 + hash01(route + 2) * 40;
  const angle = 18 + hash01(route + 3) * 17;
  const streak = (reflection: boolean) => <g fill={fill} transform={`translate(${x} ${y}) scale(${direction} 1) rotate(${angle})`}>
    <g className="vista-meteor" style={{ animationDelay: `${60 + hash01(route + 4) * 119}s` }}
      onAnimationEnd={reflection ? undefined : event => {
        if (event.animationName === "vista-streak") setPass(pass + 1);
      }}>
      <path d={reflection ? "M-68 0L-41 -1V1ZM-32 0L0 -1.6V1.6Z" : "M-78 0L0 -1.4V1.4Z"} opacity=".65" />
      <circle r="2.3" />
    </g>
  </g>;
  return <g key={pass}>
    {streak(false)}
    {reflect && <g transform="translate(0 684) scale(1 -.64)" opacity=".5">{streak(true)}</g>}
  </g>;
}
