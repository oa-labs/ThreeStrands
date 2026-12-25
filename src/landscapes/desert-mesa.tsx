import { useState } from "react";
import { MesaBrush } from "../MesaBrush";
import { Birds, mix, SkyFlock, SkyMeteor, type LandscapeScene, type SceneCtx } from "./shared";

function DesertScene({ palette: p, phase, lit, now }: SceneCtx) {
  // Keep the visit seed stable when the clock updates the sky.
  const [seed] = useState(() => now.getTime() % 86_400_000);
  return <g data-detail="desert-mesa">
    {phase === "night"
      ? <SkyMeteor fill={p.star} seed={seed} />
      : <SkyFlock key={phase} dusk={phase === "dusk"} fill={lit ? p.pale : mix(p.fore, "var(--text)", 48)} seed={seed} />}
    <path fill={p.far} d="M0 395L109 372 165 413 420 437 561 397 582 359 698 354 711 390 781 414 896 390 1200 405V675H0Z" />
    <path fill={p.mid} opacity=".45" d="M561 397L582 359 632 357 624 394 598 416Z" />
    <path fill={p.snowNear} opacity=".28" d="M580 367L582 359 698 354 700 362Z" />
    <path fill={p.mid} d="M0 466L147 411 210 384 226 324 247 318 260 273 392 278 405 299 420 301 428 372 481 419 561 450 739 448 810 395 835 334 873 331 876 363 892 357 906 310 956 307 967 373 992 381 1022 416 1200 461V675H0Z" />
    <path fill={p.near} d="M0 466L210 384 226 324 247 318 260 273 331 276 319 315 343 325 328 378 307 389 297 416 199 445 335 458ZM288 319L273 380 273 332ZM349 391L374 309 377 365ZM711 467L810 395 835 334 854 332 845 406 883 398 906 310 929 309 930 341 914 371 908 428Z" />
    <path fill={p.snowNear} opacity=".35" d="M252 302L260 273 392 278 397 286 275 283ZM349 325L421 318 422 326ZM903 323L906 310 956 307 958 318ZM144 430L273 406 235 418Z" />
    <path fill={p.accent} d="M0 402Q269 484 622 459T1200 423V675H0Z" />
    <path fill={p.mid} d="M0 520Q272 436 637 491T1200 472V675H0Z" />
    <path fill={p.horizon} opacity=".78" d="M674 449C555 466 566 476 692 488C812 500 818 518 712 544Q524 590 554 675H358Q322 574 662 522C788 503 770 494 662 484C542 473 546 463 674 449Z" />
    <path fill={p.near} d="M0 494Q321 496 502 675H0ZM1200 485Q829 511 688 675H1200Z" />
    <path fill={p.fore} d="M0 548L124 524 338 576 495 675H0ZM1200 530L1045 560 985 594 837 620 780 675H1200Z" />
    {/* Low desert boulders along the foreground rim. */}
    <path fill={p.fore} d="M126 527Q146 507 174 514Q192 518 200 536Z M1044 562Q1062 542 1094 548Q1108 552 1116 566Z" />
    <path fill={p.near} opacity=".45" d="M142 515Q160 510 178 516L164 524Z M1060 550Q1078 544 1096 550L1082 558Z" />
    {[[283,546,1.25],[952,562,0.91],[1006,551,0.54],[406,488,0.35]].map(([x,y,s]) =>
      <g key={x} transform={`translate(${x} ${y}) scale(${s})`}>
        <ellipse cx="-14" cy="3" rx="28" ry="4.5" fill={p.near} opacity=".55" />
        <g stroke={p.fore} fill="none" strokeLinecap="round">
          <path d="M0 0V-118M0 -47Q-32 -45 -32 -66V-85M0 -72Q25 -71 25 -89V-99" strokeWidth="13" />
          <path d="M3 -114V-78M28 -97V-88" stroke={p.mid} strokeWidth="2" />
        </g>
      </g>)}
    {/* Distant creosote tufts and delicate blossoms on the two nearest saguaros. */}
    <g fill={p.near} opacity=".62">
      <ellipse cx="192" cy="472" rx="18" ry="3.5" />
      <path d="M184 472q4 -10 10 -12q2 6 8 12Z" />
      <ellipse cx="810" cy="456" rx="16" ry="3" />
      <path d="M803 456q4 -9 9 -10q2 5 7 10Z" />
      <ellipse cx="888" cy="510" rx="20" ry="3.5" />
      <path d="M879 510q4 -10 11 -11q3 5 8 11Z" />
    </g>
    {[[283, 396, 0.62], [243, 437, 0.56], [314, 419, 0.56], [952, 453, 0.5], [923, 483, 0.45]].map(([x, y, s]) =>
      <g key={x} transform={`translate(${x} ${y}) scale(${s})`}>
        <path d="M-9 2Q-11 -6 -4 -5Q0 -12 4 -5Q11 -6 9 2Q4 5 -9 2Z" fill={lit ? p.snowDot : p.pale} />
        <circle cy="-2" r="3.4" fill={p.glow} />
      </g>)}
    <MesaBrush fill={p.fore} seed={seed} night={phase === "night"} />
    <path fill={p.fore} opacity=".45" d="M348 566Q386 560 426 566Q386 574 348 566ZM748 580Q778 574 808 580Q778 586 748 580Z" />
    {phase !== "night" && <Birds palette={p} points={[[335, 204, 0.75], [302, 185, 0.5]]} />}
  </g>;
}

export const desertMesa: LandscapeScene = {
  id: "desert-mesa",
  label: "Desert Mesa",
  pigment: "sandstone",
  twinkle: true,
  flock: true,
  meteor: true,
  sceneSelectors: [".mesa-brush"],
  Component: DesertScene,
};
