import { useState, type CSSProperties } from "react";
import { hash01 } from "../landscapeRandom";
import { Birds, Glow, mix, Pine, SkyFlock, type LandscapeScene, type Palette, type SceneCtx } from "./shared";

const PRAIRIE_TUFTS = [250, 700, 950] as const;

const PRAIRIE_WHEAT: ReadonlyArray<readonly [number, number, number, number]> = [
  [46, 616, -12, 1], [68, 604, 8, 1], [94, 622, -16, 1], [126, 610, 10, 1], [154, 628, -9, 1],
  [1046, 626, 10, -1], [1074, 608, -11, -1], [1104, 622, 14, -1], [1132, 606, -8, -1], [1156, 618, 12, -1],
];

function PrairieGrass({ palette: p, seed, night }: { palette: Palette; seed: number; night: boolean }) {
  const [gust, setGust] = useState(0);
  const route = seed + 60 + gust * 100;
  const lead = gust === 0
    ? 2000 + hash01(route) * 2500
    : night ? 28_000 + hash01(route) * 28_000 : 16_000 + hash01(route) * 18_000;
  const waveSpan = 1300 + hash01(route + 1) * 700;
  // Negative skew bends tips right (wind travels left-to-right).
  const dir = hash01(route + 2) < .5 ? -1 : 1;
  const baseLean = dir * (6 + hash01(route + 3) * 4);
  const firstWheat = PRAIRIE_WHEAT[0];
  const lastWheat = PRAIRIE_WHEAT[PRAIRIE_WHEAT.length - 1];
  const lastX = dir < 0 ? (lastWheat?.[0] ?? 1156) : (firstWheat?.[0] ?? 46);
  const timing = (x: number, i: number) => {
    const progress = dir < 0 ? (x - 46) / (1156 - 46) : (1156 - x) / (1156 - 46);
    const wait = Math.round(lead + progress * waveSpan);
    const lean = baseLean * (0.85 + hash01(route + 10 + i) * 0.35);
    return { "--grass-wait": `${wait}ms`, "--grass-lean": `${lean.toFixed(2)}deg` } as CSSProperties;
  };
  return <>
    <g strokeWidth="2.8" strokeLinecap="round" opacity="0.65" style={{ stroke: p.fore }}>
      {PRAIRIE_TUFTS.map((x, i) => (
        <g key={x} transform={`translate(${x + 8} 615)`}>
          <g key={`${night}:${gust}`} className="prairie-grass" style={timing(x, i)}>
            <path d="M-8 -1 q-3 -14 -10 -20 M0 1 q0 -15 4 -22 M8 -1 q4 -13 10 -18" fill="none" />
          </g>
        </g>
      ))}
    </g>
    {/* Foreground wheat stalks framing the bottom corners. */}
    <g fill="none" strokeLinecap="round">
      {PRAIRIE_WHEAT.map(([x, topY, stalkLean, side], i) => {
        const dy = topY - 675;
        const headX = stalkLean + (stalkLean < 0 ? -7 : 7);
        return <g key={x} transform={`translate(${x} 675)`}>
          <g key={`${night}:${gust}`} className="prairie-grass" style={timing(x, PRAIRIE_TUFTS.length + i)}
            onAnimationEnd={x === lastX ? e => {
              if (e.animationName === "prairie-gust") setGust(g => g + 1);
            } : undefined}>
            <path d={`M0 0 Q${stalkLean * 0.25} ${dy + 30} ${stalkLean} ${dy}`} stroke={p.fore} strokeWidth="2.2" />
            <path d={`M${stalkLean * 0.15} ${dy + 42} Q${side * 14} ${dy + 26} ${side * 20} ${dy + 18}`} stroke={p.fore} strokeWidth="1.6" opacity=".75" />
            <path d={`M${stalkLean} ${dy + 2} Q${(stalkLean + headX) / 2} ${dy - 7} ${headX} ${dy - 12} Q${(stalkLean + headX) / 2} ${dy + 1} ${stalkLean} ${dy + 2}Z`}
              fill={p.mid} stroke={p.mid} strokeWidth="1.5" opacity=".88" />
          </g>
        </g>;
      })}
    </g>
  </>;
}

