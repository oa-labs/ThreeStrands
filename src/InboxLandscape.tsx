import { useId, useState, type CSSProperties, type ReactNode } from "react";
import { hash01 } from "./landscapeRandom";
import { LakeFish } from "./LakeFish";
import { MesaBrush } from "./MesaBrush";
import { skyPhase, sunHeight, type SkyPhase } from "./backdropPreference";

/**
 * Decorative inbox landscapes: ten original, account-sized local scenes drawn
 * in code, recoloured by the time of day. The caller picks `scene` (0-9, wraps
 * around), owns placement and any crossfade, and keeps this art hidden from
 * assistive technology. Landscape pigments mix with the sky tokens to
 * suggest distant haze and cooler, deeper foreground shadows. Landscape motion lives in inboxZero.css.
 */

const WIDTH = 1200;
const HEIGHT = 675;

type Palette = {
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

type SceneCtx = { palette: Palette; phase: SkyPhase; lit: boolean; now: Date };

const mix = (base: string, other: string, percent: number) => `color-mix(in srgb, ${base} ${percent}%, ${other})`;

function paletteForPhase(phase: SkyPhase, pigment: string): Palette {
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
function Glow({ x, y, radius, color }: { x: number; y: number; radius: number; color: string }) {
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

function StarLayer({ palette, phase, seed, twinkle }: { palette: Palette; phase: SkyPhase; seed: number; twinkle: boolean }) {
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

function CloudLayer({ palette, phase, seed }: { palette: Palette; phase: SkyPhase; seed: number }) {
  // Two high banks framing the text, then a thin shelf of haze at the horizon.
  return <g opacity={phase === "day" ? 0.9 : phase === "dusk" ? 0.48 : 0.25} fill={palette.cloud}>
    {[0, 1, 2].map(i => {
      const x = [110, 1120, 240][i] + hash01(seed + i) * 64;
      const y = [87, 190, 248][i] + hash01(seed * 5 + i) * 45;
      const s = 0.76 + hash01(seed * 7 + i) * 0.45;
      return <g key={i} transform={`translate(${x} ${y}) scale(${i === 1 ? -s : s} ${i === 2 ? 0.42 : s})`}>
        <path d="M-185 0 Q-176 -7 -136 -9 Q-122 -28 -89 -24 C-76 -55 -15 -66 3 -28 Q34 -35 53 -15 C90 -16 94 -7 115 -6 L174 0 Q72 5 -185 0Z" />
        <path opacity=".52" d="M-90 10h126l-92 4ZM63 15l74 -1 -32 3Z" />
      </g>;
    })}
  </g>;
}

function Orb({ palette, phase, now }: { palette: Palette; phase: SkyPhase; now: Date }) {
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

function Birds({ palette, points }: { palette: Palette; points: ReadonlyArray<readonly [number, number, number]> }) {
  return <g className="landscape-birds" fill="none" strokeWidth="3" strokeLinecap="round" opacity="0.65" style={{ stroke: palette.fore }}>
    {points.map(([x, y, s]) => <path key={`${x}:${y}`} transform={`translate(${x} ${y}) scale(${s})`} d="M-14 0 Q-6 -7 0 0 Q6 -7 14 0" />)}
  </g>;
}

const PINE_PATH = "M0 -70 Q-2 -58 -8 -49 L-4 -50 L-14 -36 L-8 -38 L-19 -23 L-12 -26 L-24 -10 L-17 -12 L-29 2 L-2 -2 L-2 14 H2 V-2 L26 3 L16 -12 L23 -10 L11 -26 L18 -24 L8 -39 L13 -37 L4 -51 L7 -50Z";

function Pine({ x, y, s, fill, opacity = 1 }: { x: number; y: number; s: number; fill: string; opacity?: number }) {
  return <path transform={`translate(${x} ${y}) scale(${s})`} opacity={opacity} fill={fill} d={PINE_PATH} />;
}

/** A continuous tree line. The small silhouettes share a path, even on a long ridge. */
function Grove({ x, y, width, height, fill }: { x: number; y: number; width: number; height: number; fill: string }) {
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
function Ripples({ palette: p, y, depth, shimmer = false }: { palette: Palette; y: number; depth: number; shimmer?: boolean }) {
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

function AlpineScene({ palette: p, lit }: SceneCtx) {
  return <g data-detail="alpine-peaks">
    <path fill={p.far} d="M0 351L106 297 147 345 204 332 388 450 558 356 592 370 693 310 725 324 797 284 921 391 999 362 1098 301 1200 354V675H0Z" />
    <path fill={p.snowNear} d="M652 336L693 310 725 324 797 284 862 340 808 320 822 344 783 309 737 348 695 325Z" />
    <path fill={p.mid} d="M0 480L163 395 248 312 292 321 366 237 409 286 438 299 506 374 553 390 678 498V675H0Z" />
    <path fill={p.near} d="M0 480L163 395 248 312 214 395 286 342 330 325 366 237 378 315 349 371 362 394 265 502Z" />
    <path fill={p.snowDot} d="M209 350L248 312 292 321 366 237 409 286 438 299 506 374 435 328 448 358 385 302 401 349 367 323 331 353 318 347 263 385 300 336 251 327Z" />
    <path fill={p.snowFore} d="M366 237L367 323 331 353 318 347 263 385 300 336 251 327 209 350 248 312 292 321Z" />
    <path fill={p.mid} d="M1200 326L1040 399 970 388 756 451 632 447 488 509H1200Z" />
    <Grove x={676} y={479} width={524} height={48} fill={p.near} />
    <path fill={p.near} d="M0 395Q84 406 213 455T525 490L625 514Q915 425 1200 425V675H0Z" />
    <path fill={p.water} d="M390 489H780L625 508 967 533 303 589 415 536 560 509Z" />
    <path fill={p.pale} opacity=".7" d="M426 491H713L535 496ZM470 531L720 524 637 533Z" />
    <path fill={p.mid} d="M0 488Q215 505 526 578Q757 495 1200 466V675H0Z" />
    <path fill={p.far} d="M814 531C807 554 687 551 756 567S641 593 529 675H410C514 590 777 584 716 571S775 544 803 531Z" />
    <path fill={p.fore} d="M0 538Q215 515 631 642Q950 562 1200 507V675H0Z" />
    <Pine x={695} y={514} s={1.05} fill={p.fore} />
    <Pine x={726} y={507} s={0.72} fill={p.fore} />
    <path fill={p.fore} d="M757 531V477L805 436 856 481V531Z" />
    <path fill={p.near} d="M850 480H913V531H850Z" />
    <path fill={p.accent} d="M805 436H880L925 482H850Z" />
    <path fill="none" stroke={p.snowFar} strokeWidth="6" d="M744 486L805 434 853 482H925" />
    <path fill={lit ? p.glow : p.snowDot} d="M770 489h14v20h-14Z M875 489h18v19h-18Z M800 464h10v11h-10Z" />
    <path fill={p.mid} d="M803 489h22v42h-22Z" />
    <path fill={p.fore} d="M858 451V416H876V451ZM854 416V410H880V416Z" />
    <path fill={p.snowDot} opacity=".55" d="M866 410C842 374 919 389 892 339C941 388 870 379 866 410Z" />
    {lit && <Glow x={884} y={498} radius={32} color={p.glow} />}
    <path stroke={p.fore} strokeWidth="2" d="M777 489v20m-7 -10h14M884 489v19m-9 -9h18" />
    {/* A pair of skis leaning against the cabin. */}
    <path d="M745 532l12 -38q1 -4 5 -5M753 532l12 -38q1 -4 5 -5" strokeWidth="4" strokeLinecap="round" stroke={p.accent} fill="none" />
    <path fill={p.fore} opacity=".42" d="M757 531H913L756 555 645 549Z" />
    <path d="M0 550L173 572 349 601 419 641 0 675ZM931 596L1020 552 1141 524 1200 528V675H930Z" fill={p.fore} />
    <Pine x={164} y={559} s={2.8} fill={p.fore} />
    <Pine x={247} y={573} s={1.8} fill={p.fore} />
    <Pine x={998} y={553} s={2.4} fill={p.fore} />
    <Pine x={1084} y={521} s={3.4} fill={p.fore} />
    <Birds palette={p} points={[[202, 206, 0.9], [247, 190, 0.7], [172, 183, 0.5]]} />
  </g>;
}

// Keep the waterline fixed as the back and dorsal fin roll through it.
function SurfacingWhale({ palette: p, seed }: { palette: Palette; seed: number }) {
  const waterline = useId();
  const [pass, setPass] = useState(0);
  const route = seed + 70 + pass * 100;
  const delay = pass ? 105 + hash01(route) * 105 : 35 + hash01(route) * 30;
  const x = (hash01(route + 1) < .5 ? 494 : 661) + hash01(route + 2) * 10;
  return <g key={pass} transform={`translate(${x} 449) scale(${hash01(route + 3) < .5 ? -1 : 1} 1)`}
    style={{ "--whale-wait": `${delay}s` } as CSSProperties}>
    <defs>
      <clipPath id={waterline}><rect x="-62" y="-38" width="124" height="38" /></clipPath>
    </defs>
    <g className="coast-whale" onAnimationEnd={event => {
      if (event.animationName === "whale-surface") setPass(pass + 1);
    }}>
      <g clipPath={`url(#${waterline})`}>
        <g className="coast-back">
          <path fill={p.fore} d="M-40 6Q-29 2 -22 -3Q-22 -8 -27 -12Q-20 -13 -14 -7C-3 -13 26 -10 36 0L42 8Z" />
        </g>
      </g>
      <g className="coast-spout" fill={p.snowDot}>
        <path d="M0 0Q1 -10 -8 -14Q-3 -16 0 -10Q2 -19 8 -18Q2 -12 2 0Z" />
        <circle cx="-6" cy="-18" r="1.2" /><circle cx="10" cy="-14" r="1" />
      </g>
      <path fill={p.pale} d="M-50 1Q-23 -1 7 1L-23 3ZM14 1L48 0L30 2Z" />
    </g>
  </g>;
}

function LighthouseScene({ palette: p, lit, phase, now }: SceneCtx) {
  const [seed] = useState(() => now.getTime() % 86_400_000);
  const beam = useId();
  return <g data-detail="lighthouse">
    <defs>
      <linearGradient id={beam}>
        <stop stopColor={p.glow} stopOpacity=".75" />
        <stop offset="1" stopColor={p.glow} stopOpacity="0" />
      </linearGradient>
    </defs>
    {phase !== "night" && <SkyFlock key={phase} gulls dusk={lit} fill={lit ? p.pale : p.fore} seed={seed} />}
    <path fill={p.far} d="M617 424L708 407 774 413 874 390 916 391 1060 351 1200 365V427Z" />
    <path fill={p.mid} d="M883 431L989 399 1050 406 1169 380 1200 390V436Z" />
    <path fill={p.water} d="M0 421H1200V675H0Z" />
    <path fill={p.near} opacity=".35" d="M0 519Q340 560 604 546T1200 506V675H0Z" />
    <Ripples palette={p} y={425} depth={199} />
    <g fill={p.snowFar} opacity=".72">
      <g className="coast-wave"><path d="M500 493q43 -8 78 -1l-38 -1ZM884 470q35 -7 60 0l-24 -2Z" /></g>
      <g className="coast-wave"><path d="M594 563q34 -11 98 -2l-47 -2ZM933 518q59 -12 105 0l-64 -4Z" /></g>
      <g className="coast-wave"><path d="M433 601q58 -15 139 -4l-70 -1ZM754 584q69 -13 125 -1l-63 -4Z" /></g>
    </g>
    {phase !== "night" && <SurfacingWhale palette={p} seed={seed} />}
    <path fill={p.snowNear} d="M0 512L422 505Q522 532 433 529T390 542Q439 550 296 563Q216 573 285 576L0 602Z" />
    <path fill={p.snowDot} d="M429 511Q498 506 515 523Q486 510 429 521ZM266 580Q383 561 413 567L284 585Z" />
    <path fill={p.near} d="M0 367L165 415 315 411 417 436 474 522 347 514 382 534 252 557 0 597Z" />
    <path fill={p.mid} d="M0 367L165 415 315 411 417 436 346 445 324 488 297 441 218 464 191 506 179 452 0 443Z" />
    <path fill={p.fore} d="M0 476L90 457 124 492 216 520 246 575 0 617ZM480 543L508 520 553 544Z" />
    {lit && <g transform="translate(306 272)">
      <g data-beam="true">
        <path d="M0 -5L655 6V150L0 5Z" fill={`url(#${beam})`} />
      </g>
    </g>}
    <path fill={p.snowDot} d="M276 423L290 293H322L337 423Z" />
    <path fill={p.accent} d="M285 336H327L330 361H282ZM279 389H333L336 412H277Z" />
    <path fill={p.fore} opacity=".3" d="M276 423L290 293H304L299 423Z" />
    <path fill={p.fore} d="M275 285H337V293H275Z M285 285V259H327V285Z M277 259L306 240 335 259Z M304 241V222H308V241Z M299 392Q306 382 313 392V423H299Z M303 314h6v11h-6Z" />
    <path fill={lit ? p.glow : p.snowDot} d="M291 264h8v17h-8Z M302 264h11v17h-11Z M316 264h7v17h-7Z" />
    <path fill="none" stroke={p.fore} strokeWidth="2" d="M276 288V274H336V288M282 274V288M330 274V288" />
    {lit && <Glow x={308} y={273} radius={44} color={p.glow} />}
    <path fill={p.pale} d="M192 423V384H263V423Z" />
    <path fill={p.accent} d="M179 386L199 366H251L274 386Z" />
    <path fill={lit ? p.glow : p.fore} d="M204 395h11v13h-11Z M237 395h11v13h-11Z" />
    <path fill={p.fore} d="M222 423V403H232V423Z" />
    <path stroke={p.near} fill="none" strokeWidth="3" d="M350 430V409M378 434V415M406 438V421M350 413L407 425" />
    <path fill={p.fore} d="M721 510Q777 517 845 504L823 525H742Z M784 513V423H787V513Z" />
    <path fill={p.snowDot} d="M779 429L738 503 779 499ZM792 452Q819 463 832 496L792 500Z" />
    <path fill={p.accent} d="M787 424l-24 6 24 5Z" />
    <path fill={p.pale} d="M610 534L752 523 864 527 795 531Z M733 545L817 538 787 546Z" />
    {/* Channel marker, with a broken reflection beside the shoal. */}
    <g transform="translate(592 479) rotate(6)">
      <g className="coast-buoy">
        <path fill={p.accent} d="M-12 0L-7 -22H7L12 0Z" />
        <path fill={p.snowFar} d="M-9 -15H9L10 -10H-10Z" />
        <path stroke={p.fore} strokeWidth="3" d="M0 -21V-33" />
        {lit && <Glow x={0} y={-33} radius={18} color={p.glow} />}
        <circle cy="-33" r="4" fill={lit ? p.glow : p.accent} />
      </g>
    </g>
    <path stroke={p.snowFar} strokeWidth="2" d="M564 480h52m-39 11h31" opacity=".7" />
    <path fill={lit ? p.glow : p.accent} opacity=".6" d="M579 484h24l-8 5h-12ZM588 494h12v3h-12Z" />
    <path fill={p.fore} d="M0 548L154 532 292 609 364 615 445 675H0ZM1200 547L1111 566 1065 618 931 642 887 675H1200Z" />
    {phase !== "night" && <Birds palette={p} points={[[165, 231, 1.1], [217, 204, 0.9], [156, 189, 0.6]]} />}
  </g>;
}

// The last bird's exit starts the next quiet interval. CSS delays pause with
// the scene, so leaving the window never builds up a queue of encounters.
function SkyFlock({ fill, seed, dusk, gulls = false }: { fill: string; seed: number; dusk: boolean; gulls?: boolean }) {
  const [pass, setPass] = useState(0);
  const route = seed + pass * 100;
  const size = hash01(route);
  const count = dusk ? (size < .7 ? 1 : 2)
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
              <path d={gulls
                ? "M0 1Q-9 -6 -20 -2Q-10 -10 0 -2Q10 -10 20 -2Q10 -6 0 1Z"
                : "M0 1Q-6 -4 -15 -6Q-6 -7 0 -2Q5 -8 15 -7Q6 -5 1 1Z"} />
            </g>
          </g>
        </g>
      </g>;
    })}
  </g>;
}

function SkyMeteor({ fill, seed, reflect = false }: { fill: string; seed: number; reflect?: boolean }) {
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

function DesertScene({ palette: p, phase, lit, now }: SceneCtx) {
  // Keep the visit seed stable when the clock updates the sky.
  const [seed] = useState(() => now.getTime() % 86_400_000);
  return <g data-detail="desert-mesa">
    {phase === "night"
      ? <SkyMeteor fill={p.star} seed={seed} />
      : <SkyFlock key={phase} dusk={phase === "dusk"} fill={lit ? p.pale : mix(p.fore, "var(--text)", 48)} seed={seed} />}
    <path fill={p.far} d="M0 395L109 372 165 413 420 437 561 397 582 359 698 354 711 390 781 414 896 390 1200 405V675H0Z" />
    <path fill={p.mid} d="M0 466L147 411 210 384 226 324 247 318 260 273 392 278 405 299 420 301 428 372 481 419 561 450 739 448 810 395 835 334 873 331 876 363 892 357 906 310 956 307 967 373 992 381 1022 416 1200 461V675H0Z" />
    <path fill={p.near} d="M0 466L210 384 226 324 247 318 260 273 331 276 319 315 343 325 328 378 307 389 297 416 199 445 335 458ZM288 319L273 380 273 332ZM349 391L374 309 377 365ZM711 467L810 395 835 334 854 332 845 406 883 398 906 310 929 309 930 341 914 371 908 428Z" />
    <path fill={p.snowNear} opacity=".35" d="M252 302L260 273 392 278 397 286 275 283ZM349 325L421 318 422 326ZM903 323L906 310 956 307 958 318ZM144 430L273 406 235 418Z" />
    <path fill={p.accent} d="M0 402Q269 484 622 459T1200 423V675H0Z" />
    <path fill={p.mid} d="M0 520Q272 436 637 491T1200 472V675H0Z" />
    <path fill={p.horizon} opacity=".76" d="M688 448C340 490 995 460 726 526Q522 575 554 675H358Q310 569 685 512C993 466 311 495 688 448Z" />
    <path fill={p.near} d="M0 494Q321 496 502 675H0ZM1200 485Q829 511 688 675H1200Z" />
    <path fill={p.fore} d="M0 548L124 524 338 576 495 675H0ZM1200 530L1045 560 985 594 837 620 780 675H1200Z" />
    {[[283,546,1.25],[952,562,0.91],[1006,551,0.54],[406,488,0.35]].map(([x,y,s]) =>
      <g key={x} transform={`translate(${x} ${y}) scale(${s})`} stroke={p.fore} fill="none" strokeLinecap="round">
        <path d="M0 0V-118M0 -47Q-32 -45 -32 -66V-85M0 -72Q25 -71 25 -89V-99" strokeWidth="13" />
        <path d="M-48 4L11 -1" strokeWidth="5" />
        <path d="M3 -114V-78M28 -97V-88" stroke={p.mid} strokeWidth="2" />
      </g>)}
    {/* Creosote shadows and tiny blossoms on the two nearest saguaros. */}
    <path fill={p.near} opacity=".65" d="M142 477l108 -14 -24 7ZM738 452l92 -19 26 3ZM847 511l83 -8 -45 9Z" />
    {[[283, 392], [243, 432], [314, 415], [952, 450], [923, 481]].map(([x, y]) =>
      <g key={x} transform={`translate(${x} ${y})`}>
        <path d="M0 4Q-9 2 -11 -8L-4 -5 0 -14 4 -5 11 -8Q8 3 0 4" fill={lit ? p.snowDot : p.accent} />
        <circle cy="-2" r="3" fill={p.glow} />
      </g>)}
    <MesaBrush fill={p.fore} seed={seed} night={phase === "night"} />
    <path fill={p.fore} opacity=".68" d="M345 566L431 560 404 570 352 574ZM742 580L812 572 800 583Z" />
    {phase !== "night" && <Birds palette={p} points={[[335, 204, 0.75], [302, 185, 0.5]]} />}
  </g>;
}

const FOREST_PINES: ReadonlyArray<readonly [number, number, number]> = [
  [-5, 537, 4.8], [94, 564, 3.5], [188, 546, 4.3], [283, 580, 2.7], [346, 583, 1.6],
  [861, 577, 2.1], [936, 554, 3.8], [1000, 542, 2.5], [1117, 521, 4.7], [1200, 535, 3],
];

const FOREST_FIREFLIES: ReadonlyArray<readonly [number, number]> = [
  [291, 468], [349, 491], [392, 455], [432, 532], [461, 513],
  [706, 471], [777, 438], [825, 496], [884, 447],
];

function ForestPines({ fill, seed, night }: { fill: string; seed: number; night: boolean }) {
  const [gust, setGust] = useState(0);
  const route = seed + 60 + gust * 100;
  const lead = gust === 0
    ? 1500 + hash01(route) * 2000
    : night ? 24_000 + hash01(route) * 24_000 : 14_000 + hash01(route) * 14_000;
  const waveSpan = 1400 + hash01(route + 1) * 700;
  // Positive skew moves treetops left, so wind travels right-to-left.
  const dir = hash01(route + 2) < .5 ? -1 : 1;
  const baseLean = dir * (1.8 + hash01(route + 3) * 1.2);
  const last = dir < 0 ? FOREST_PINES.length - 1 : 0;
  return <>
    {FOREST_PINES.map(([x, y, s], i) => {
      const progress = dir < 0 ? (x + 5) / 1205 : (1200 - x) / 1205;
      const wait = Math.round(lead + progress * waveSpan);
      const lean = baseLean * (0.85 + hash01(route + 10 + i) * 0.35);
      return <g key={x} transform={`translate(${x} ${y + 14 * s}) scale(${s})`}>
        <g key={`${night}:${gust}`} className="forest-pine"
          style={{ "--pine-wait": `${wait}ms`, "--pine-lean": `${lean.toFixed(2)}deg` } as CSSProperties}
          onAnimationEnd={i === last ? e => {
            if (e.animationName === "forest-sway") setGust(g => g + 1);
          } : undefined}>
          <path transform="translate(0 -14)" fill={fill} d={PINE_PATH} />
        </g>
      </g>;
    })}
  </>;
}

function ForestLeaves({ fill, seed, dusk }: { fill: string; seed: number; dusk: boolean }) {
  const [pass, setPass] = useState(0);
  const route = seed + 40 + pass * 100;
  const pick = hash01(route);
  const count = dusk ? (pick < .7 ? 1 : 2) : pick < .3 ? 1 : pick < .75 ? 2 : 3;
  const wait = pass === 0
    ? (dusk ? 4000 + hash01(route + 1) * 4000 : 3000 + hash01(route + 1) * 3000)
    : (dusk ? 26_000 + hash01(route + 1) * 24_000 : 14_000 + hash01(route + 1) * 18_000);
  const duration = Math.round(7500 + hash01(route + 2) * 3500);

  return <g key={pass} className="forest-leaves" fill={fill}>
    {Array.from({ length: count }, (_, i) => {
      const fromLeft = hash01(route + 10 + i) < .5;
      const x = fromLeft ? 70 + hash01(route + 15 + i) * 270 : 860 + hash01(route + 15 + i) * 270;
      const drift = (fromLeft ? 1 : -1) * (30 + hash01(route + 18 + i) * 40);
      const y = 240 + hash01(route + 20 + i) * 90;
      const leafWait = Math.round(wait + i * (700 + hash01(route + 30 + i) * 600));
      const sway = (hash01(route + 40 + i) < .5 ? -1 : 1) * (16 + Math.round(hash01(route + 45 + i) * 12));
      return <g key={i} transform={`translate(${Math.round(x)} ${Math.round(y)})`}>
        <g className="forest-leaf-fall"
          style={{
            "--duration-forest-leaf": `${duration}ms`,
            "--leaf-wait": `${leafWait}ms`,
            "--leaf-drift": `${Math.round(drift)}px`,
          } as CSSProperties}
          onAnimationEnd={i === count - 1 ? e => {
            if (e.animationName === "forest-leaf-fall") setPass(p => p + 1);
          } : undefined}>
          <g className="forest-leaf-flutter"
            style={{
              "--duration-forest-leaf": `${duration}ms`,
              "--leaf-wait": `${leafWait}ms`,
              "--leaf-sway": `${sway}px`,
            } as CSSProperties}>
            <path d="M-6 0Q0 -4.5 6 0Q0 4.5 -6 0Z" />
            <path d="M-6 0L-9 1" fill="none" stroke={fill} strokeWidth="1.2" strokeLinecap="round" />
          </g>
        </g>
      </g>;
    })}
  </g>;
}

function ForestFireflyGathering({ color, seed, night }: { color: string; seed: number; night: boolean }) {
  const [pass, setPass] = useState(0);
  const route = seed + 90 + pass * 100;
  const cx = 540 + hash01(route) * 140;
  const cy = 445 + hash01(route + 1) * 45;
  const wait = night
    ? (pass === 0 ? 35_000 + hash01(route + 2) * 30_000 : 100_000 + hash01(route + 2) * 80_000)
    : (pass === 0 ? 25_000 + hash01(route + 2) * 20_000 : 75_000 + hash01(route + 2) * 65_000);

  return <g key={pass} className="forest-gathering" transform={`translate(${Math.round(cx)} ${Math.round(cy)})`} fill={color}>
    {Array.from({ length: 7 }, (_, i) => {
      const side = i % 2 === 0 ? -1 : 1;
      const fromX = Math.round(side * (90 + hash01(route + 10 + i) * 65));
      const fromY = Math.round((hash01(route + 20 + i) - .5) * 70);
      const toX = Math.round((hash01(route + 30 + i) - .5) * 58);
      const toY = Math.round((hash01(route + 40 + i) - .5) * 36);
      const exitX = Math.round(-side * (85 + hash01(route + 50 + i) * 65));
      const exitY = Math.round((hash01(route + 60 + i) - .5) * 70);
      const flyWait = Math.round(wait + i * 260);
      return <g key={i} className="forest-gather-fly"
        style={{
          "--gather-wait": `${flyWait}ms`,
          "--gather-from-x": `${fromX}px`,
          "--gather-from-y": `${fromY}px`,
          "--gather-to-x": `${toX}px`,
          "--gather-to-y": `${toY}px`,
          "--gather-exit-x": `${exitX}px`,
          "--gather-exit-y": `${exitY}px`,
        } as CSSProperties}
        onAnimationEnd={i === 6 ? e => {
          if (e.animationName === "forest-gather") setPass(p => p + 1);
        } : undefined}>
        <Glow x={0} y={0} radius={16} color={color} />
        <circle r={2 + hash01(route + 70 + i)} />
      </g>;
    })}
  </g>;
}

function ForestScene({ palette: p, phase, lit, now }: SceneCtx) {
  const [seed] = useState(() => now.getTime() % 86_400_000);
  const haze = useId();
  return <g data-detail="pine-forest">
    <defs>
      <linearGradient id={haze} x2="0" y2="1">
        <stop stopColor={p.snowFar} stopOpacity="0" />
        <stop offset="1" stopColor={p.snowFar} stopOpacity=".56" />
      </linearGradient>
    </defs>
    <path fill={p.far} d="M0 304Q240 287 450 392Q558 407 737 355T1200 362V675H0Z" />
    <Grove x={0} y={419} width={1200} height={34} fill={p.mid} />
    <path fill={p.mid} d="M0 419H1200V675H0Z" />
    <path fill={`url(#${haze})`} d="M0 342H1200V467H0Z" />
    <Grove x={0} y={451} width={562} height={95} fill={p.near} />
    <Grove x={682} y={451} width={518} height={123} fill={p.near} />
    <path fill={p.near} d="M0 447H537L633 465 686 448H1200V675H0Z" />
    <path fill={p.far} d="M0 523Q437 409 1200 507V675H0Z" />
    <path fill={p.water} d="M423 470C870 473 1036 505 739 528S573 634 765 675H331Q209 537 689 517T423 470Z" />
    <path fill={p.skyBottom} opacity=".58" d="M562 480L750 484 659 488ZM773 506L847 501 832 506ZM447 553L616 541 529 552Z" />
    <path fill={p.mid} d="M0 471Q398 465 639 503L428 515 199 578H0Z" />
    <path fill={p.near} d="M0 490Q422 505 511 675H0ZM1200 451Q888 486 647 675H1200Z" />
    <path fill={p.fore} d="M0 527Q242 553 367 601L487 675H0ZM1200 513L946 558 842 598 717 675H1200Z" />
    <ForestPines fill={p.fore} seed={seed} night={phase === "night"} />
    {phase !== "night" && <ForestLeaves key={phase} dusk={phase === "dusk"} fill={lit ? p.pale : mix(p.accent, p.fore, 55)} seed={seed} />}
    <path fill={p.near} d="M372 519l-11 -12 14 5 4 -20 3 19 10 -7 -6 13ZM700 543l-15 -17 14 7 2 -12 4 10 12 -7 -8 17Z" />
    <g transform="translate(551 456)" fill={p.fore}>
      <path d="M-53 -2Q-57 -23 -36 -21Q-12 -17 10 -19Q23 -17 28 -36L38 -57 49 -53 43 -20Q43 -6 28 4L26 47H20L16 7Q-4 11 -24 4L-42 25 -47 47H-53L-49 17Z" />
      <path d="M-43 -3L-25 15 -22 46H-16L-17 16 -24 -5ZM11 -2L34 23 41 47H47L41 18 31 -5ZM-50 -9L-66 -22Q-64 -5 -50 -3ZM35 -49L29 -68 44 -58 57 -58 71 -46 66 -41 44 -44Z" />
      <path stroke={p.fore} strokeWidth="3" strokeLinecap="round" fill="none" d="M46 -56Q22 -67 18 -91M26 -72L11 -80M36 -62L33 -83M51 -57Q65 -74 60 -90M59 -72L72 -82M55 -65L49 -80" />
      <path opacity=".4" d="M-100 48L47 45 23 51Z" />
      <path fill={p.snowNear} opacity=".55" d="M-51 -12Q-44 -20 -34 -17L-46 -4Z M40 -15Q30 -23 43 -42Z" />
      <circle cx="52" cy="-52" r="1.6" fill={p.snowDot} />
    </g>
    {lit ? <g data-fireflies="">
      {FOREST_FIREFLIES.map(([x, y], i) =>
        <g key={x} transform={`translate(${x} ${y})`} fill={p.glow} opacity={0.58 + hash01(i) * 0.42}>
          <g className="forest-firefly" style={{
            "--firefly-duration": `${(5.4 + hash01(i + 11) * 4.2).toFixed(2)}s`,
            animationDelay: `${-(hash01(i + 23) * 8).toFixed(2)}s`,
            "--firefly-x": `${Math.round((hash01(i + 31) < .5 ? -1 : 1) * (8 + hash01(i + 41) * 8))}px`,
            "--firefly-y": `${Math.round((hash01(i + 53) < .5 ? -1 : 1) * (6 + hash01(i + 61) * 7))}px`,
          } as CSSProperties}>
            <Glow x={0} y={0} radius={17} color={p.glow} />
            <circle r={2 + hash01(i)} />
          </g>
        </g>)}
      <ForestFireflyGathering key={phase} color={p.glow} seed={seed} night={phase === "night"} />
    </g> : <g fill={p.glow}>
      <path fill={p.fore} d="M396 556l-8 -25 15 23 3 -32 3 31 6 -15 -2 21ZM754 562l-14 -21 19 14 5 -26 1 27 11 -15 -7 21Z" />
      <circle cx="388" cy="531" r="4" /><circle cx="406" cy="522" r="5" /><circle cx="415" cy="538" r="3" />
      <circle cx="740" cy="541" r="4" /><circle cx="764" cy="529" r="5" /><circle cx="776" cy="541" r="3" />
    </g>}
  </g>;
}

function LakeScene({ palette: p, phase, lit, now }: SceneCtx) {
  const [seed] = useState(() => now.getTime() % 86_400_000);
  const ridge = "M0 402L134 316 210 351 282 330 439 384 583 319 615 324 708 287 834 344 889 336 1068 391 1200 348V417H0Z";
  return <g data-detail="lake-canoe">
    {phase !== "night" && <SkyFlock key={phase} dusk={lit} fill={lit ? p.pale : mix(p.fore, "var(--text)", 48)} seed={seed} />}
    <path fill={p.far} d={ridge} />
    <path fill={p.snowNear} d="M552 333L583 319 615 324 708 287 784 322 706 303 679 323 668 316 620 341 586 328Z" />
    <path fill={p.water} d="M0 417H1200V675H0Z" />
    <path fill={p.far} d={ridge} transform="translate(0 834) scale(1 -1)" opacity=".58" />
    <path fill={p.near} opacity=".3" d="M0 529Q462 495 1200 551V675H0Z" />
    <Grove x={-15} y={409} width={375} height={70} fill={p.mid} />
    <Grove x={812} y={408} width={396} height={57} fill={p.mid} />
    <path fill={p.mid} d="M0 402L327 403 523 422H0ZM745 418L866 396 1200 384V423Z" />
    <path fill={p.near} d="M0 378Q184 390 372 437L461 445H0ZM996 439L1200 389V442Z" />
    <path fill={p.mid} opacity=".6" d="M0 445H449L352 455 382 460 0 508ZM982 442H1200V477Z" />
    <Ripples palette={p} y={418} depth={223} shimmer />
    {phase === "night"
      ? <SkyMeteor fill={p.star} seed={seed} reflect />
      : <LakeFish seed={seed + 60} fill={p.fore} glint={p.snowDot} />}
    <path fill={p.fore} d="M0 494L355 506V517L0 520ZM172 497V552H184V497ZM324 495V543H334V495Z" />
    <path fill={p.pale} d="M0 489L357 504V508H0Z" />
    <path stroke={p.fore} strokeWidth="6" d="M177 483v28M326 486v25" />
    <path stroke={p.near} strokeWidth="2" fill="none" d="M177 488Q246 511 326 491" />
    <path stroke={p.snowFar} strokeWidth="2" opacity=".6" d="M149 553h51M301 544h48M313 549h22" />
    <path fill={p.near} opacity=".55" d="M0 567L333 543 270 557 294 561 0 600Z" />
    <g className="lake-canoe">
      <path fill={p.near} opacity=".55" d="M558 550L797 536 716 555 749 561 597 555Z" />
      <g fill={p.fore}>
        <path d="M579 505Q671 535 789 498L768 529Q696 551 613 536Z" />
        <path d="M649 521Q648 491 663 483L677 485 693 525Z" />
        <circle cx="669" cy="473" r="11" />
        <path fill={lit ? p.far : p.glow} d="M654 471Q661 467 663 460H676L679 468 691 470Z" />
        <path fill={p.accent} d="M654 496Q658 481 672 485L668 515 652 513Z" />
        <path d="M671 496L690 506 712 488" stroke={p.fore} strokeWidth="8" strokeLinecap="round" fill="none" />
        <path d="M678 487L702 497 716 495 720 501 701 505 674 495Z" />
        <path d="M587 511Q680 538 780 506L771 519Q689 545 606 528Z" fill={p.accent} />
        <g className="lake-paddle">
          <path d="M704 477L749 551" stroke={p.fore} strokeWidth="4" strokeLinecap="round" />
          <path d="M731 529Q737 517 755 553L744 558Z" />
        </g>
      </g>
      <path fill={p.snowFar} opacity=".8" d="M515 547L675 540 593 548ZM700 555L837 550 780 557ZM630 570L755 566 701 571Z" />
      <g transform="translate(720 556)">
        <g className="lake-wake"><ellipse rx="26" ry="3.5" stroke={p.snowDot} fill="none" /></g>
      </g>
    </g>
    <path fill={p.fore} d="M410 559Q434 545 451 556Q458 558 462 545Q464 535 472 539L486 544 473 546Q470 565 447 566Q420 567 410 559Z" />
    <path fill={lit ? p.far : p.glow} d="M473 539l15 5 -15 2Z" />
    <path fill={p.pale} d="M369 570L448 566 457 570Z" />
    {[300, 343, 380].map((x,i) => <g key={x} transform={`translate(${x} ${572 + (i % 2) * 7})`}>
      <path d="M-15 -6Q-5 -10 4 -6A6 6 0 1 1 10 -7Q8 1 -3 0Q-12 0 -15 -6Z" fill={p.fore} />
      <path fill={lit ? p.far : p.glow} d="M13 -12l7 3 -7 1Z" />
      <path fill={p.snowFar} d="M-26 3L5 1 12 3Z" />
    </g>)}
    <path fill={p.fore} d="M0 549Q196 572 426 675H0ZM1200 535Q1089 546 846 675H1200Z" />
    {[90,138,188,953,989,1061,1120].map((x,i) => <path key={x} fill={p.fore}
      transform={`translate(${x} ${640 - hash01(i)*40})`} d="M0 18Q-9 -73 -46 -92Q-26 -89 -5 -47V-99Q-13 -133 -1 -137Q7 -133 -1 -98L-1 -21Q12 -86 37 -88Q12 -46 10 18Z" />)}
    {phase !== "night" && <Birds palette={p} points={[[303, 220, 0.8], [264, 208, 0.65], [218, 229, 0.5]]} />}
  </g>;
}

function PrairieScene({ palette: p, lit }: SceneCtx) {
  return <g data-detail="prairie-barn">
    <path fill={p.far} opacity=".56" d="M0 392Q280 412 417 435T889 414Q1004 393 1200 385V480H0Z" />
    <path fill={p.mid} opacity=".55" d="M0 441Q241 390 507 454Q827 449 1200 414V482H0Z" />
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
    <path d="M442 675C486 598 408 555 361 526H396Q579 583 574 675Z" style={{ fill: p.pale }} />
    <g fill="none" strokeWidth="3" strokeLinecap="round" opacity="0.45" style={{ stroke: p.fore }}>
      <path d="M478 675Q488 596 406 550" />
      <path d="M540 675Q537 598 437 554" />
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
    <path fill={p.near} opacity=".55" d="M312 528L474 514 387 533 250 536ZM812 544H876L784 553 750 553Z" />
    <g className="landscape-upright">
      <g style={{ stroke: p.fore }} strokeWidth="6" strokeLinecap="round" fill="none">
        <path d="M812 544 L838 396 M876 544 L850 396 M822 496 L866 496 M830 458 L858 458" />
      </g>
      <rect x="839" y="386" width="10" height="16" style={{ fill: p.fore }} />
      <circle cx="844" cy="374" r="36" fill="none" strokeWidth="5" style={{ stroke: p.fore }} />
      {Array.from({ length: 12 }, (_, i) => <path key={i} transform={`rotate(${i * 30} 844 374)`}
        d="M843 373L836 341 845 340 846 372Z" fill={p.fore} />)}
      <circle cx="844" cy="374" r="7" style={{ fill: p.fore }} />
      <path d="M878 373 H926" fill="none" strokeWidth="5" strokeLinecap="round" style={{ stroke: p.fore }} />
      <polygon points="882,364 926,350 926,390 882,382" style={{ fill: p.accent }} />
    </g>
    {[[553, 540, 1], [702, 514, 0.72]].map(([x, y, s]) =>
      <g key={x} transform={`translate(${x} ${y}) scale(${s})`}>
        <ellipse cx="-12" cy="16" rx="35" ry="5" fill={p.near} opacity=".6" />
        <path d="M-16 -19H11C36 -19 36 19 11 19H-16C-41 19 -41 -19 -16 -19Z" fill={p.near} />
        <circle cx="10" r="19" fill={lit ? p.far : p.glow} />
        <path d="M-5 -12H-28M-9 -5H-32M-9 4H-31M-7 12H-28" stroke={p.mid} strokeWidth="2" />
        <path d="M12 1a4 4 0 1 0 -5 4A8 8 0 1 0 18 -6A13 13 0 1 0 6 13" fill="none" stroke={p.near} strokeWidth="2" />
      </g>)}
    <g fill="none" strokeWidth="6" strokeLinecap="round" style={{ stroke: p.fore }}>
      <path d="M604 566 Q800 548 996 566" />
      <path d="M604 588 Q800 572 996 588" />
    </g>
    <path fill={p.fore} d="M939 545l-8 -12 -10 -4 9 -2Q931 513 943 522L949 531 965 535 950 536 957 541 942 538 944 546Z" />
    {[640, 740, 840, 940].map((x) => <rect key={x} x={x} y={548 - Math.abs(x - 800) / 22} width="10" height="52" style={{ fill: p.fore }} />)}
    <g strokeWidth="3" strokeLinecap="round" opacity="0.7" style={{ stroke: p.fore }}>
      {[250, 700, 950].map((x) => <path key={x} d={`M${x} 614 q-3 -14 -10 -20 M${x + 8} 616 q0 -15 4 -22 M${x + 16} 614 q4 -13 10 -18`} fill="none" />)}
    </g>
    <g strokeWidth="4" strokeLinecap="round" style={{ stroke: p.pale }}>
      {[90, 140, 1080, 1130].map((x) => <path key={x} d={`M${x} 675 Q${x + 4} 642 ${x - 2} 620 M${x + 22} 675 Q${x + 26} 648 ${x + 20} 628`} fill="none" />)}
    </g>
    <Birds palette={p} points={[[240, 203, 0.8], [287, 184, 0.65]]} />
  </g>;
}

function CanyonScene({ palette: p, lit }: SceneCtx) {
  return <g data-detail="canyon-river">
    <path fill={p.far} opacity=".63" d="M0 297L168 320 247 316 259 361 421 390 489 427 630 442 789 368 916 341 939 301 1048 286 1200 324V576H0Z" />
    <path fill={p.mid} opacity=".43" d="M0 343L344 387 357 416 543 447 555 470 724 419 842 394 880 351 1200 340V550H0Z" />
    <path d="M0 675V316L173 364 244 370 254 398 348 430 412 675Z" style={{ fill: p.far }} />
    <path d="M1200 675V345L1040 374 1011 405 852 430 788 675Z" style={{ fill: p.far }} />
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
    <path d="M529 474C753 482 485 491 631 518S464 574 588 675H752C483 563 838 559 660 512S756 483 529 474Z" style={{ fill: p.water }} />
    <path fill={p.pale} d="M638 523L693 531 680 533ZM603 573L657 565 652 569ZM572 611L616 614 605 618Z" />
    <path d="M0 675V506L215 538 359 545 381 573 490 598 508 675Z" style={{ fill: p.near }} />
    <path d="M1200 675V510L956 521 884 551 803 546 765 607 697 625 742 675Z" style={{ fill: p.near }} />
    <path d="M0 675 V624 Q90 606 180 630 L214 675 Z" style={{ fill: p.fore }} />
    <path d="M1200 675 V624 Q1110 606 1020 630 L986 675 Z" style={{ fill: p.fore }} />
    <g fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.5" style={{ stroke: p.pale }}>
      <path d="M30 642 Q100 626 170 640" />
      <path d="M1170 642 Q1100 626 1030 640" />
    </g>
    {/* A small steam train follows the crown of the viaduct. */}
    <g fill={p.fore} transform="translate(0 -8)">
      <path d="M476 443V406H564V438H577V394H617V409H669Q684 409 684 429L701 445H476Z" />
      {[491, 550, 595, 626, 657].map(x => <circle key={x} cx={x} cy="445" r="8" />)}
      <path fill={p.accent} d="M470 402H569V408H470ZM571 390H623V396H571ZM478 428H562V435H478ZM578 426H679V435H578Z" />
      <path d="M641 410V397L636 387H660L655 397V410Z" />
      <path fill={lit ? p.glow : p.snowNear} d="M484 412h13v11h-13ZM504 412h13v11h-13ZM524 412h13v11h-13ZM544 412h13v11h-13ZM586 400h20v17h-20Z" />
      <path fill={p.snowDot} opacity=".62" d="M648 383Q647 369 620 368T574 356Q542 362 508 343C543 355 557 330 600 350Q647 350 648 383Z" />
      {lit && <Glow x={681} y={420} radius={24} color={p.glow} />}
      <circle cx="681" cy="420" r="4" fill={p.glow} />
    </g>
    <g>
      {[321, 360, 460, 560, 660, 760, 840, 875].map((x) => <rect key={x} x={x} y={436 + ((x - 600) / 70) ** 2} width="8" height="26" style={{ fill: p.fore }} />)}
      <rect x="427" y="450" width="6" height="10" style={{ fill: p.fore }} />
      <rect x="586" y="446" width="6" height="10" style={{ fill: p.fore }} />
      <rect x="745" y="450" width="6" height="10" style={{ fill: p.fore }} />
      <path d="M296 466 Q600 434 904 466 L904 484 Q600 454 296 484 Z" style={{ fill: p.fore }} />
      <path d="M322 454 Q600 420 878 454" fill="none" strokeWidth="6" strokeLinecap="round" style={{ stroke: p.fore }} />
      <rect x="330" y="462" width="26" height="102" style={{ fill: p.fore }} />
      <rect x="587" y="462" width="26" height="70" style={{ fill: p.fore }} />
      <rect x="822" y="462" width="26" height="102" style={{ fill: p.fore }} />
      <path fill={p.near} d="M560 540L580 523 620 523 640 541Z" />
      <path d="M356 492 Q471 426 586 492" fill="none" strokeWidth="12" style={{ stroke: p.fore }} />
      <path d="M614 492 Q729 426 844 492" fill="none" strokeWidth="12" style={{ stroke: p.fore }} />
      <path d="M349 481V552M606 478V521M841 486V551" fill="none" strokeWidth="4" opacity=".55" stroke={p.mid} />
      {lit ? <g style={{ fill: p.glow }}>
        <circle cx="430" cy="448" r="6" />
        <circle cx="589" cy="444" r="6" />
        <circle cx="748" cy="448" r="6" />
      </g> : null}
    </g>
    <path fill={p.near} d="M292 566l34 -14h36l25 19ZM797 567l15 -15h43l37 19Z" />
    <Pine x={140} y={392} s={1} fill={p.fore} />
    <Pine x={215} y={424} s={0.8} fill={p.fore} />
    <Pine x={1060} y={392} s={1.05} fill={p.fore} />
    <Pine x={985} y={424} s={0.8} fill={p.fore} />
    <Birds palette={p} points={[[280, 224, 1], [324, 206, 0.8], [213, 207, 0.6]]} />
  </g>;
}

const VILLAGE_CABINS = [
  { x: 563, y: 473, w: 88, smokeDuration: 6.6, smokeOffset: 1.2 },
  { x: 695, y: 447, w: 104, smokeDuration: 7.9, smokeOffset: 4.1 },
  { x: 814, y: 489, w: 112, smokeDuration: 7.2, smokeOffset: 2.7 },
] as const;

const VILLAGE_WINDOWS = VILLAGE_CABINS.flatMap((cabin, cabinIndex) => [0, 1].map(side => ({
  id: cabinIndex * 2 + side,
  x: cabin.x + (side === 0 ? 13 : cabin.w - 33),
  y: cabin.y + 18,
  glowRadius: cabin.w * 0.56,
})));

const VILLAGE_SNOW_LAYERS = [
  { duration: 22, delay: -4, sway: 12, minR: 1.5, maxR: 2.2 },
  { duration: 17.5, delay: -7.4, sway: -16, minR: 1.9, maxR: 2.7 },
  { duration: 14, delay: -9.2, sway: 20, minR: 2.3, maxR: 3.2 },
  { duration: 11.5, delay: -10.1, sway: -24, minR: 2.7, maxR: 3.7 },
] as const;

function VillageWindowLights({ palette: p, night, seed }: { palette: Palette; night: boolean; seed: number }) {
  const anchors = new Set(night ? [1, 2, 4] : [1, 4]);
  const candidates = night ? [0, 3, 5] : [0, 2, 3, 5];
  const [event, setEvent] = useState(() => ({
    pass: 0,
    slot: Math.floor(hash01(seed + 80) * candidates.length),
  }));
  const route = seed + 80 + event.pass * 100;
  const wait = night
    ? (event.pass === 0 ? 5000 + hash01(route + 1) * 5000 : 14_000 + hash01(route + 1) * 14_000)
    : (event.pass === 0 ? 3000 + hash01(route + 1) * 3000 : 8000 + hash01(route + 1) * 10_000);
  const activeId = candidates[event.slot];

  return <g>
    {VILLAGE_WINDOWS.map(win => {
      if (anchors.has(win.id)) {
        return <g key={win.id} className="village-window-steady">
          <Glow x={win.x + 9} y={win.y + 10} radius={win.glowRadius} color={p.glow} />
          <rect x={win.x} y={win.y} width="18" height="20" style={{ fill: p.glow }} />
        </g>;
      }
      if (win.id === activeId) {
        return <g key={`${win.id}:${event.pass}`}
          className="village-window-lit village-window-glow"
          data-window={win.id}
          style={{ "--lamp-wait": `${Math.round(wait)}ms` } as CSSProperties}
          onAnimationEnd={e => {
            if (e.animationName !== "village-lamp") return;
            setEvent(({ pass, slot }) => {
              const nextPass = pass + 1;
              const step = 1 + Math.floor(hash01(seed + 80 + nextPass * 100) * (candidates.length - 1));
              return { pass: nextPass, slot: (slot + step) % candidates.length };
            });
          }}>
          <Glow x={win.x + 9} y={win.y + 10} radius={win.glowRadius} color={p.glow} />
          <rect x={win.x} y={win.y} width="18" height="20" style={{ fill: p.glow }} />
        </g>;
      }
      return <g key={win.id} className="village-window-lit" data-window={win.id}>
        <Glow x={win.x + 9} y={win.y + 10} radius={win.glowRadius} color={p.glow} />
        <rect x={win.x} y={win.y} width="18" height="20" style={{ fill: p.glow }} />
      </g>;
    })}
  </g>;
}

function SnowVillageScene({ palette: p, phase, lit, now }: SceneCtx) {
  const [seed] = useState(() => now.getTime() % 86_400_000);
  return <g data-detail="snowy-village">
    {phase === "night" && <SkyMeteor fill={p.star} seed={seed} />}
    <path fill={p.far} d="M0 340L212 392 354 330 490 385 636 404 862 344 951 375 1100 323 1200 355V540H0Z" />
    <path fill={p.snowNear} d="M0 340L212 392 354 330 490 385 544 407 350 350 289 394 296 378 202 412Z M710 384L862 344 951 375 1100 323 1200 355 1093 340 964 397 853 365Z" />
    <Grove x={0} y={465} width={1200} height={76} fill={p.mid} />
    <path fill={p.mid} d="M0 462H1200V530H0Z" />
    <path d="M0 512 Q320 424 640 466 Q940 500 1200 492 V675 H0 Z" style={{ fill: p.snowFar }} />
    <path d="M0 500 Q320 440 640 474" fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.6" style={{ stroke: p.snowNear }} />
    {[61, 118, 342, 1030, 1090, 1150].map((x, i) => <Pine key={x} x={x} y={480 + (i % 2) * 10} s={0.55 + (i % 3) * 0.08} fill={p.fore} />)}
    <path d="M0 675 V576 Q380 516 760 560 Q1000 584 1200 590 V675 Z" style={{ fill: p.snowNear }} />
    <g strokeWidth="3" strokeLinecap="round" opacity="0.55" style={{ stroke: p.snowFore }}>
      <path d="M60 586 Q240 552 420 566 M760 600 Q940 622 1140 612" fill="none" />
    </g>
    <path d="M0 675 V640 Q440 602 880 634 Q1060 646 1200 652 V675 Z" style={{ fill: p.snowFore }} />
    <path d="M520 675 C580 636 660 622 732 604 C782 592 822 567 868 551" fill="none" strokeWidth="20" strokeLinecap="round" opacity="0.9" style={{ stroke: p.snowFar }} />
    <g fill="none" strokeWidth="3" opacity="0.35" style={{ stroke: p.fore }}>
      <ellipse cx="600" cy="640" rx="9" ry="4" transform="rotate(-18 600 640)" />
      <ellipse cx="654" cy="622" rx="9" ry="4" transform="rotate(-14 654 622)" />
      <ellipse cx="716" cy="608" rx="9" ry="4" transform="rotate(-12 716 608)" />
    </g>
    <path d="M475 567Q437 573 409 593M482 570Q433 582 419 597" stroke={p.snowFore} strokeWidth="3" fill="none" />
    <g transform="translate(476 552) rotate(-6)">
      <path fill="none" stroke={p.fore} strokeWidth="3" d="M0 17H61Q74 16 69 8M10 17V5M51 17V5M69 9Q89 -9 97 19" />
      <path fill={p.accent} d="M-3 0H61V7H-3Z" />
    </g>
    {VILLAGE_CABINS.map(({ x, y, w, smokeDuration, smokeOffset }) => <g key={x}>
      <ellipse cx={x + w / 2} cy={y + w * 0.58 + 4} rx={w * 0.56} ry="8" opacity="0.8" style={{ fill: p.snowNear }} />
      <rect x={x} y={y} width={w} height={w * 0.58} style={{ fill: p.fore }} />
      <rect x={x + w - 14} y={y} width="14" height={w * 0.58} opacity="0.85" style={{ fill: mix(p.fore, "black", 78) }} />
      <path d={`M${x + 30} ${y + 8} V${y + w * 0.58} M${x + w - 30} ${y + 8} V${y + w * 0.58}`} fill="none" strokeWidth="3" opacity="0.2" style={{ stroke: p.snowFar }} />
      <path d={`M${x - 14} ${y + 6} L${x + w / 2} ${y - 44} L${x + w + 14} ${y + 6} L${x + w - 6} ${y + 6} Q${x + w / 2} ${y - 14} ${x + 6} ${y + 6} Z`} style={{ fill: p.snowFar }} />
      <path d={`M${x - 14} ${y + 6} L${x + w / 2} ${y - 44} L${x + w + 14} ${y + 6}`} fill="none" strokeWidth="3" strokeLinecap="round" opacity="0.7" style={{ stroke: p.snowNear }} />
      {[0.28, 0.5, 0.72].map((f) => <path key={f} d={`M${x + w * f - 3} ${y - 5} h6 l-3 18 Z`} opacity="0.9" style={{ fill: p.snowNear }} />)}
      <rect x={x + w - 34} y={y - 36} width="13" height="30" style={{ fill: p.fore }} />
      <g className="village-smoke-static" style={{ fill: p.snowFar }}>
        <circle cx={x + w - 28} cy={y - 48} r="7" opacity="0.6" />
        <circle cx={x + w - 20} cy={y - 62} r="10" opacity="0.45" />
        <circle cx={x + w - 10} cy={y - 78} r="13" opacity="0.32" />
      </g>
      <g className="village-smoke-plume" transform={`translate(${x + w - 28} ${y - 40})`} opacity=".58" style={{ fill: p.snowFar }}>
        {[0, 1, 2].map(puff => (
          <g key={puff} className="village-smoke" style={{
            "--smoke-duration": `${smokeDuration}s`,
            animationDelay: `${-(smokeOffset + (puff * smokeDuration) / 3)}s`,
          } as CSSProperties}>
            <circle r="6" />
          </g>
        ))}
      </g>
      <rect x={x + 13} y={y + 18} width="18" height="20" style={{ fill: lit ? mix(p.fore, p.snowFar, 72) : p.snowFar }} />
      <rect x={x + w - 33} y={y + 18} width="18" height="20" style={{ fill: lit ? mix(p.fore, p.snowFar, 72) : p.snowFar }} />
      <rect x={x + w / 2 - 10} y={y + 26} width="20" height={w * 0.58 - 26} style={{ fill: p.snowFar }} />
      <circle cx={x + w / 2 + 5} cy={y + w * 0.58 - 14} r="2.5" style={{ fill: p.fore }} />
    </g>)}
    {lit && <VillageWindowLights key={phase} palette={p} night={phase === "night"} seed={seed} />}
    <g fill="none" strokeWidth="3" style={{ stroke: p.fore }}>
      {VILLAGE_CABINS.map(({ x, y, w }) => (
        <path key={x} d={`M${x + 22} ${y + 18}v20m-9 -10h18 M${x + w - 24} ${y + 18}v20m-9 -10h18`} />
      ))}
    </g>
    <g style={{ stroke: p.fore }} strokeWidth="6" strokeLinecap="round" fill="none">
      <path d="M250 590 V500 M250 540 L214 508 M250 526 L288 496 M252 512 L228 484 M252 510 L282 480 M250 552 L222 532 M250 548 L280 528" />
      <path d="M430 606 V524 M430 562 L402 536 M430 550 L462 524 M430 574 L408 556 M430 570 L456 552" />
    </g>
    <g fill="none" strokeWidth="2.5" strokeLinecap="round" opacity="0.7" style={{ stroke: p.snowFar }}>
      <path d="M254 536 L222 510 M254 522 L284 498 M255 508 L234 486" />
      <path d="M433 558 L408 538 M433 546 L458 526" />
    </g>
    <ellipse cx="178" cy="578" rx="43" ry="5" fill={p.snowFore} />
    <g transform="translate(76 131) scale(.68)">
      <g className="landscape-upright">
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
    </g>
    <g transform="translate(-67 -22)">
      <path d="M994 591Q1060 588 1160 552" fill="none" strokeWidth="4" opacity="0.6" style={{ stroke: p.fore }} />
      <path d="M1008 582L1076 575Q1081 574 1083 569M1012 588L1074 583Q1082 581 1085 576" fill="none" strokeWidth="4" strokeLinecap="round" style={{ stroke: p.fore }} />
      <path fill={p.accent} d="M1058 543L1022 549 1030 541 1010 539 1058 537Z" />
      <circle cx="1058" cy="534" r="8" style={{ fill: p.fore }} />
      <path d="M1058 542 L1044 570 M1058 546 L1076 560 M1058 550 L1042 564 M1044 570 L1032 578 M1044 570 L1058 578" fill="none" strokeWidth="5" strokeLinecap="round" style={{ stroke: p.fore }} />
    </g>
    <Pine x={64} y={613} s={1.5} fill={p.fore} />
    <Pine x={1136} y={612} s={1.3} fill={p.fore} />
    <g className="inbox-landscape-snow" style={{ fill: p.snowDot }}>
      {VILLAGE_SNOW_LAYERS.map((layer, layerIndex) => (
        <g key={layerIndex} className="village-snow" style={{
          "--snow-duration": `${layer.duration}s`,
          "--snow-sway": `${layer.sway}px`,
          animationDelay: `${layer.delay}s`,
        } as CSSProperties}>
          {Array.from({ length: 42 }, (_, i) => i)
            .filter(i => i % VILLAGE_SNOW_LAYERS.length === layerIndex)
            .map(i => (
              <circle
                key={`snow:${i}`}
                cx={hash01(i * 3 + 5) * WIDTH}
                cy={hash01(i * 3 + 6) * 430 + 20}
                r={layer.minR + hash01(i * 3 + 7) * (layer.maxR - layer.minR)}
                opacity={0.35 + hash01(i + 40) * 0.55}
              />
            ))}
        </g>
      ))}
    </g>
  </g>;
}

function VineyardScene({ palette: p, lit }: SceneCtx) {
  return <g data-detail="vineyard-hills">
    {!lit && <g data-balloon="" transform="translate(304 278)">
      <g className="landscape-upright">
        <path fill={p.accent} d="M-10 34C-19 18 -38 6 -38 -16C-38 -66 38 -66 38 -16C38 6 19 18 10 34Z" />
        <path fill={p.glow} d="M-6 34C-11 11 -36 -27 0 -53C36 -27 11 11 6 34Z" />
        <path fill={p.near} d="M-13 30H13L10 36H-10ZM-9 44H9L7 56H-7Z" />
        <path stroke={p.near} strokeWidth="2" d="M-9 35L-6 45M9 35L6 45" />
      </g>
    </g>}
    <path fill={p.far} opacity=".6" d="M0 383Q163 324 392 391T802 411Q1082 313 1200 356V490H0Z" />
    <path fill={p.mid} opacity=".5" d="M0 365Q181 379 412 432Q713 338 933 396L1200 441V490H0Z" />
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
    {[0, 1].map(row => <g key={row} transform={`translate(${row * 12} ${row * 33})`}>
      {[201, 256, 311, 413, 468, 523, 578, 633].map(x =>
        <g key={x} transform={`translate(${x} ${536 - x * .15 + x * x * .000185})`}>
          <path d="M0 -16V7" stroke={p.fore} strokeWidth="3" />
          <path d="M-24 -7Q-26 -16 -15 -14Q-10 -23 0 -15Q10 -21 13 -14Q25 -16 23 -7L2 -3Z" fill={p.near} />
          <path d="M-14 -8h7l-3 9ZM9 -8h7l-4 10Z" fill={p.fore} />
        </g>)}
    </g>)}
    <g fill="none" stroke={p.near} opacity=".7" strokeLinecap="round">
      {[0, 1, 2, 3, 4, 5].map(i => <path key={i} strokeWidth={9+i}
        d={`M${716 + i * 34} 675Q${830 + 62*i} 586 ${1024 + 51*i} 535`} />)}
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
      <path d="M748 456L826 412 904 456Z" style={{ fill: p.accent }} />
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
    {lit && <g fill={p.glow}>
      <path fill="none" stroke={p.fore} strokeWidth="2" d="M740 495Q770 520 810 495" />
      {[750,765,780,795].map(x => <circle key={x} cx={x} cy={510 - (x-773)**2 / 100} r="3" />)}
    </g>}
    <Birds palette={p} points={[[188, 190, .8], [228, 176, .6]]} />
  </g>;
}

function WaterfallScene({ palette: p, phase }: SceneCtx) {
  const mist = useId();
  const chute = useId();
  return <g data-detail="waterfall">
    <defs>
      <radialGradient id={mist}>
        <stop stopColor={p.snowDot} stopOpacity=".87" />
        <stop offset="1" stopColor={p.snowDot} stopOpacity="0" />
      </radialGradient>
      <linearGradient id={chute} x2="0" y2="1">
        <stop stopColor={p.snowDot} />
        <stop offset=".55" stopColor={p.water} />
        <stop offset="1" stopColor={p.snowFar} />
      </linearGradient>
    </defs>
    <path fill={p.far} d="M0 278Q115 220 357 323T720 330Q1060 284 1200 300V675H0Z" />
    <Grove x={187} y={362} width={812} height={64} fill={p.mid} />
    <path fill={p.mid} d="M260 355L500 353 740 355 890 350V376H260Z" />
    <path fill={p.near} d="M0 316L340 356 442 336 518 357 740 357 827 312 1200 332V675H0Z" />
    <path fill={p.fore} d="M346 388L498 357 564 370 761 358 864 397 769 549 417 549Z" />
    <path fill={p.mid} d="M0 274L235 312 306 351 429 362 467 411 352 427 491 441 497 464 368 494 374 555H0ZM1200 316L884 305 830 339 733 352 709 405 824 397 753 449 727 530 1200 563Z" />
    <path fill={p.near} d="M0 366L302 402 467 411 352 427 452 438 335 454 416 501 222 564 0 544ZM1200 333L868 348 813 371 851 403 749 451 772 513 945 558 1200 570Z" />
    <path fill={p.water} d="M0 519Q602 489 1200 519V675H0Z" />
    <path fill={p.mid} opacity=".5" d="M0 532L427 536 213 560 550 630 1010 559 851 538 1200 516V675H0Z" />
    <path fill={`url(#${chute})`} d="M476 353Q540 360 657 352L727 356Q687 379 684 435T708 526H480Q519 436 517 393Q518 368 476 353Z" />
    <path fill={p.snowDot} opacity=".78" d="M477 353Q539 368 515 465Q551 372 520 363L568 365Q581 388 560 514L604 514Q581 470 603 365H644Q628 422 655 501Q643 371 679 360L717 356Q605 348 477 353Z" />
    <path fill={p.fore} d="M527 514Q562 484 551 409L558 431 552 477 565 494 561 514ZM621 510L632 479 636 442 645 496 665 510Z" />
    <path stroke={p.snowFar} strokeWidth="3" fill="none" d="M544 377Q549 409 530 478M576 375L572 422M613 398L613 483M670 378Q654 433 684 490M699 374L685 414" />
    <Ripples palette={p} y={523} depth={130} />
    <ellipse cx="594" cy="511" rx="248" ry="95" fill={`url(#${mist})`} />
    <g fill={p.snowDot}>
      {Array.from({ length: 32 }, (_, i) => {
        const t = hash01(i);
        return <circle key={i} cx={456 + i * 9} cy={503 - 49*t} r={1 + hash01(i+55)*3} opacity={.9 - .55*t} />;
      })}
    </g>
    <path fill={p.snowDot} opacity=".82" d="M395 531Q498 520 486 483Q508 501 532 492Q560 511 575 488Q617 506 652 483Q684 512 711 493Q705 515 792 525L640 536Z M482 549L705 539 603 551ZM557 570L650 561 697 566Z" />
    {phase === "day" && <g data-rainbow="true" fill="none" strokeWidth="6" opacity=".38">
      <path d="M369 516A143 121 0 0 1 655 516" stroke={p.accent} />
      <path d="M375 516A137 115 0 0 1 649 516" stroke={p.glow} />
      <path d="M381 516A131 109 0 0 1 643 516" stroke={p.mid} />
    </g>}
    {/* One salmon above the plunge pool, with its splash trailing behind. */}
    <g transform="translate(745 527) rotate(22)">
      <path fill={p.fore} d="M-34 3Q-20 -15 -3 -13L9 -20 8 -12Q23 -10 33 2L46 -2 40 8 42 18 30 6Q11 -2 -3 3Q-21 11 -34 3Z" />
      <path fill={p.accent} d="M-29 4Q4 -12 28 2Q9 -4 -13 6Z" />
      <circle cx="-23" cy="-1" r="2" fill={p.snowDot} />
    </g>
    <path stroke={p.snowDot} fill="none" strokeLinecap="round" strokeWidth="3" d="M763 555q19 -5 31 1M782 548l13 -10m-9 15 17 -3M639 588h74m-32 8h59" />
    <Pine x={273} y={364} s={1.9} fill={p.near} />
    <Pine x={332} y={367} s={1.15} fill={p.near} />
    <Pine x={853} y={377} s={1.68} fill={p.near} />
    <path fill={p.fore} d="M0 278L176 339 243 440 358 470 363 513 317 538 439 570 190 588 565 675H0ZM1200 270L1093 360 1041 367 996 459 866 470 805 539 964 568 821 603 666 675H1200Z" />
    <path fill={p.near} d="M0 357L243 440 358 470 204 469ZM805 539L866 470 996 459 948 486 878 493ZM918 580L1120 549 993 580Z" />
    <Pine x={127} y={421} s={3.5} fill={p.fore} />
    <Pine x={209} y={465} s={2.6} fill={p.fore} />
    <Pine x={1023} y={468} s={2.2} fill={p.fore} />
    <Pine x={1109} y={410} s={3.1} fill={p.fore} />
  </g>;
}

// The picker and device-local choices share this order. Append new scenes.
const SCENES: ReadonlyArray<[string, (ctx: SceneCtx) => ReactNode, string]> = [
  ["alpine", AlpineScene, "Alpine Peaks"],
  ["coast", LighthouseScene, "Lighthouse"],
  ["sandstone", DesertScene, "Desert Mesa"],
  ["spruce", ForestScene, "Pine Forest"],
  ["lake", LakeScene, "Lake & Canoe"],
  ["wheat", PrairieScene, "Prairie Barn"],
  ["canyon", CanyonScene, "Canyon River"],
  ["winter", SnowVillageScene, "Snowy Village"],
  ["vine", VineyardScene, "Vineyard Hills"],
  ["gorge", WaterfallScene, "Waterfall"],
];
export const INBOX_BACKDROP_SCENE_LABELS = SCENES.map(([, , label]) => label);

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
  const index = Number.isFinite(scene) ? ((Math.trunc(scene) % SCENES.length) + SCENES.length) % SCENES.length : 0;
  const [pigment, Scene] = SCENES[index];
  const twinkle = Scene === DesertScene || Scene === LighthouseScene || Scene === SnowVillageScene
    || Scene === ForestScene || Scene === LakeScene;
  const palette = paletteForPhase(phase, pigment);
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
        <stop offset="0.32" style={{ stopColor: palette.skyBottom }} />
        <stop offset="0.61" style={{ stopColor: palette.horizon }} />
      </linearGradient>
    </defs>
    <rect width={WIDTH} height={HEIGHT} style={{ fill: `url(#${skyId})` }} />
    {phase === "day" ? null : <StarLayer palette={palette} phase={phase} seed={index + 1} twinkle={twinkle} />}
    <CloudLayer palette={palette} phase={phase} seed={index + 3} />
    <Orb palette={palette} phase={phase} now={now} />
    <Scene palette={palette} phase={phase} lit={phase !== "day"} now={now} />
  </svg>;
}
