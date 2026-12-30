import { useState, type CSSProperties } from "react";
import { hash01 } from "../landscapeRandom";
import { Birds, Fireflies, SkyFlock, SkyMeteor, Glow, mix, Pine, type LandscapeScene, type Palette, type SceneCtx } from "./shared";

// The first flight leaves from the still picture's placement with no wait, so
// reduced motion (which never advances the pass) keeps that exact spot and
// colours. Repeat flights stay in the left sky, clear of the centred recap:
// they vary direction, altitude, envelope colour and the quiet between passes.
function BalloonFlight({ palette: p, seed }: { palette: Palette; seed: number }) {
  const [pass, setPass] = useState(0);
  const route = seed + 130 + pass * 100;
  const first = pass === 0;
  const reverse = first || hash01(route) < .5;
  const travel = Math.round(200 + hash01(route + 3) * 50);
  const x = first ? 304 : Math.round(reverse ? 335 + hash01(route + 2) * 35 : 55 + hash01(route + 2) * 35);
  const y = first ? 278 : Math.round(185 + hash01(route + 1) * 80);
  const fills = [p.accent, p.near, p.fore, mix(p.accent, p.glow, 45)];
  const envelope = first ? fills[0] : fills[Math.min(fills.length - 1, Math.floor(hash01(route + 5) * fills.length))];
  const style = {
    "--balloon-wait": `${first ? 0 : Math.round(20_000 + hash01(route + 6) * 25_000)}ms`,
    "--balloon-drift": `${reverse ? -travel : travel}px`,
    "--balloon-rise": `${Math.round(hash01(route + 4) * 36 - 22)}px`,
  } as CSSProperties;
  return <g key={pass} data-balloon="" transform={`translate(${x} ${y})`}
    style={{ "--balloon-x": `${x}px`, "--balloon-y": `${y}px` } as CSSProperties}>
    <g className="vineyard-balloon" style={style}
      onAnimationEnd={event => {
        if (event.animationName === "vineyard-balloon-drift") setPass(pass + 1);
      }}>
      <g className="landscape-upright">
        <path fill={envelope} d="M-10 34C-19 18 -38 6 -38 -16C-38 -66 38 -66 38 -16C38 6 19 18 10 34Z" />
        <path fill={p.glow} d="M-6 34C-11 11 -36 -27 0 -53C36 -27 11 11 6 34Z" />
        <path fill={p.pale} opacity=".45" d="M-2 34C-4 10 -12 -27 0 -53C12 -27 4 10 2 34Z" />
        <path fill={p.near} d="M-13 30H13L10 36H-10ZM-9 44H9L7 56H-7Z" />
        <path stroke={p.pale} strokeWidth="1.5" opacity=".55" d="M-8 48H8" />
        <path stroke={p.near} strokeWidth="2" d="M-9 35L-6 45M9 35L6 45M0 35V44" />
      </g>
    </g>
  </g>;
}