function PrairieWeatherFront({ palette: p, seed }: { palette: Palette; seed: number }) {
  const [pass, setPass] = useState(0);
  const route = seed + 90 + pass * 100;
  const wait = pass === 0 ? 35_000 + hash01(route) * 30_000 : 110_000 + hash01(route) * 100_000;
  const rightSide = hash01(route + 1) < .5;
  const x = rightSide ? 870 + Math.round(hash01(route + 2) * 80) : 230 + Math.round(hash01(route + 2) * 80);
  const y = 316 + Math.round(hash01(route + 3) * 20);
  const driftDir = hash01(route + 4) < .5 ? -1 : 1;
  const drift = driftDir * (75 + Math.round(hash01(route + 5) * 30));
  const rainSlant = driftDir * 14;
  return <g key={pass} className="prairie-front-group vista-motion-only" transform={`translate(${x} ${y})`}>
    <g className="prairie-front"
      style={{
        "--front-wait": `${Math.round(wait)}ms`,
        "--front-drift": `${drift}px`,
        "--rain-slant": `${rainSlant}px`,
      } as CSSProperties}
      onAnimationEnd={e => {
        if (e.animationName === "prairie-front-pass") setPass(n => n + 1);
      }}>
      <g className="prairie-rain" fill="none" stroke={p.pale} strokeWidth="1.6" strokeLinecap="round">
        {[-66, -44, -22, 0, 22, 44, 66].map((rx, i) => (
          <path key={rx} d={`M${rx} ${8 + (i % 2) * 8} l${rainSlant} ${104 - (i % 2) * 8}`} />
        ))}
      </g>
      <g className="prairie-lightning">
        <Glow x={0} y={2} radius={54} color={p.glow} />
        <path d="M-4 6L4 24L-1 26L7 48" fill="none" stroke={p.orb} strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
      </g>
      <path fill={p.cloud} opacity=".45" d="M-96 8Q-86 -20 -52 -24C-34 -46 18 -48 42 -24Q78 -22 96 8Z" />
      <path fill={p.near} opacity=".78" d="M-108 10Q-84 -6 -48 -8Q-10 -22 36 -8Q78 -6 108 10Q0 16 -108 10Z" />
    </g>
  </g>;
}

