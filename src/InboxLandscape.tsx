import { useId, type ReactNode } from "react";
import { skyPhase, sunHeight, type SkyPhase } from "./backdropPreference";

/**
 * Decorative inbox landscapes: ten original, account-sized local scenes drawn
 * in code, recoloured by the time of day. The caller picks `scene` (0-9, wraps
 * around), owns placement and any crossfade, and keeps this art hidden from
 * assistive technology. Colors come only from the backdrop theme tokens,
 * mixed toward black or white for receding terrain layers, so every scene
 * stays legible in both themes at every hour. The art never moves.
 */

const WIDTH = 1200;
const HEIGHT = 675;

type Palette = {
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

type SceneCtx = { palette: Palette; phase: SkyPhase; lit: boolean; now: Date };

const mix = (base: string, other: string, percent: number) => `color-mix(in srgb, ${base} ${percent}%, ${other})`;

function paletteForPhase(phase: SkyPhase): Palette {
  const skyTop = phase === "day" ? "var(--backdrop-sky-top)" : phase === "dusk" ? "var(--backdrop-dusk-top)" : "var(--backdrop-night-top)";
  const skyBottom = phase === "day" ? "var(--backdrop-sky-bottom)" : phase === "dusk" ? "var(--backdrop-dusk-bottom)" : "var(--backdrop-night-bottom)";
  const moon = phase === "dusk" ? "var(--backdrop-dusk-moon)" : "var(--backdrop-night-moon)";
  // The day sun token stays near the sky so header text keeps its contrast;
  // warm it with the star gold so the disc reads as a sun in either theme.
  const sun = mix("var(--backdrop-sun)", "var(--star)", 60);
  return {
    skyTop,
    skyBottom,
    orb: phase === "day" ? sun : moon,
    star: phase === "dusk" ? "var(--backdrop-dusk-star)" : "var(--backdrop-night-star)",
    cloud: phase === "day" ? "var(--backdrop-cloud)" : phase === "dusk" ? mix(skyBottom, "var(--backdrop-ink)", 55) : mix(skyBottom, "white", 82),
    far: mix(skyBottom, "black", 58),
    mid: mix(skyBottom, "black", 44),
    near: mix(skyBottom, "black", 32),
    fore: mix(skyBottom, "black", 16),
    pale: mix(skyBottom, "white", 38),
    water: mix(skyBottom, "white", 62),
    snowFar: mix(skyBottom, "white", 30),
    snowNear: mix(skyBottom, "white", 55),
    snowFore: mix(skyBottom, "white", 80),
    snowDot: mix(skyBottom, "white", 20),
    accent: "var(--accent)",
    glow: phase === "day" ? "var(--star)" : mix(moon, "var(--star)", 55),
  };
}

/** Deterministic 0-1 hash so a scene draws the same sky on every render. */
function hash01(n: number): number {
  const x = Math.sin(n * 127.1 + 311.7) * 43758.5453;
  return x - Math.floor(x);
}

function StarLayer({ palette, phase, seed }: { palette: Palette; phase: SkyPhase; seed: number }) {
  const count = phase === "night" ? 36 : 14;
  return <g>
    {Array.from({ length: count }, (_, i) => {
      const x = 30 + hash01(seed * 100 + i * 3) * (WIDTH - 60);
      const y = 24 + hash01(seed * 100 + i * 3 + 1) * 300;
      const r = 1 + hash01(seed * 100 + i * 3 + 2) * 1.5;
      return <circle key={`${seed}:${i}`} className="inbox-landscape-star" cx={x} cy={y} r={r} opacity={0.4 + hash01(seed + i) * 0.6} style={{ fill: palette.star }} />;
    })}
  </g>;
}

function CloudLayer({ palette, phase, seed }: { palette: Palette; phase: SkyPhase; seed: number }) {
  const opacity = phase === "day" ? 0.95 : phase === "dusk" ? 0.5 : 0.32;
  return <g opacity={opacity}>
    {[0, 1, 2].map((i) => {
      const x = 190 + hash01(seed * 7 + i * 5) * 880;
      const y = 66 + hash01(seed * 7 + i * 5 + 1) * 150;
      const s = 0.8 + hash01(seed * 7 + i * 5 + 2) * 0.9;
      return <g key={`${seed}:cloud:${i}`} transform={`translate(${x} ${y}) scale(${s})`} style={{ fill: palette.cloud }}>
        <ellipse cx="0" cy="0" rx="72" ry="19" />
        <ellipse cx="-48" cy="7" rx="47" ry="13" />
        <ellipse cx="50" cy="8" rx="54" ry="14" />
        <ellipse cx="8" cy="-13" rx="45" ry="16" />
      </g>;
    })}
  </g>;
}

function Orb({ palette, phase, now }: { palette: Palette; phase: SkyPhase; now: Date }) {
  const clipId = useId();
  const haloId = useId();
  const halo = <radialGradient id={haloId}>
    <stop offset="0" stopOpacity="0.5" style={{ stopColor: palette.orb }} />
    <stop offset="0.55" stopOpacity="0.16" style={{ stopColor: palette.orb }} />
    <stop offset="1" stopOpacity="0" style={{ stopColor: palette.orb }} />
  </radialGradient>;
  if (phase === "day") {
    const cy = 468 - 338 * sunHeight(now);
    return <g data-orb="sun">
      <defs>{halo}</defs>
      <circle cx="958" cy={cy} r="92" style={{ fill: `url(#${haloId})` }} />
      <circle cx="958" cy={cy} r="34" style={{ fill: palette.orb }} />
    </g>;
  }
  if (phase === "dusk") {
    return <g data-orb="moon">
      <defs>{halo}</defs>
      <circle cx="966" cy="318" r="66" style={{ fill: `url(#${haloId})` }} />
      <circle cx="966" cy="318" r="30" style={{ fill: palette.orb }} />
      <circle cx="956" cy="308" r="6" opacity="0.18" style={{ fill: palette.skyTop }} />
      <circle cx="978" cy="328" r="4" opacity="0.18" style={{ fill: palette.skyTop }} />
    </g>;
  }
  return <g data-orb="moon">
    <defs>
      {halo}
      <clipPath id={clipId}>
        <path clipRule="evenodd" d="M886 32h168v200h-168Z M986 122 m-25 0 a25 25 0 1 0 50 0 a25 25 0 1 0 -50 0" />
      </clipPath>
    </defs>
    <circle cx="966" cy="132" r="66" style={{ fill: `url(#${haloId})` }} />
    <circle cx="966" cy="132" r="31" clipPath={`url(#${clipId})`} style={{ fill: palette.orb }} />
  </g>;
}

function Birds({ palette, points }: { palette: Palette; points: ReadonlyArray<readonly [number, number, number]> }) {
  return <g fill="none" strokeWidth="3" strokeLinecap="round" opacity="0.65" style={{ stroke: palette.fore }}>
    {points.map(([x, y, s]) => <path key={`${x}:${y}`} transform={`translate(${x} ${y}) scale(${s})`} d="M-14 0 Q-6 -7 0 0 Q6 -7 14 0" />)}
  </g>;
}

function Pine({ x, y, s, fill, opacity = 1 }: { x: number; y: number; s: number; fill: string; opacity?: number }) {
  return <g transform={`translate(${x} ${y}) scale(${s})`} opacity={opacity} style={{ fill }}>
    <path d="M0 -68 L17 -36 L9 -36 L24 -16 L13 -16 L30 2 L-30 2 L-13 -16 L-24 -16 L-9 -36 L-17 -36 Z" />
    <rect x="-3.5" y="2" width="7" height="12" />
  </g>;
}

function AlpineScene({ palette: p, lit }: SceneCtx) {
  return <g data-detail="alpine-peaks">
    <path d="M0 470 L140 322 L262 422 L382 300 L522 432 L642 332 L782 452 L902 342 L1042 442 L1200 362 V675 H0 Z" style={{ fill: p.far }} />
    <path d="M352 336 L382 300 L414 338 L398 330 L382 344 L366 331 Z" style={{ fill: p.snowFar }} />
    <path d="M114 354 L140 322 L168 356 L152 348 L140 360 L128 349 Z" style={{ fill: p.snowFar }} />
    <path d="M876 374 L902 342 L930 376 L914 368 L902 380 L890 369 Z" style={{ fill: p.snowFar }} />
    <path d="M0 545 L182 432 L332 522 L502 422 L682 532 L852 442 L1022 532 L1200 472 V675 H0 Z" style={{ fill: p.mid }} />
    <path d="M0 675 V572 Q310 502 622 566 T1200 602 V675 Z" style={{ fill: p.near }} />
    <ellipse cx="300" cy="618" rx="148" ry="15" opacity="0.5" style={{ fill: p.pale }} />
    <path d="M0 675 V632 Q360 592 720 628 T1200 646 V675 Z" style={{ fill: p.fore }} />
    <Pine x={96} y={596} s={1.5} fill={p.fore} />
    <Pine x={152} y={618} s={1.1} fill={p.fore} />
    <Pine x={1052} y={606} s={1.7} fill={p.fore} />
    <Pine x={1112} y={626} s={1.2} fill={p.fore} />
    <g>
      <rect x="884" y="548" width="112" height="66" style={{ fill: p.fore }} />
      <path d="M872 550 L940 512 L1008 550 L994 550 L940 522 L886 550 Z" style={{ fill: p.snowFar }} />
      <rect x="962" y="516" width="13" height="26" style={{ fill: p.fore }} />
      <circle cx="968" cy="500" r="7" opacity="0.55" style={{ fill: p.pale }} />
      <circle cx="976" cy="486" r="10" opacity="0.4" style={{ fill: p.pale }} />
      <circle cx="988" cy="470" r="13" opacity="0.28" style={{ fill: p.pale }} />
      <rect x="904" y="572" width="20" height="24" style={{ fill: lit ? p.glow : p.pale }} />
      <rect x="950" y="572" width="20" height="24" style={{ fill: lit ? p.glow : p.pale }} />
      <path d="M978 572 h22 l0 42 h-22 Z" style={{ fill: p.pale }} />
    </g>
    <Birds palette={p} points={[[300, 210, 1], [352, 188, 0.8], [252, 182, 0.7]]} />
  </g>;
}

function LighthouseScene({ palette: p, lit }: SceneCtx) {
  return <g data-detail="lighthouse">
    <rect x="0" y="438" width={WIDTH} height="237" style={{ fill: p.water }} />
    <path d="M0 675 V478 Q130 424 268 458 L348 524 L306 675 Z" style={{ fill: p.mid }} />
    <path d="M0 675 V566 Q110 536 224 566 L282 612 L258 675 Z" style={{ fill: p.near }} />
    <path d="M896 442 Q1010 408 1200 438 V470 Q1030 448 896 442 Z" style={{ fill: p.far }} />
    <g strokeWidth="3" fill="none" strokeLinecap="round" opacity="0.55" style={{ stroke: p.pale }}>
      <path d="M60 520 q22 -10 44 0 q22 10 44 0" />
      <path d="M420 560 q24 -10 48 0 q24 10 48 0" />
      <path d="M760 616 q24 -10 48 0 q24 10 48 0" />
      <path d="M560 640 q20 -9 40 0 q20 9 40 0" />
    </g>
    <g>
      {lit ? <g data-beam="true">
        <polygon points="262,318 640,392 640,470" opacity="0.16" style={{ fill: p.glow }} />
        <polygon points="262,324 540,396 540,448" opacity="0.22" style={{ fill: p.glow }} />
      </g> : null}
      <path d="M228 458 L238 330 L262 330 L272 458 Z" style={{ fill: p.pale }} />
      <path d="M234 414 L266 414 L269 440 L231 440 Z" style={{ fill: p.accent }} />
      <path d="M239 366 L261 366 L263 388 L237 388 Z" style={{ fill: p.accent }} />
      <rect x="230" y="322" width="40" height="8" style={{ fill: p.fore }} />
      <rect x="238" y="294" width="24" height="28" style={{ fill: p.fore }} />
      <circle cx="250" cy="308" r="8" style={{ fill: lit ? p.glow : p.pale }} />
      <path d="M232 294 Q250 274 268 294 Z" style={{ fill: p.fore }} />
      <rect x="244" y="430" width="12" height="28" style={{ fill: p.fore }} />
    </g>
    <g>
      <path d="M828 522 L842 500 L906 500 L896 526 L856 526 Z" style={{ fill: p.fore }} />
      <path d="M862 500 L862 448 L892 498 Z" style={{ fill: p.far }} />
      <path d="M868 500 L868 460 L892 498 Z" style={{ fill: p.snowNear }} />
      <path d="M814 534 q48 10 96 0" fill="none" strokeWidth="3" strokeLinecap="round" opacity="0.6" style={{ stroke: p.pale }} />
    </g>
    <ellipse cx="120" cy="640" rx="72" ry="20" style={{ fill: p.fore }} />
    <ellipse cx="210" cy="656" rx="54" ry="15" style={{ fill: p.fore }} />
    <Birds palette={p} points={[[540, 200, 1], [604, 176, 0.8], [486, 168, 0.7], [660, 226, 0.9]]} />
  </g>;
}

function DesertScene({ palette: p }: SceneCtx) {
  return <g data-detail="desert-mesa">
    <path d="M0 512 V424 H288 V476 H508 V402 H816 V462 H1200 V675 H0 Z" style={{ fill: p.far }} />
    <path d="M288 492 H508 M508 442 H816" strokeWidth="5" opacity="0.45" style={{ stroke: p.near }} />
    <path d="M0 675 V540 Q330 478 660 528 T1200 556 V675 Z" style={{ fill: p.mid }} />
    <path d="M560 675 Q640 590 700 540 Q760 500 812 486 L832 500 Q760 536 712 588 Q664 640 632 675 Z" opacity="0.75" style={{ fill: p.pale }} />
    <path d="M0 675 V612 Q420 566 840 606 T1200 630 V675 Z" style={{ fill: p.near }} />
    <g style={{ fill: p.fore }}>
      <g transform="translate(238 574) scale(1.15)">
        <rect x="-9" y="-96" width="18" height="96" rx="9" />
        <path d="M-9 -58 h-22 a9 9 0 0 1 -9 -9 v-26 a8 8 0 0 1 16 0 v19 h15 Z" />
        <path d="M9 -44 h20 a9 9 0 0 0 9 -9 v-20 a8 8 0 0 0 -16 0 v11 h-13 Z" />
      </g>
      <g transform="translate(1024 606) scale(0.85)">
        <rect x="-9" y="-96" width="18" height="96" rx="9" />
        <path d="M9 -58 h22 a9 9 0 0 0 9 -9 v-26 a8 8 0 0 0 -16 0 v19 h-15 Z" />
      </g>
    </g>
    <g fill="none" style={{ stroke: p.fore }} strokeWidth="3" opacity="0.8">
      <circle cx="470" cy="600" r="17" />
      <path d="M456 592 q14 10 28 2 M460 612 q12 -12 24 -4" />
    </g>
    <ellipse cx="180" cy="644" rx="28" ry="8" opacity="0.85" style={{ fill: p.mid }} />
    <ellipse cx="902" cy="652" rx="36" ry="9" opacity="0.85" style={{ fill: p.mid }} />
    <Birds palette={p} points={[[360, 176, 1], [420, 152, 0.8]]} />
  </g>;
}

function ForestScene({ palette: p }: SceneCtx) {
  return <g data-detail="pine-forest">
    <path d="M0 500 Q300 424 620 470 T1200 486 V675 H0 Z" style={{ fill: p.far }} />
    <path d="M0 675 V536 Q360 474 720 522 T1200 548 V675 Z" style={{ fill: p.mid }} />
    {[70, 150, 238, 330, 428, 520, 618, 712, 806, 900, 994, 1086].map((x, i) => <Pine key={x} x={x} y={492 + (i % 3) * 16} s={0.62 + (i % 4) * 0.14} fill={p.near} />)}
    <path d="M0 675 V600 Q300 556 620 592 T1200 616 V675 Z" style={{ fill: p.near }} />
    <path d="M470 675 Q540 624 610 612 Q700 600 780 622 Q730 648 660 652 Q560 658 470 675 Z" opacity="0.85" style={{ fill: p.water }} />
    <path d="M0 675 V644 Q400 612 800 638 T1200 656 V675 Z" style={{ fill: p.fore }} />
    <Pine x={88} y={612} s={2.1} fill={p.fore} />
    <Pine x={180} y={634} s={1.4} fill={p.fore} />
    <Pine x={1064} y={600} s={2.4} fill={p.fore} />
    <Pine x={1140} y={632} s={1.5} fill={p.fore} />
    <g transform="translate(618 606) scale(1.3) translate(-618 -606)" style={{ fill: p.fore }}>
      <ellipse cx="618" cy="606" rx="42" ry="20" />
      <path d="M652 598 L668 572 L682 576 L672 604 Z" />
      <path d="M668 572 L696 562 L700 574 L684 582 L672 584 Z" />
      <path d="M676 566 L668 548 M684 564 L680 546 M676 566 L692 552 M684 564 L698 556" fill="none" strokeWidth="4" strokeLinecap="round" style={{ stroke: p.fore }} />
      <path d="M592 618 l-6 32 M606 622 l-2 34 M638 622 l4 34 M652 618 l10 30" strokeWidth="6" strokeLinecap="round" style={{ stroke: p.fore }} />
      <path d="M580 600 q-12 8 -10 22" fill="none" strokeWidth="5" strokeLinecap="round" style={{ stroke: p.fore }} />
    </g>
    <g strokeWidth="3" fill="none" strokeLinecap="round" opacity="0.6" style={{ stroke: p.pale }}>
      <path d="M520 636 h26 M566 644 h20 M688 640 h24" />
    </g>
  </g>;
}

function LakeScene({ palette: p, lit }: SceneCtx) {
  return <g data-detail="lake-canoe">
    <path d="M0 478 L210 348 L360 436 L540 326 L720 442 L900 340 L1050 430 L1200 378 V478 H0 Z" style={{ fill: p.far }} />
    <path d="M516 356 L540 326 L566 358 L552 350 L540 362 L528 351 Z" style={{ fill: p.snowFar }} />
    <path d="M188 374 L210 348 L234 376 L220 368 L210 379 L199 369 Z" style={{ fill: p.snowFar }} />
    <path d="M878 366 L900 340 L924 368 L910 360 L900 371 L889 361 Z" style={{ fill: p.snowFar }} />
    <rect x="0" y="472" width={WIDTH} height="203" style={{ fill: p.water }} />
    <g opacity="0.42">
      <path d="M0 478 L210 348 L360 436 L540 326 L720 442 L900 340 L1050 430 L1200 378 V478 H0 Z" transform="translate(0 950) scale(1 -1)" style={{ fill: p.far }} />
    </g>
    <path d="M0 472 H1200 V494 Q600 484 0 496 Z" opacity="0.85" style={{ fill: p.mid }} />
    <g strokeWidth="3" fill="none" strokeLinecap="round" opacity="0.5" style={{ stroke: p.pale }}>
      <path d="M120 500 h90 M340 516 h120 M640 502 h100 M920 518 h110" />
      <path d="M220 556 h80 M520 572 h110 M840 560 h90" />
    </g>
    <g opacity="0.75" style={{ fill: p.orb }}>
      <rect x="936" y="492" width="44" height="5" rx="2.5" />
      <rect x="926" y="514" width="64" height="5" rx="2.5" />
      <rect x="942" y="536" width="32" height="5" rx="2.5" />
      <rect x="932" y="558" width="52" height="4" rx="2" />
    </g>
    <g style={{ fill: p.fore }}>
      <path d="M0 536 L330 548 L326 568 L0 560 Z" />
      <rect x="52" y="556" width="12" height="52" />
      <rect x="176" y="560" width="12" height="48" />
      <rect x="292" y="562" width="12" height="44" />
    </g>
    <g>
      <path d="M648 566 Q720 592 806 566 L788 596 Q724 612 668 594 Z" style={{ fill: p.fore }} />
      <path d="M658 570 Q724 590 796 570" fill="none" strokeWidth="4" style={{ stroke: p.pale }} />
      <circle cx="724" cy="544" r="11" style={{ fill: p.fore }} />
      <path d="M716 554 q8 14 22 14 l10 8 -8 16 h-26 q-6 -18 2 -38 Z" style={{ fill: p.fore }} />
      <path d="M746 566 L792 612" strokeWidth="5" strokeLinecap="round" style={{ fill: p.fore, stroke: p.fore }} />
      <ellipse cx="800" cy="618" rx="11" ry="5" transform="rotate(38 800 618)" style={{ fill: p.pale }} />
      <ellipse cx="724" cy="606" rx="86" ry="9" fill="none" strokeWidth="3" opacity="0.6" style={{ stroke: p.pale }} />
    </g>
    <g>
      <ellipse cx="418" cy="604" rx="30" ry="13" style={{ fill: p.fore }} />
      <path d="M438 598 q10 -16 20 -14" fill="none" strokeWidth="7" strokeLinecap="round" style={{ stroke: p.fore }} />
      <circle cx="460" cy="582" r="8" style={{ fill: p.fore }} />
      <path d="M466 580 l14 4 -14 5 Z" style={{ fill: lit ? p.glow : p.pale }} />
    </g>
    <g strokeWidth="5" strokeLinecap="round" style={{ stroke: p.fore }}>
      <path d="M40 675 Q36 612 54 578 M72 675 Q76 620 66 590 M104 675 Q108 628 100 602" fill="none" />
      <path d="M1120 675 Q1114 616 1132 584 M1152 675 Q1156 624 1146 596" fill="none" />
    </g>
    <rect x="60" y="566" width="9" height="24" rx="4" style={{ fill: p.fore }} />
    <rect x="1138" y="574" width="9" height="24" rx="4" style={{ fill: p.fore }} />
  </g>;
}

function PrairieScene({ palette: p, lit }: SceneCtx) {
  return <g data-detail="prairie-barn">
    <path d="M0 478 Q240 436 520 452 Q820 468 1200 448 V675 H0 Z" style={{ fill: p.far }} />
    <path d="M0 470 Q300 440 620 456" fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.5" style={{ stroke: p.pale }} />
    {[176, 232, 1012, 1068].map((x) => <Pine key={x} x={x} y={460} s={0.62} fill={p.near} />)}
    <path d="M0 675 V534 Q360 492 720 520 Q980 540 1200 532 V675 Z" style={{ fill: p.mid }} />
    <g fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.45" style={{ stroke: p.near }}>
      <path d="M0 556 Q360 516 720 542 Q980 560 1200 554" />
      <path d="M0 586 Q360 548 720 572 Q980 588 1200 584" />
    </g>
    <g strokeWidth="3" strokeLinecap="round" opacity="0.5" style={{ stroke: p.pale }}>
      <path d="M40 514 Q180 490 320 500 M880 490 Q1020 476 1160 488" fill="none" />
      <path d="M120 550 l10 14 M210 554 l10 14 M300 558 l10 14 M980 552 l10 14 M1070 550 l10 14" fill="none" />
    </g>
    <path d="M0 675 V608 Q420 570 840 598 Q1040 612 1200 606 V675 Z" style={{ fill: p.near }} />
    <g fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.55" style={{ stroke: p.fore }}>
      <path d="M0 632 Q420 596 840 622 Q1040 634 1200 630" />
    </g>
    <path d="M0 675 V650 Q600 630 1200 654 V675 Z" style={{ fill: p.fore }} />
    <path d="M442 675 C476 612 424 578 386 550 C366 535 350 526 338 520 L362 508 C384 518 416 532 448 558 C498 600 542 638 574 675 Z" style={{ fill: p.pale }} />
    <g fill="none" strokeWidth="3" strokeLinecap="round" opacity="0.45" style={{ stroke: p.fore }}>
      <path d="M478 675 C502 620 462 586 424 560" />
      <path d="M540 675 C556 626 512 592 472 566" />
    </g>
    <g>
      <path d="M312 528 V438 L342 414 H408 L438 438 V528 Z" style={{ fill: p.accent }} />
      <path d="M438 438 L474 426 V514 L438 528 Z" style={{ fill: mix(p.accent, "black", 66) }} />
      <rect x="492" y="430" width="28" height="98" style={{ fill: p.pale }} />
      <path d="M492 432 Q506 408 520 432 Z" style={{ fill: p.fore }} />
      <path d="M492 458 H520 M492 484 H520 M492 508 H520" fill="none" strokeWidth="3" opacity="0.6" style={{ stroke: p.near }} />
      <path d="M300 444 L340 402 L410 402 L452 444 L437 450 L409 417 L341 417 L313 450 Z" style={{ fill: p.fore }} />
      <path d="M410 402 L472 390 L488 426 L452 444 L437 450 L409 417 Z" style={{ fill: mix(p.fore, "black", 72) }} />
      <path d="M342 404 H408" fill="none" strokeWidth="5" strokeLinecap="round" style={{ stroke: p.pale }} />
      <rect x="352" y="470" width="56" height="58" style={{ fill: p.fore }} />
      <path d="M352 470 L408 528 M408 470 L352 528" fill="none" strokeWidth="5" style={{ stroke: p.pale }} />
      <rect x="364" y="436" width="28" height="24" style={{ fill: lit ? p.glow : p.pale }} />
      <path d="M378 436 V460 M364 448 H392" fill="none" strokeWidth="3" style={{ stroke: p.fore }} />
      <rect x="326" y="478" width="16" height="20" style={{ fill: p.pale }} />
    </g>
    <g>
      <g style={{ stroke: p.fore }} strokeWidth="6" strokeLinecap="round" fill="none">
        <path d="M812 544 L838 396 M876 544 L850 396 M822 496 L866 496 M830 458 L858 458" />
      </g>
      <rect x="839" y="386" width="10" height="16" style={{ fill: p.fore }} />
      <circle cx="844" cy="374" r="36" fill="none" strokeWidth="5" style={{ stroke: p.fore }} />
      <path d="M844 338 V410 M808 374 H880 M819 349 L869 399 M869 349 L819 399" fill="none" strokeWidth="4" style={{ stroke: p.fore }} />
      <circle cx="844" cy="374" r="7" style={{ fill: p.fore }} />
      <path d="M878 373 H926" fill="none" strokeWidth="5" strokeLinecap="round" style={{ stroke: p.fore }} />
      <polygon points="882,364 926,350 926,390 882,382" style={{ fill: p.accent }} />
    </g>
    <g>
      <ellipse cx="618" cy="548" rx="27" ry="14" style={{ fill: p.pale }} />
      <path d="M596 542 Q618 532 640 542 M600 554 Q618 560 636 554" fill="none" strokeWidth="3" style={{ stroke: p.fore }} />
      <ellipse cx="742" cy="528" rx="19" ry="10" style={{ fill: p.pale }} />
      <path d="M728 524 Q742 517 756 524" fill="none" strokeWidth="3" style={{ stroke: p.fore }} />
    </g>
    <g fill="none" strokeWidth="6" strokeLinecap="round" style={{ stroke: p.fore }}>
      <path d="M604 566 Q800 548 996 566" />
      <path d="M604 588 Q800 572 996 588" />
    </g>
    {[640, 740, 840, 940].map((x) => <rect key={x} x={x} y={548 - Math.abs(x - 800) / 22} width="10" height="52" style={{ fill: p.fore }} />)}
    <g strokeWidth="3" strokeLinecap="round" opacity="0.7" style={{ stroke: p.fore }}>
      {[250, 700, 950].map((x) => <path key={x} d={`M${x} 614 q-3 -14 -10 -20 M${x + 8} 616 q0 -15 4 -22 M${x + 16} 614 q4 -13 10 -18`} fill="none" />)}
    </g>
    <g strokeWidth="4" strokeLinecap="round" style={{ stroke: p.pale }}>
      {[90, 140, 1080, 1130].map((x) => <path key={x} d={`M${x} 675 Q${x + 4} 642 ${x - 2} 620 M${x + 22} 675 Q${x + 26} 648 ${x + 20} 628`} fill="none" />)}
    </g>
    <Birds palette={p} points={[[560, 196, 1.1], [626, 172, 0.9]]} />
  </g>;
}

function CanyonScene({ palette: p, lit }: SceneCtx) {
  return <g data-detail="canyon-river">
    <path d="M0 675 V334 L348 430 L412 675 Z" style={{ fill: p.far }} />
    <path d="M1200 675 V334 L852 430 L788 675 Z" style={{ fill: p.far }} />
    <path d="M336 675 V514 Q600 482 864 514 V675 Z" style={{ fill: p.far }} />
    <g fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.4" style={{ stroke: p.pale }}>
      <path d="M380 556 Q600 526 820 556" />
      <path d="M420 600 Q600 574 780 600" />
    </g>
    <path d="M0 675 V424 L284 492 L348 675 Z" style={{ fill: p.mid }} />
    <path d="M1200 675 V424 L916 492 L852 675 Z" style={{ fill: p.mid }} />
    <g fill="none" strokeWidth="5" strokeLinecap="round" opacity="0.5" style={{ stroke: p.pale }}>
      <path d="M16 366 Q160 404 308 444" />
      <path d="M1184 366 Q1040 404 892 444" />
      <path d="M14 458 Q130 492 254 518" />
      <path d="M1186 458 Q1070 492 946 518" />
    </g>
    <g fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.5" style={{ stroke: p.near }}>
      <path d="M24 486 Q150 526 300 566" />
      <path d="M48 544 Q170 584 316 622" />
      <path d="M1176 486 Q1050 526 900 566" />
      <path d="M1152 544 Q1030 584 884 622" />
    </g>
    <g strokeWidth="4" strokeLinecap="round" opacity="0.35" style={{ stroke: p.pale }}>
      {[90, 170, 250].map((x) => <path key={x} d={`M${x} ${440 + (x % 3) * 10} l-8 34`} fill="none" />)}
      {[950, 1030, 1110].map((x) => <path key={x} d={`M${x} ${440 + (x % 3) * 10} l8 34`} fill="none" />)}
    </g>
    <path d="M578 524 C606 556 566 582 580 612 C590 634 606 652 622 675 L712 675 C692 648 672 630 664 606 C656 582 668 556 646 530 Z" style={{ fill: p.water }} />
    <path d="M612 540 C632 568 600 594 616 622 C628 642 644 656 658 668" fill="none" strokeWidth="6" strokeLinecap="round" opacity="0.7" style={{ stroke: p.pale }} />
    <g fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.75" style={{ stroke: p.snowFar }}>
      <path d="M600 566 q16 -8 32 0" />
      <path d="M596 606 q16 -8 32 0" />
      <path d="M620 644 q18 -9 36 0" />
      <ellipse cx="640" cy="658" rx="86" ry="13" opacity="0.5" />
    </g>
    <path d="M0 675 V540 L214 588 L266 675 Z" style={{ fill: p.near }} />
    <path d="M1200 675 V540 L986 588 L934 675 Z" style={{ fill: p.near }} />
    <path d="M0 675 V624 Q90 606 180 630 L214 675 Z" style={{ fill: p.fore }} />
    <path d="M1200 675 V624 Q1110 606 1020 630 L986 675 Z" style={{ fill: p.fore }} />
    <g fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.5" style={{ stroke: p.pale }}>
      <path d="M30 642 Q100 626 170 640" />
      <path d="M1170 642 Q1100 626 1030 640" />
    </g>
    <g>
      {[360, 460, 560, 660, 760, 840].map((x) => <rect key={x} x={x} y={450 - Math.abs(x - 600) / 24} width="8" height="26" style={{ fill: p.fore }} />)}
      <rect x="427" y="450" width="6" height="10" style={{ fill: p.fore }} />
      <rect x="586" y="446" width="6" height="10" style={{ fill: p.fore }} />
      <rect x="745" y="450" width="6" height="10" style={{ fill: p.fore }} />
      <path d="M296 466 Q600 434 904 466 L904 484 Q600 454 296 484 Z" style={{ fill: p.fore }} />
      <path d="M322 454 Q600 420 878 454" fill="none" strokeWidth="6" strokeLinecap="round" style={{ stroke: p.fore }} />
      <rect x="330" y="462" width="26" height="102" style={{ fill: p.fore }} />
      <rect x="587" y="462" width="26" height="112" style={{ fill: p.fore }} />
      <rect x="822" y="462" width="26" height="102" style={{ fill: p.fore }} />
      <path d="M356 492 Q471 426 586 492" fill="none" strokeWidth="12" style={{ stroke: p.fore }} />
      <path d="M614 492 Q729 426 844 492" fill="none" strokeWidth="12" style={{ stroke: p.fore }} />
      <path d="M380 462 Q471 408 562 462 M638 462 Q729 408 820 462" fill="none" strokeWidth="4" opacity="0.75" style={{ stroke: p.fore }} />
      {lit ? <g style={{ fill: p.glow }}>
        <circle cx="430" cy="448" r="6" />
        <circle cx="589" cy="444" r="6" />
        <circle cx="748" cy="448" r="6" />
      </g> : null}
    </g>
    <Pine x={140} y={392} s={1} fill={p.fore} />
    <Pine x={215} y={424} s={0.8} fill={p.fore} />
    <Pine x={1060} y={392} s={1.05} fill={p.fore} />
    <Pine x={985} y={424} s={0.8} fill={p.fore} />
    <Birds palette={p} points={[[600, 230, 1.2], [668, 206, 0.9], [536, 202, 0.8]]} />
  </g>;
}

function SnowVillageScene({ palette: p, lit }: SceneCtx) {
  const cabins = [
    { x: 600, y: 496, w: 88 },
    { x: 716, y: 480, w: 104 },
    { x: 816, y: 528, w: 112 },
  ];
  return <g data-detail="snowy-village">
    <path d="M0 512 Q320 424 640 466 Q940 500 1200 492 V675 H0 Z" style={{ fill: p.snowFar }} />
    <path d="M0 500 Q320 440 640 474" fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.6" style={{ stroke: p.snowNear }} />
    {[80, 150, 225, 300, 1020, 1090, 1150].map((x, i) => <Pine key={x} x={x} y={480 + (i % 2) * 10} s={0.55 + (i % 3) * 0.08} fill={p.fore} />)}
    <path d="M0 675 V576 Q380 516 760 560 Q1000 584 1200 590 V675 Z" style={{ fill: p.snowNear }} />
    <g strokeWidth="3" strokeLinecap="round" opacity="0.55" style={{ stroke: p.snowFore }}>
      <path d="M60 586 Q240 552 420 566 M760 600 Q940 622 1140 612" fill="none" />
    </g>
    <path d="M0 675 V640 Q440 602 880 634 Q1060 646 1200 652 V675 Z" style={{ fill: p.snowFore }} />
    <path d="M520 675 C580 636 660 622 732 604 C782 592 822 586 858 586" fill="none" strokeWidth="20" strokeLinecap="round" opacity="0.9" style={{ stroke: p.snowFar }} />
    <g fill="none" strokeWidth="3" opacity="0.35" style={{ stroke: p.fore }}>
      <ellipse cx="600" cy="640" rx="9" ry="4" transform="rotate(-18 600 640)" />
      <ellipse cx="654" cy="622" rx="9" ry="4" transform="rotate(-14 654 622)" />
      <ellipse cx="716" cy="608" rx="9" ry="4" transform="rotate(-12 716 608)" />
    </g>
    {cabins.map(({ x, y, w }) => <g key={x}>
      <ellipse cx={x + w / 2} cy={y + w * 0.58 + 4} rx={w * 0.56} ry="8" opacity="0.8" style={{ fill: p.snowNear }} />
      <rect x={x} y={y} width={w} height={w * 0.58} style={{ fill: p.fore }} />
      <rect x={x + w - 14} y={y} width="14" height={w * 0.58} opacity="0.85" style={{ fill: mix(p.fore, "black", 78) }} />
      <path d={`M${x + 30} ${y + 8} V${y + w * 0.58} M${x + w - 30} ${y + 8} V${y + w * 0.58}`} fill="none" strokeWidth="3" opacity="0.2" style={{ stroke: p.snowFar }} />
      <path d={`M${x - 14} ${y + 6} L${x + w / 2} ${y - 44} L${x + w + 14} ${y + 6} L${x + w - 6} ${y + 6} Q${x + w / 2} ${y - 14} ${x + 6} ${y + 6} Z`} style={{ fill: p.snowFar }} />
      <path d={`M${x - 14} ${y + 6} L${x + w / 2} ${y - 44} L${x + w + 14} ${y + 6}`} fill="none" strokeWidth="3" strokeLinecap="round" opacity="0.7" style={{ stroke: p.snowNear }} />
      {[0.28, 0.5, 0.72].map((f) => <path key={f} d={`M${x + w * f} ${y + 4} l-3 11 l7 -2 Z`} opacity="0.9" style={{ fill: p.snowNear }} />)}
      <rect x={x + w - 34} y={y - 36} width="13" height="30" style={{ fill: p.fore }} />
      <circle cx={x + w - 28} cy={y - 48} r="7" opacity="0.6" style={{ fill: p.snowFar }} />
      <circle cx={x + w - 20} cy={y - 62} r="10" opacity="0.45" style={{ fill: p.snowFar }} />
      <circle cx={x + w - 10} cy={y - 78} r="13" opacity="0.32" style={{ fill: p.snowFar }} />
      <rect x={x + 16} y={y + 18} width="18" height="20" style={{ fill: lit ? p.glow : p.snowFar }} />
      <rect x={x + w - 36} y={y + 18} width="18" height="20" style={{ fill: lit ? p.glow : p.snowFar }} />
      <path d={`M${x + 25} ${y + 18} V${y + 38} M${x + 16} ${y + 28} H${x + 34} M${x + w - 27} ${y + 18} V${y + 38} M${x + w - 36} ${y + 28} H${x + w - 18}`} fill="none" strokeWidth="3" style={{ stroke: p.fore }} />
      <rect x={x + w / 2 - 10} y={y + 26} width="20" height={w * 0.58 - 26} style={{ fill: p.snowFar }} />
      <circle cx={x + w / 2 + 5} cy={y + w * 0.58 - 14} r="2.5" style={{ fill: p.fore }} />
    </g>)}
    <g style={{ stroke: p.fore }} strokeWidth="6" strokeLinecap="round" fill="none">
      <path d="M250 590 V500 M250 540 L214 508 M250 526 L288 496 M252 512 L228 484 M252 510 L282 480 M250 552 L222 532 M250 548 L280 528" />
      <path d="M430 606 V524 M430 562 L402 536 M430 550 L462 524 M430 574 L408 556 M430 570 L456 552" />
    </g>
    <g fill="none" strokeWidth="2.5" strokeLinecap="round" opacity="0.7" style={{ stroke: p.snowFar }}>
      <path d="M254 536 L222 510 M254 522 L284 498 M255 508 L234 486" />
      <path d="M433 558 L408 538 M433 546 L458 526" />
    </g>
    <g>
      <circle cx="150" cy="622" r="36" strokeWidth="3" style={{ fill: p.snowFar, stroke: p.fore }} />
      <circle cx="150" cy="578" r="26" strokeWidth="3" style={{ fill: p.snowFar, stroke: p.fore }} />
      <circle cx="150" cy="544" r="17" strokeWidth="3" style={{ fill: p.snowFar, stroke: p.fore }} />
      <circle cx="145" cy="541" r="2.5" style={{ fill: p.fore }} />
      <circle cx="155" cy="541" r="2.5" style={{ fill: p.fore }} />
      <polygon points="150,546 168,550 150,553" style={{ fill: p.accent }} />
      <circle cx="150" cy="574" r="3" style={{ fill: p.fore }} />
      <circle cx="150" cy="590" r="3" style={{ fill: p.fore }} />
      <rect x="134" y="558" width="32" height="10" rx="5" style={{ fill: p.accent }} />
      <path d="M164 562 L172 584 L162 586 L156 566 Z" style={{ fill: p.accent }} />
      <path d="M128 574 L104 556 M172 574 L196 558" fill="none" strokeWidth="4" strokeLinecap="round" style={{ stroke: p.fore }} />
    </g>
    <g>
      <path d="M1020 560 Q1090 522 1160 548" fill="none" strokeWidth="4" opacity="0.6" style={{ stroke: p.fore }} />
      <path d="M1044 578 L1008 586 M1044 578 L1080 584" fill="none" strokeWidth="4" strokeLinecap="round" style={{ stroke: p.fore }} />
      <circle cx="1058" cy="534" r="8" style={{ fill: p.fore }} />
      <path d="M1058 542 L1044 570 M1058 546 L1076 560 M1058 550 L1042 564 M1044 570 L1032 578 M1044 570 L1058 578" fill="none" strokeWidth="5" strokeLinecap="round" style={{ stroke: p.fore }} />
    </g>
    <Pine x={64} y={644} s={1.5} fill={p.fore} />
    <Pine x={1136} y={638} s={1.3} fill={p.fore} />
    <g className="inbox-landscape-snow" style={{ fill: p.snowDot }}>
      {Array.from({ length: 42 }, (_, i) => <circle key={`snow:${i}`} cx={hash01(i * 3 + 5) * WIDTH} cy={hash01(i * 3 + 6) * 430 + 20} r={1.8 + hash01(i * 3 + 7) * 2} opacity={0.35 + hash01(i + 40) * 0.55} />)}
    </g>
  </g>;
}

function VineyardScene({ palette: p, lit }: SceneCtx) {
  return <g data-detail="vineyard-hills">
    <path d="M0 468 Q300 404 620 440 Q920 472 1200 456 V675 H0 Z" style={{ fill: p.far }} />
    <path d="M0 486 Q340 448 680 472 Q960 492 1200 484 V675 H0 Z" style={{ fill: mix(p.far, p.mid, 50) }} />
    <Pine x={140} y={454} s={0.7} fill={p.near} />
    <Pine x={205} y={460} s={0.55} fill={p.near} />
    <Pine x={1075} y={466} s={0.65} fill={p.near} />
    <path d="M0 675 V524 Q360 462 720 504 Q1000 532 1200 538 V675 Z" style={{ fill: p.mid }} />
    <g fill="none" strokeWidth="5" strokeLinecap="round" opacity="0.65" style={{ stroke: p.near }}>
      <path d="M0 548 Q360 492 720 530 Q1000 554 1200 560" />
      <path d="M0 578 Q360 524 720 560 Q1000 582 1200 588" />
    </g>
    <g style={{ fill: p.near }}>
      <ellipse cx="180" cy="524" rx="16" ry="6" opacity="0.85" />
      <ellipse cx="300" cy="516" rx="16" ry="6" opacity="0.85" />
      <ellipse cx="420" cy="516" rx="16" ry="6" opacity="0.85" />
      <ellipse cx="540" cy="522" rx="16" ry="6" opacity="0.85" />
      <ellipse cx="180" cy="555" rx="15" ry="5" opacity="0.85" />
      <ellipse cx="300" cy="546" rx="15" ry="5" opacity="0.85" />
      <ellipse cx="420" cy="544" rx="15" ry="5" opacity="0.85" />
      <ellipse cx="540" cy="551" rx="15" ry="5" opacity="0.85" />
    </g>
    <g strokeWidth="3" strokeLinecap="round" opacity="0.7" style={{ stroke: p.fore }}>
      <path d="M180 524 V512 M300 516 V504 M420 516 V504 M540 522 V510 M240 518 V506 M480 519 V507 M240 550 V539 M480 548 V537" fill="none" />
    </g>
    <path d="M0 675 V618 Q420 574 840 606 Q1040 624 1200 622 V675 Z" style={{ fill: p.near }} />
    <path d="M0 618 Q420 574 840 606 Q1040 624 1200 622" fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.5" style={{ stroke: p.pale }} />
    <g fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.5" style={{ stroke: p.fore }}>
      <path d="M60 644 Q420 610 840 632 Q1040 644 1200 642" />
    </g>
    <path d="M0 675 V652 Q600 632 1200 656 V675 Z" style={{ fill: p.fore }} />
    <path d="M800 534 C720 576 640 624 596 675 L672 675 C710 632 772 586 828 548 Z" opacity="0.85" style={{ fill: p.pale }} />
    <g fill="none" strokeWidth="3" strokeLinecap="round" opacity="0.35" style={{ stroke: p.fore }}>
      <path d="M812 540 C740 580 668 626 628 675" />
      <path d="M826 546 C762 588 700 630 664 675" />
    </g>
    <g>
      <rect x="760" y="452" width="132" height="84" style={{ fill: p.snowNear }} />
      <rect x="858" y="452" width="34" height="84" opacity="0.85" style={{ fill: mix(p.snowNear, "black", 84) }} />
      <rect x="760" y="526" width="132" height="10" style={{ fill: p.fore }} />
      <path d="M748 456 L826 412 L904 456 L890 456 L826 426 L762 456 Z" style={{ fill: p.fore }} />
      <path d="M802 425 L826 413 L850 425" fill="none" strokeWidth="4" strokeLinecap="round" style={{ stroke: p.pale }} />
      <path d="M772 444 L790 434 M862 434 L880 444 M782 452 L798 443 M854 443 L870 452" fill="none" strokeWidth="3" opacity="0.35" style={{ stroke: p.pale }} />
      <rect x="812" y="490" width="26" height="46" style={{ fill: p.fore }} />
      <rect x="776" y="474" width="18" height="20" style={{ fill: lit ? p.glow : p.fore }} />
      <rect x="858" y="474" width="18" height="20" style={{ fill: lit ? p.glow : p.fore }} />
      <path d="M785 474 V494 M776 484 H794 M867 474 V494 M858 484 H876" fill="none" strokeWidth="2.5" style={{ stroke: p.snowNear }} />
      <rect x="770" y="470" width="6" height="28" style={{ fill: p.accent }} />
      <rect x="876" y="470" width="6" height="28" style={{ fill: p.accent }} />
      <rect x="806" y="534" width="38" height="8" style={{ fill: p.fore }} />
      <rect x="800" y="542" width="50" height="8" style={{ fill: mix(p.fore, "black", 80) }} />
      <ellipse cx="796" cy="532" rx="10" ry="6" style={{ fill: p.fore }} />
      <ellipse cx="854" cy="532" rx="10" ry="6" style={{ fill: p.fore }} />
    </g>
    <g style={{ fill: p.fore }}>
      <path d="M700 542 C688 486 690 448 700 410 C710 448 712 486 700 542 Z" />
      <path d="M740 546 C730 494 732 460 740 426 C748 460 750 494 740 546 Z" />
      <path d="M940 550 C930 500 932 464 940 432 C948 464 950 500 940 550 Z" />
      <path d="M380 578 C371 532 373 498 380 470 C387 498 389 532 380 578 Z" />
      <rect x="697" y="540" width="6" height="12" />
      <rect x="737" y="544" width="6" height="12" />
      <rect x="937" y="548" width="6" height="12" />
      <rect x="377" y="576" width="6" height="12" />
    </g>
    <g fill="none" strokeWidth="3" strokeLinecap="round" opacity="0.35" style={{ stroke: p.pale }}>
      <path d="M694 520 C690 484 692 452 698 428" />
      <path d="M734 524 C731 492 733 462 738 442" />
      <path d="M934 528 C931 496 933 466 938 448" />
      <path d="M375 556 C372 528 374 502 378 484" />
    </g>
    <g>
      <rect x="116" y="556" width="10" height="46" style={{ fill: p.fore }} />
      <ellipse cx="121" cy="532" rx="42" ry="34" style={{ fill: p.near }} />
      <ellipse cx="94" cy="546" rx="26" ry="20" style={{ fill: p.near }} />
      <ellipse cx="148" cy="546" rx="26" ry="20" style={{ fill: p.near }} />
      <g opacity="0.5" style={{ fill: p.pale }}>
        <circle cx="104" cy="522" r="3" />
        <circle cx="132" cy="514" r="3" />
        <circle cx="142" cy="538" r="3" />
        <circle cx="112" cy="544" r="3" />
      </g>
    </g>
    <Birds palette={p} points={[[330, 210, 1], [392, 188, 0.8]]} />
  </g>;
}

function WaterfallScene({ palette: p, phase }: SceneCtx) {
  return <g data-detail="waterfall">
    <path d="M0 675 V300 L260 380 L340 675 Z" style={{ fill: p.far }} />
    <path d="M1200 675 V300 L940 380 L860 675 Z" style={{ fill: p.far }} />
    <path d="M0 675 V430 L210 480 L280 675 Z" style={{ fill: p.mid }} />
    <path d="M1200 675 V430 L990 480 L920 675 Z" style={{ fill: p.mid }} />
    <path d="M330 360 L470 322 H730 L870 360 V540 H330 Z" style={{ fill: p.near }} />
    {phase === "day" ? <g data-rainbow="true" fill="none" strokeWidth="10" opacity="0.42">
      <path d="M365 568 A235 235 0 0 1 835 568" style={{ stroke: p.accent }} />
      <path d="M383 568 A217 217 0 0 1 817 568" style={{ stroke: "var(--star)" }} />
      <path d="M401 568 A199 199 0 0 1 799 568" style={{ stroke: "var(--success)" }} />
    </g> : null}
    <g>
      <path d="M512 338 Q528 440 518 548 L566 548 Q560 440 574 338 Z" style={{ fill: p.pale }} />
      <path d="M584 338 Q600 430 594 528 L640 528 Q636 430 648 338 Z" style={{ fill: p.water }} />
      <path d="M656 338 Q666 420 660 500 L688 500 Q684 420 692 338 Z" opacity="0.9" style={{ fill: p.pale }} />
      <path d="M508 338 H696 L690 357 H514 Z" style={{ fill: p.snowFar }} />
      <g strokeWidth="4" strokeLinecap="round" opacity="0.8" style={{ stroke: p.snowDot }}>
        <path d="M534 366 V520 M552 356 V536 M608 360 V506 M626 356 V516 M672 366 V482" fill="none" />
      </g>
    </g>
    <path d="M330 675 V600 Q600 560 870 600 V675 Z" style={{ fill: p.fore }} />
    <ellipse cx="596" cy="566" rx="150" ry="34" style={{ fill: p.water }} />
    <g fill="none" strokeWidth="4" opacity="0.8" style={{ stroke: p.snowFar }}>
      <ellipse cx="596" cy="560" rx="88" ry="18" />
      <ellipse cx="596" cy="572" rx="52" ry="11" />
    </g>
    <g style={{ fill: p.pale }}>
      <ellipse cx="520" cy="528" rx="56" ry="15" opacity="0.5" />
      <ellipse cx="676" cy="522" rx="48" ry="13" opacity="0.45" />
      <ellipse cx="598" cy="540" rx="70" ry="16" opacity="0.55" />
    </g>
    <g style={{ fill: p.fore }}>
      <path d="M180 675 Q150 610 210 584 Q250 620 240 675 Z" />
      <path d="M1010 675 Q1046 612 990 586 Q954 622 964 675 Z" />
      <rect x="300" y="638" width="170" height="16" rx="8" transform="rotate(-4 385 646)" />
    </g>
    <Pine x={120} y={470} s={1.2} fill={p.fore} />
    <Pine x={1082} y={470} s={1.3} fill={p.fore} />
  </g>;
}

const SCENES: ReadonlyArray<(ctx: SceneCtx) => ReactNode> = [
  AlpineScene,
  LighthouseScene,
  DesertScene,
  ForestScene,
  LakeScene,
  PrairieScene,
  CanyonScene,
  SnowVillageScene,
  VineyardScene,
  WaterfallScene,
];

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
  const palette = paletteForPhase(phase);
  const index = Number.isFinite(scene) ? ((Math.trunc(scene) % 10) + 10) % 10 : 0;
  const skyId = useId();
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
        <stop offset="1" style={{ stopColor: palette.skyBottom }} />
      </linearGradient>
    </defs>
    <rect width={WIDTH} height={HEIGHT} style={{ fill: `url(#${skyId})` }} />
    {phase === "day" ? null : <StarLayer palette={palette} phase={phase} seed={index + 1} />}
    <CloudLayer palette={palette} phase={phase} seed={index + 3} />
    <Orb palette={palette} phase={phase} now={now} />
    {SCENES[index]({ palette, phase, lit: phase !== "day", now })}
  </svg>;
}