function VineyardScene({ palette: p, phase, lit, now }: SceneCtx) {
  const [seed] = useState(() => now.getTime() % 86_400_000);
  const pathTone = mix(p.horizon, p.mid, 50);
  return <g data-detail="vineyard-hills">
    {!lit && <BalloonFlight palette={p} seed={seed} />}
    {phase === "night" && <SkyMeteor fill={p.star} seed={seed} />}
    <path fill={p.far} opacity=".6" d="M0 383Q163 324 392 391T802 411Q1082 313 1200 356V490H0Z" />
    <path fill={p.mid} opacity=".5" d="M0 365Q181 379 412 432Q713 338 933 396L1200 441V490H0Z" />
    <path d="M0 468 Q300 404 620 440 Q920 472 1200 456 V675 H0 Z" style={{ fill: p.far }} />
    <path d="M0 486 Q340 448 680 472 Q960 492 1200 484 V675 H0 Z" style={{ fill: mix(p.far, p.mid, 50) }} />
    <Pine x={140} y={454} s={0.72} fill={p.near} />
    <Pine x={205} y={460} s={0.52} fill={p.near} />
    <Pine x={1075} y={466} s={0.68} fill={p.near} />
    <path d="M0 675 V524 Q360 462 720 504 Q1000 532 1200 538 V675 Z" style={{ fill: p.mid }} />
    <g fill="none" strokeWidth="4.5" strokeLinecap="round" opacity="0.58" style={{ stroke: p.near }}>
      <path d="M0 548 Q360 492 720 530 Q1000 554 1200 560" />
      <path d="M0 578 Q360 524 720 560 Q1000 582 1200 588" />
    </g>
    {phase !== "night" && <SkyFlock key={phase} dusk={lit} seed={seed}
      fill={lit ? p.pale : mix(p.fore, "var(--text)", 48)} />}
    {/* Uninterrupted grapevine rows with trellis wire. */}
    {[0, 1].map(row => <g key={row} transform={`translate(${row * 12} ${row * 33})`}>
      <path d="M180 510 Q416 490 650 516" fill="none" stroke={p.fore} strokeWidth="1.2" opacity=".4" />
      {[201, 256, 311, 362, 413, 468, 523, 578, 633].map(x =>
        <g key={x} transform={`translate(${x} ${536 - x * .15 + x * x * .000185})`}>
          <path d="M0 -16V7" stroke={p.fore} strokeWidth="3" />
          <g className="vine-leaves" style={{ animationDelay: `${-12 + x / 200 + row * .6}s` }}>
            <path d="M-24 -7Q-26 -16 -15 -14Q-10 -23 0 -15Q10 -21 13 -14Q25 -16 23 -7L2 -3Z" fill={p.near} />
            <path d="M-14 -8h7l-3 9ZM9 -8h7l-4 10Z" fill={p.fore} />
          </g>
        </g>)}
    </g>)}
    <g fill="none" stroke={p.near} opacity=".62" strokeLinecap="round">
      {[0, 1, 2, 3, 4, 5].map(i => <path key={i} strokeWidth={8 + i}
        d={`M${716 + i * 34} 675Q${830 + 62 * i} 586 ${1024 + 51 * i} 535`} />)}
    </g>
    <path d="M0 675 V618 Q420 574 840 606 Q1040 624 1200 622 V675 Z" style={{ fill: p.near }} />
    <path d="M0 618 Q420 574 840 606 Q1040 624 1200 622" fill="none" strokeWidth="3.5" strokeLinecap="round" opacity="0.42" style={{ stroke: p.pale }} />
    <g fill="none" strokeWidth="4" strokeLinecap="round" opacity="0.48" style={{ stroke: p.fore }}>
      <path d="M60 644 Q420 610 840 632 Q1040 644 1200 642" />
    </g>
    <path d="M0 675 V652 Q600 632 1200 656 V675 Z" style={{ fill: p.fore }} />
    {/* Warm gravel villa driveway. */}
    <path d="M812 535 C730 575 645 618 596 675 L672 675 C725 610 795 582 838 535 Z" style={{ fill: pathTone }} />
    <g fill="none" strokeWidth="2.4" strokeLinecap="round" opacity="0.28" style={{ stroke: p.fore }}>
      <path d="M819 537 C740 580 668 626 618 675" />
      <path d="M833 537 C772 589 709 620 654 675" />
    </g>
    {/* Tuscan villa with paired shutters, arched entry, chimney, and warm glow. */}
    <g>
      <ellipse cx="823" cy="536" rx="89" ry="7" fill={p.fore} opacity=".22" />
      <rect x="862" y="416" width="12" height="26" style={{ fill: p.snowNear }} />
      <rect x="859" y="413" width="18" height="4" style={{ fill: p.accent }} />
      <rect x="760" y="452" width="132" height="84" style={{ fill: p.snowNear }} />
      <rect x="858" y="452" width="34" height="84" opacity="0.85" style={{ fill: mix(p.snowNear, "black", 84) }} />
      <rect x="760" y="456" width="132" height="5" opacity="0.22" style={{ fill: p.fore }} />
      <path d="M748 456L826 412 904 456Z" style={{ fill: p.accent }} />
      <path d="M802 425 L826 413 L850 425" fill="none" strokeWidth="3.5" strokeLinecap="round" style={{ stroke: p.pale }} />
      <path d="M772 444 L790 434 M862 434 L880 444 M782 452 L798 443 M854 443 L870 452" fill="none" strokeWidth="2.8" opacity="0.35" style={{ stroke: p.pale }} />
      <path d="M812 536V499Q825 485 838 499V536Z" style={{ fill: p.fore }} />
      {[776, 858].map((x, i) => <g key={x}>
        <rect x={x} y="474" width="18" height="20" fill={p.fore} />
        {lit && <g className="vine-window" style={{ animationDelay: `${i * 2.4}s` }}>
          <rect x={x} y="474" width="18" height="20" fill={p.glow} />
          <Glow x={x + 9} y={484} radius={26} color={p.glow} />
        </g>}
      </g>)}
      <path d="M785 474 V494 M776 484 H794 M867 474 V494 M858 484 H876" fill="none" strokeWidth="2.2" style={{ stroke: p.snowNear }} />
      {/* Paired shutters flanking both sides of each window. */}
      <rect x="770" y="472" width="5" height="24" style={{ fill: p.accent }} />
      <rect x="795" y="472" width="5" height="24" style={{ fill: p.accent }} />
      <rect x="852" y="472" width="5" height="24" style={{ fill: p.accent }} />
      <rect x="877" y="472" width="5" height="24" style={{ fill: p.accent }} />
      <path fill={p.near} d="M744 538Q743 525 755 527Q764 508 778 523Q786 519 791 529Q802 526 806 538Q775 543 744 538Z
        M846 538Q848 524 862 528Q866 515 877 520Q894 504 899 525Q910 524 914 538Q879 544 846 538Z" />
      <path fill={p.fore} opacity=".48" d="M751 539Q764 527 775 535Q789 530 801 539ZM853 539Q871 525 884 535Q899 528 908 539Z" />
    </g>
    {/* Tuscan cypress clusters framing the villa. */}
    <g style={{ fill: p.fore }}>
      {([[698, 542, 132, 13], [738, 546, 118, 11.5], [938, 548, 114, 11.5], [970, 554, 92, 10]] as const).map(([cx, baseY, h, hw]) =>
        <g key={cx}>
          <path d={`M${cx} ${baseY} C${cx - hw} ${baseY - h * 0.36} ${cx - hw * 0.85} ${baseY - h * 0.7} ${cx} ${baseY - h} C${cx + hw * 0.85} ${baseY - h * 0.7} ${cx + hw} ${baseY - h * 0.36} ${cx} ${baseY} Z`} />
          <rect x={cx - 3} y={baseY - 2} width="6" height="12" />
        </g>)}
    </g>
    <g fill="none" strokeWidth="2.5" strokeLinecap="round" opacity="0.32" style={{ stroke: p.pale }}>
      <path d="M692 520 C688 484 690 452 696 428" />
      <path d="M733 524 C730 492 732 462 736 442" />
      <path d="M933 526 C930 496 932 466 936 448" />
      <path d="M966 536 C963 512 965 488 968 474" />
    </g>
    {/* Gnarled Mediterranean olive tree on the left. */}
    <g>
      <path fill={p.fore} d="M115 604Q117 578 115 554L104 540 109 538 119 549 128 536 133 539 124 555Q125 580 127 604Z" />
      <path fill={p.near} d="M72 544Q66 520 88 512Q94 494 122 496Q148 494 156 514Q178 520 170 546Q164 564 142 560Q122 568 98 560Q76 562 72 544Z" />
      <path fill={p.mid} opacity=".4" d="M88 518Q108 502 136 508Q120 518 96 526Z M128 532Q148 520 162 532Q146 540 128 538Z" />
      <g opacity="0.52" style={{ fill: p.pale }}>
        <circle cx="102" cy="522" r="2.6" />
        <circle cx="132" cy="513" r="2.8" />
        <circle cx="144" cy="538" r="2.5" />
        <circle cx="112" cy="544" r="2.5" />
      </g>
    </g>
    {/* Festive warm string lights between the villa and flanking cypresses after dark. */}
    {lit && <g fill={p.glow}>
      <path fill="none" stroke={p.fore} strokeWidth="1.6" d="M738 480Q750 492 762 464M892 464Q915 492 938 482" />
      {([[744, 483], [752, 483], [759, 474], [902, 476], [914, 484], [927, 484]] as const).map(([cx, cy]) =>
        <g key={`${cx}:${cy}`}>
          <Glow x={cx} y={cy} radius={10} color={p.glow} />
          <circle cx={cx} cy={cy} r="2.4" />
        </g>)}
    </g>}
    {lit && <Fireflies className="vine-firefly" color={p.glow}
      points={[[198, 489], [270, 534], [374, 463], [435, 509], [548, 480], [602, 525]]} />}
    {phase !== "night" && <Birds palette={p} points={[[188, 190, .8], [228, 176, .6]]} />}
  </g>;
}

export const vineyardHills: LandscapeScene = {
  id: "vineyard-hills",
  label: "Vineyard Hills",
  pigment: "vine",
  meteor: true,
  flock: true,
  twinkle: true,
  sceneSelectors: [".vineyard-balloon", ".vine-leaves", ".vine-firefly", ".vine-window"],
  Component: VineyardScene,
};