function PrairieScene({ palette: p, phase, lit, now }: SceneCtx) {
  const [seed] = useState(() => now.getTime() % 86_400_000);
  const road = mix(p.horizon, p.mid, 52);
  const siloLight = mix(p.pale, p.far, 45);
  const siloShade = mix(p.far, p.near, 55);
  return <g data-detail="prairie-barn">
    <PrairieWeatherFront palette={p} seed={seed} />
    {phase !== "night" && <SkyFlock key={phase} dusk={phase === "dusk"} fill={lit ? p.pale : mix(p.fore, "var(--text)", 48)} seed={seed} />}
    <path fill={p.far} opacity=".56" d="M0 392Q280 412 417 435T889 414Q1004 393 1200 385V480H0Z" />
    <path fill={p.mid} opacity=".55" d="M0 441Q241 390 507 454Q827 449 1200 414V482H0Z" />
    <path d="M0 478 Q240 436 520 452 Q820 468 1200 448 V675 H0 Z" style={{ fill: p.far }} />
    <path d="M0 470 Q300 440 620 456" fill="none" strokeWidth="3.5" strokeLinecap="round" opacity="0.45" style={{ stroke: p.pale }} />
    {([[164, 462, 0.54], [218, 458, 0.72], [258, 464, 0.48], [1004, 460, 0.58], [1062, 456, 0.74]] as const).map(([x, y, s]) =>
      <Pine key={x} x={x} y={y} s={s} fill={p.near} />)}
    <path d="M0 675 V534 Q360 492 720 520 Q980 540 1200 532 V675 Z" style={{ fill: p.mid }} />
    <g fill="none" strokeWidth="3.5" strokeLinecap="round" opacity="0.4" style={{ stroke: p.near }}>
      <path d="M0 556 Q360 516 720 542 Q980 560 1200 554" />
      <path d="M0 586 Q360 548 720 572 Q980 588 1200 584" />
    </g>
    <path d="M40 514 Q180 490 320 500 M880 490 Q1020 476 1160 488" fill="none" strokeWidth="2.5" strokeLinecap="round" opacity="0.4" style={{ stroke: p.pale }} />
    <path d="M0 675 V608 Q420 570 840 598 Q1040 612 1200 606 V675 Z" style={{ fill: p.near }} />
    <path d="M0 632 Q420 596 840 622 Q1040 634 1200 630" fill="none" strokeWidth="3.5" strokeLinecap="round" opacity="0.5" style={{ stroke: p.fore }} />
    <path d="M0 675 V650 Q600 630 1200 654 V675 Z" style={{ fill: p.fore }} />
    <path d="M442 675C486 598 408 555 361 526H396Q579 583 574 675Z" style={{ fill: road }} />
    <g fill="none" strokeWidth="2.5" strokeLinecap="round" opacity="0.32" style={{ stroke: p.fore }}>
      <path d="M478 675Q488 596 406 550" />
      <path d="M540 675Q537 598 437 554" />
    </g>
    {/* Ground shadows for barn, silo, and windmill. */}
    <path fill={p.near} opacity=".5" d="M312 528L478 522 508 524 494 532 276 534ZM812 544H876L794 552 758 552Z" />
    <g>
      {/* Silo nestled beside the barn. */}
      <rect x="478" y="432" width="28" height="92" style={{ fill: siloLight }} />
      <rect x="495" y="432" width="11" height="92" opacity="0.7" style={{ fill: siloShade }} />
      <path d="M478 432 A14 14 0 0 1 506 432 Z" style={{ fill: p.fore }} />
      <path d="M492 418 V411" stroke={p.fore} strokeWidth="2.2" strokeLinecap="round" />
      <path d="M478 456 H506 M478 480 H506 M478 504 H506" fill="none" strokeWidth="2" opacity="0.45" style={{ stroke: p.near }} />
      {/* Classic gambrel red barn with consistent receding roof perspective. */}
      <path d="M312 528 V440 L342 414 H408 L438 440 V528 Z" style={{ fill: p.accent }} />
      <path d="M438 440 L478 446 V522 L438 528 Z" style={{ fill: mix(p.accent, "black", 68) }} />
      {/* Roof cupola and weathervane. */}
      <rect x="366" y="391" width="18" height="14" style={{ fill: p.accent }} />
      <path d="M362 392 L375 383 L388 392 Z" style={{ fill: p.fore }} />
      <path d="M375 383 V374 M369 377 H381" stroke={p.fore} strokeWidth="1.8" strokeLinecap="round" />
      {/* Gambrel front fascia and receding right roof slope. */}
      <path d="M300 446 L338 404 L412 404 L450 446 L437 451 L409 418 L341 418 L313 451 Z" style={{ fill: p.fore }} />
      <path d="M412 404 L462 412 L486 450 L450 446 Z" style={{ fill: mix(p.fore, "black", 72) }} />
      <path d="M342 405 H408" fill="none" strokeWidth="3.5" strokeLinecap="round" style={{ stroke: p.pale }} />
      {/* Main X-braced barn doors and windows. */}
      <rect x="352" y="470" width="56" height="58" style={{ fill: p.fore }} />
      <path d="M352 470 L408 528 M408 470 L352 528" fill="none" strokeWidth="4.5" style={{ stroke: p.pale }} />
      <rect x="364" y="436" width="28" height="24" style={{ fill: lit ? p.glow : p.pale }} />
      <rect x="326" y="478" width="16" height="20" style={{ fill: lit ? p.glow : p.pale }} />
      {lit && <>
        <Glow x={378} y={448} radius={26} color={p.glow} />
        <Glow x={334} y={488} radius={18} color={p.glow} />
      </>}
      <path d="M378 436 V460 M364 448 H392 M334 478 V498 M326 488 H342" fill="none" strokeWidth="2.5" style={{ stroke: p.fore }} />
    </g>
    <g className="landscape-upright">
      <g style={{ stroke: p.fore }} strokeWidth="6" strokeLinecap="round" fill="none">
        <path d="M812 544 L838 396 M876 544 L850 396 M822 496 L866 496 M830 458 L858 458" />
      </g>
      <rect x="839" y="386" width="10" height="16" style={{ fill: p.fore }} />
      <circle cx="844" cy="374" r="36" fill="none" strokeWidth="5" style={{ stroke: p.fore }} />
      <g transform="translate(844 374)">
        <g className="prairie-wheel" style={{ "--windmill-duration": phase === "night" ? "16s" : "11s" } as CSSProperties}>
          {Array.from({ length: 12 }, (_, i) => <path key={i} transform={`rotate(${i * 30})`}
            d="M-1 -1L-8 -33 1 -34 2 -2Z" fill={p.fore} />)}
        </g>
      </g>
      <circle cx="844" cy="374" r="7" style={{ fill: p.fore }} />
      <path d="M878 373 H924" fill="none" strokeWidth="5" strokeLinecap="round" style={{ stroke: p.fore }} />
      <polygon points="882,364 926,350 926,390 882,382" style={{ fill: p.accent }} />
    </g>
    {[[553, 540, 1], [702, 514, 0.72]].map(([x, y, s]) =>
      <g key={x} transform={`translate(${x} ${y}) scale(${s})`}>
        <ellipse cx="-12" cy="16" rx="35" ry="5" fill={p.near} opacity=".6" />
        <path d="M-16 -19H11C36 -19 36 19 11 19H-16C-41 19 -41 -19 -16 -19Z" fill={p.near} />
        <circle cx="10" r="19" fill={lit ? p.far : p.glow} />
        <path d="M-5 -12H-28M-9 -5H-32M-9 4H-31M-7 12H-28" stroke={p.mid} strokeWidth="2" />
        <path d="M12 1a4 4 0 1 0 -5 4A8 8 0 1 0 18 -6A13 13 0 1 0 6 13" fill="none" stroke={p.near} strokeWidth="1.8" opacity=".75" />
      </g>)}
    <g fill="none" strokeWidth="5.5" strokeLinecap="round" style={{ stroke: p.fore }}>
      <path d="M622 566 Q792 549 964 566" />
      <path d="M622 588 Q792 573 964 588" />
    </g>
    {/* Songbird perched on the right fence post. */}
    <path fill={p.fore} d="M944 544l-3 -7Q935 534 934 527Q933 520 940 520Q946 520 949 526L954 524L950 529Q955 533 963 534L950 538L947 544Z" />
    {[640, 740, 840, 940].map((x) => <rect key={x} x={x} y={548 - Math.abs(x - 800) / 22} width="10" height="52" style={{ fill: p.fore }} />)}
    <PrairieGrass palette={p} seed={seed} night={phase === "night"} />
    {phase !== "night" && <Birds palette={p} points={[[240, 203, 0.8], [287, 184, 0.65]]} />}
  </g>;
}

export const prairieBarn: LandscapeScene = {
  id: "prairie-barn",
  label: "Prairie Barn",
  pigment: "wheat",
  twinkle: true,
  flock: true,
  sceneSelectors: [".prairie-wheel", ".prairie-grass", ".prairie-front"],
  Component: PrairieScene,
};
