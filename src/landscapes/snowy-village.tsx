import { useState, type CSSProperties } from "react";
import { hash01 } from "../landscapeRandom";
import { Glow, Grove, mix, Pine, SkyMeteor, WIDTH, type LandscapeScene, type Palette, type SceneCtx } from "./shared";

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
    {/* Soft alternating bootprints along the snow path. */}
    <g fill={p.snowFore} opacity="0.48">
      {[[588, 646, -24], [612, 636, -20], [642, 628, -16], [668, 619, -15], [698, 613, -14], [724, 604, -14], [756, 597, -18]].map(([cx, cy, rot]) =>
        <ellipse key={`${cx}:${cy}`} cx={cx} cy={cy} rx="5.2" ry="2.4" transform={`rotate(${rot} ${cx} ${cy})`} />)}
    </g>
    <path d="M475 567Q437 573 409 593M482 570Q433 582 419 597" stroke={p.snowFore} strokeWidth="2.5" opacity=".7" fill="none" />
    <g transform="translate(476 552) rotate(-6)">
      <path fill="none" stroke={p.fore} strokeWidth="3" strokeLinecap="round" d="M0 17H61Q74 16 69 8M10 17V5M51 17V5" />
      <path fill="none" stroke={p.fore} strokeWidth="1.8" strokeLinecap="round" d="M69 9Q82 5 94 17" />
      <path fill={p.accent} d="M-3 0H61V7H-3Z" />
    </g>
    {VILLAGE_CABINS.map(({ x, y, w, smokeDuration, smokeOffset }) => <g key={x}>
      <ellipse cx={x + w / 2} cy={y + w * 0.58 + 4} rx={w * 0.56} ry="8" opacity="0.8" style={{ fill: p.snowNear }} />
      <rect x={x} y={y} width={w} height={w * 0.58} style={{ fill: p.fore }} />
      <rect x={x + w - 14} y={y} width="14" height={w * 0.58} opacity="0.85" style={{ fill: mix(p.fore, "black", 78) }} />
      <path d={`M${x + 30} ${y + 8} V${y + w * 0.58} M${x + w - 30} ${y + 8} V${y + w * 0.58}`} fill="none" strokeWidth="3" opacity="0.2" style={{ stroke: p.snowFar }} />
      <path d={`M${x - 14} ${y + 6} L${x + w / 2} ${y - 44} L${x + w + 14} ${y + 6} L${x + w - 6} ${y + 6} Q${x + w / 2} ${y - 14} ${x + 6} ${y + 6} Z`} style={{ fill: p.snowFar }} />
      <path d={`M${x - 14} ${y + 6} L${x + w / 2} ${y - 44} L${x + w + 14} ${y + 6}`} fill="none" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round" opacity="0.7" style={{ stroke: p.snowNear }} />
      {([[0.18, 8], [0.32, 11], [0.5, 7], [0.68, 10], [0.82, 7]] as const).map(([f, len]) =>
        <path key={f} d={`M${x + w * f - 2} ${y - 2} h4 l-2 ${len} Z`} opacity="0.85" style={{ fill: p.snowNear }} />)}
      <rect x={x + w - 34} y={y - 36} width="13" height="30" style={{ fill: p.fore }} />
      <g className="village-smoke-static vista-static-only" style={{ fill: p.snowFar }}>
        <circle cx={x + w - 28} cy={y - 48} r="7" opacity="0.6" />
        <circle cx={x + w - 20} cy={y - 62} r="10" opacity="0.45" />
        <circle cx={x + w - 10} cy={y - 78} r="13" opacity="0.32" />
      </g>
      <g className="village-smoke-plume vista-motion-only" transform={`translate(${x + w - 28} ${y - 40})`} opacity=".58" style={{ fill: p.snowFar }}>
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
      <rect x={x + w / 2 - 10} y={y + 26} width="20" height={w * 0.58 - 26} style={{ fill: mix(p.accent, p.fore, 42) }} />
      <rect x={x + w / 2 - 12} y={y + w * 0.58 - 3} width="24" height="3" rx="1.5" style={{ fill: p.snowFar }} />
      <circle cx={x + w / 2 + 5} cy={y + w * 0.58 - 14} r="2.2" style={{ fill: p.glow }} />
    </g>)}
    {lit && <VillageWindowLights key={phase} palette={p} night={phase === "night"} seed={seed} />}
    <g fill="none" strokeWidth="3" style={{ stroke: p.fore }}>
      {VILLAGE_CABINS.map(({ x, y, w }) => (
        <path key={x} d={`M${x + 22} ${y + 18}v20m-9 -10h18 M${x + w - 24} ${y + 18}v20m-9 -10h18`} />
      ))}
    </g>
    {/* Tapered winter deciduous trees with snow-dusted boughs. */}
    <g>
      <ellipse cx="250" cy="591" rx="22" ry="4" fill={p.snowFore} opacity=".6" />
      <path fill={p.fore} d="M246 590Q248 552 248 518L222 498 225 495 248 510 249 484 252 484 253 508 278 492 281 496 253 516Q253 552 255 590Z" />
      <path fill="none" stroke={p.fore} strokeWidth="3.2" strokeLinecap="round"
        d="M249 544Q232 532 216 516M233 531Q226 518 220 508M251 536Q270 524 286 508M268 525Q275 512 282 503M250 506Q238 492 232 480M251 504Q263 490 272 478" />
      <path fill="none" stroke={p.snowFar} strokeWidth="2.4" strokeLinecap="round" opacity=".82"
        d="M220 515Q234 528 247 540M254 532Q270 520 284 506M225 494L246 507M255 505L278 491" />
      <ellipse cx="430" cy="607" rx="18" ry="3.5" fill={p.snowFore} opacity=".6" />
      <path fill={p.fore} d="M427 606Q428 574 429 546L408 530 411 527 429 539 430 518 432 518 433 538 452 524 455 527 433 544Q433 574 434 606Z" />
      <path fill="none" stroke={p.fore} strokeWidth="2.8" strokeLinecap="round"
        d="M430 568Q416 558 403 546M431 560Q446 550 458 538M430 536Q421 524 416 516M432 534Q442 522 448 514" />
      <path fill="none" stroke={p.snowFar} strokeWidth="2" strokeLinecap="round" opacity=".82"
        d="M406 544Q418 554 428 564M433 557Q445 548 456 537" />
    </g>
    <ellipse cx="178" cy="578" rx="43" ry="5" fill={p.snowFore} />
    <g transform="translate(76 131) scale(.68)">
      <g className="landscape-upright">
        {/* Softly shaded snowman with knit cap and twig arms. */}
        <circle cx="150" cy="622" r="36" strokeWidth="1.6" style={{ fill: p.snowFar, stroke: p.snowFore }} />
        <path d="M122 606A34 34 0 0 0 176 644A36 36 0 0 1 122 606Z" fill={p.snowNear} opacity=".75" />
        <circle cx="150" cy="578" r="26" strokeWidth="1.6" style={{ fill: p.snowFar, stroke: p.snowFore }} />
        <path d="M130 566A24 24 0 0 0 168 594A26 26 0 0 1 130 566Z" fill={p.snowNear} opacity=".75" />
        <circle cx="150" cy="544" r="17" strokeWidth="1.6" style={{ fill: p.snowFar, stroke: p.snowFore }} />
        {/* Cozy hat with ribbon band. */}
        <path fill={p.fore} d="M131 530H169V534H131ZM137 530L139 509H161L163 530Z" />
        <rect x="138" y="523" width="24" height="5" style={{ fill: p.accent }} />
        <circle cx="145" cy="541" r="2.4" style={{ fill: p.fore }} />
        <circle cx="155" cy="541" r="2.4" style={{ fill: p.fore }} />
        <polygon points="150,546 168,550 150,553" style={{ fill: p.accent }} />
        <circle cx="150" cy="574" r="2.8" style={{ fill: p.fore }} />
        <circle cx="150" cy="590" r="2.8" style={{ fill: p.fore }} />
        <rect x="134" y="558" width="32" height="10" rx="5" style={{ fill: p.accent }} />
        <path d="M164 562 L172 584 L162 586 L156 566 Z" style={{ fill: p.accent }} />
        <path d="M126 574 L104 556 M112 562 L106 549 M174 574 L196 558 M188 564 L195 552" fill="none" strokeWidth="3.2" strokeLinecap="round" style={{ stroke: p.fore }} />
      </g>
    </g>
    {/* Skier gliding down twin soft snow tracks. */}
    <g transform="translate(-67 -22)">
      <path d="M998 590Q1062 586 1158 552M1006 595Q1068 591 1164 557" fill="none" strokeWidth="2.4" opacity="0.52" style={{ stroke: p.snowFore }} />
      <path d="M1008 582L1076 575Q1082 574 1084 568M1012 588L1075 583Q1083 581 1086 575" fill="none" strokeWidth="3.6" strokeLinecap="round" style={{ stroke: p.fore }} />
      <path fill={p.accent} d="M1054 544L1022 550 1030 542 1012 541 1054 538Z" />
      {/* Ski poles angled behind. */}
      <path d="M1066 556L1028 572M1054 554L1022 570" fill="none" strokeWidth="1.6" strokeLinecap="round" style={{ stroke: p.fore }} />
      {/* Filled winter skier silhouette with beanie. */}
      <circle cx="1059" cy="534" r="7.5" style={{ fill: p.fore }} />
      <path fill={p.accent} d="M1052 531Q1059 523 1067 531Z" />
      <circle cx="1058" cy="524.5" r="2.6" strokeWidth="1" style={{ fill: p.snowFar, stroke: p.snowFore }} />
      <path fill={p.fore} d="M1053 541L1064 544L1055 566L1042 563Z" />
      <path d="M1060 546L1071 556L1064 558M1048 564L1035 578M1053 564L1058 579" fill="none" strokeWidth="5.2" strokeLinecap="round" strokeLinejoin="round" style={{ stroke: p.fore }} />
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

export const snowyVillage: LandscapeScene = {
  id: "snowy-village",
  label: "Snowy Village",
  pigment: "winter",
  twinkle: true,
  meteor: true,
  sceneSelectors: [".village-snow", ".village-smoke", ".village-window-lit", ".village-window-steady"],
  Component: SnowVillageScene,
};
