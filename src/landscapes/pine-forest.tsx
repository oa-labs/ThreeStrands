import { useId, useState, type CSSProperties } from "react";
import { hash01 } from "../landscapeRandom";
import { Glow, Grove, mix, PINE_PATH, type LandscapeScene, type SceneCtx } from "./shared";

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

  return <g key={pass} className="forest-leaves vista-motion-only" fill={fill}>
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

  return <g key={pass} className="forest-gathering vista-motion-only" transform={`translate(${Math.round(cx)} ${Math.round(cy)})`} fill={color}>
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
    <path fill={p.skyBottom} opacity=".58" d="M562 480L750 484 659 488ZM773 506L847 501 832 506ZM447 553L616 541 529 552ZM468 606L558 602 518 609ZM515 642L596 638 564 645Z" />
    <path fill={p.mid} d="M0 471Q398 465 639 503L428 515 199 578H0Z" />
    <path fill={p.near} d="M0 490Q422 505 511 675H0ZM1200 451Q888 486 647 675H1200Z" />
    {/* Mossy stones along the stream edge. */}
    <path fill={p.fore} d="M420 577Q430 568 444 573Q449 577 446 581H418ZM646 609Q659 598 676 605Q682 610 678 614H643Z" />
    <path fill={p.mid} opacity=".55" d="M424 574Q432 569 441 573Z M651 605Q661 600 672 605Z" />
    <path fill={p.fore} d="M0 527Q242 553 367 601L487 675H0ZM1200 513L946 558 842 598 717 675H1200Z" />
    {/* Forest undergrowth ferns softening the foreground treeline. */}
    <path fill={p.fore} d="M138 548q-14 -16 -32 -12q14 6 20 15ZM154 550q10 -18 28 -16q-12 8 -18 18ZM1032 544q-12 -18 -30 -16q14 8 20 18ZM1048 542q14 -16 32 -12q-14 6 -20 15Z" />
    <ForestPines fill={p.fore} seed={seed} night={phase === "night"} />
    {phase !== "night" && <ForestLeaves key={phase} dusk={phase === "dusk"} fill={lit ? p.pale : mix(p.accent, p.fore, 55)} seed={seed} />}
    <path fill={p.near} d="M372 519l-11 -12 14 5 4 -20 3 19 10 -7 -6 13ZM700 543l-15 -17 14 7 2 -12 4 10 12 -7 -8 17Z" />
    <g transform="translate(551 456)" fill={p.fore}>
      <ellipse cx="-4" cy="48" rx="56" ry="4" opacity=".32" />
      <path d="M-51 -2Q-55 -22 -35 -21Q-11 -17 10 -19Q23 -17 29 -36L39 -56 49 -52 43 -20Q42 -5 28 4L26 47H20L16 7Q-4 11 -24 4L-41 25 -46 47H-52L-48 17Z" />
      <path d="M-42 -3L-25 15 -22 47H-16L-17 16 -24 -5ZM11 -2L33 23 40 47H46L40 18 31 -5ZM-50 -10Q-60 -8 -57 1Q-51 0 -48 -5ZM38 -52L33 -67 45 -57 57 -57 69 -47 65 -42 46 -45Z" />
      <path stroke={p.fore} strokeWidth="2.6" strokeLinecap="round" fill="none" d="M46 -56Q26 -67 22 -88M29 -72L16 -79M38 -63L35 -82M51 -57Q64 -72 60 -88M59 -71L70 -80M55 -64L50 -78" />
      <path fill={p.snowNear} opacity=".55" d="M-49 -12Q-42 -20 -33 -17L-45 -5Z M40 -16Q31 -24 43 -42Z" />
      <circle cx="52" cy="-52" r="1.5" fill={p.snowDot} />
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
      <path fill={p.fore} d="M396 556l-8 -25 15 23 3 -32 3 31 6 -15 -2 21ZM754 562l-14 -21 19 14 5 -26 1 27 11 -15 -7 21ZM675 524l-5 -14 8 12 2 -17 2 16 5 -8 -3 11Z" />
      {[[388, 531, 4], [406, 522, 4.6], [415, 538, 3], [740, 541, 4], [764, 529, 4.6], [776, 541, 3], [670, 510, 2.6], [680, 507, 3]].map(([cx, cy, r]) =>
        <g key={`${cx}:${cy}`}>
          <circle cx={cx} cy={cy} r={r} />
          <circle cx={cx} cy={cy} r={r * 0.38} fill={p.accent} />
        </g>)}
    </g>}
  </g>;
}

export const pineForest: LandscapeScene = {
  id: "pine-forest",
  label: "Pine Forest",
  pigment: "spruce",
  twinkle: true,
  sceneSelectors: [".forest-pine", ".forest-leaves", ".forest-firefly", ".forest-gathering"],
  Component: ForestScene,
};
