import { useState } from "react";
import { SkyFlock, SkyMeteor, Birds, Glow, Grove, Pine, type LandscapeScene, type SceneCtx } from "./shared";

function AlpineScene({ palette: p, phase, lit, now }: SceneCtx) {
  const [seed] = useState(() => now.getTime() % 86_400_000);
  return <g data-detail="alpine-peaks">
    {phase === "night" && <SkyMeteor fill={p.star} seed={seed} />}
    <path fill={p.far} d="M0 351L106 297 147 345 204 332 388 450 558 356 592 370 693 310 725 324 797 284 921 391 999 362 1098 301 1200 354V675H0Z" />
    <path fill={p.snowNear} d="M58 322L106 297 140 337 114 318 98 331 85 316ZM652 336L693 310 725 324 797 284 862 340 808 320 822 344 783 309 737 348 695 325ZM1042 336L1098 301 1154 331 1110 318 1094 334 1076 320Z" />
    <path fill={p.mid} d="M0 480L163 395 248 312 292 321 366 237 409 286 438 299 506 374 553 390 678 498V675H0Z" />
    <path fill={p.near} d="M0 480L163 395 248 312 214 395 286 342 330 325 366 237 378 315 349 371 362 394 265 502Z" />
    <path fill={p.snowDot} d="M209 350L248 312 292 321 366 237 409 286 438 299 506 374 435 328 448 358 385 302 401 349 367 323 331 353 318 347 263 385 300 336 251 327Z" />
    <path fill={p.snowFore} d="M366 237L367 323 331 353 318 347 263 385 300 336 251 327 209 350 248 312 292 321Z" />
    {[[366, 237, 1], [797, 284, .65]].map(([x, y, scale], i) =>
      <g key={x} transform={`translate(${x} ${y}) scale(${scale})`} fill={p.snowDot} className="vista-motion-only">
        {[0, 1].map(wisp => <g key={wisp} className="alpine-snow" style={{ animationDelay: `${i * 3 + wisp * .85 - 1}s` }}>
          <path d="M-5 6Q3 -4 10 -2Q16 -8 28 -5L43 -6Q23 -3 16 1Z" />
          <circle cx="32" cy="-10" r="1.6" /><circle cx="47" cy="-4" r="1" />
        </g>)}
      </g>)}
    <path fill={p.mid} d="M1200 326L1040 399 970 388 756 451 632 447 488 509H1200Z" />
    <Grove x={676} y={479} width={524} height={48} fill={p.near} />
    <path fill={p.near} d="M0 395Q84 406 213 455T525 490L625 514Q915 425 1200 425V675H0Z" />
    <path fill={p.water} d="M390 489H780L625 508 967 533 303 589 415 536 560 509Z" />
    <path fill={p.pale} opacity=".7" d="M426 491H713L535 496ZM470 531L720 524 637 533Z" />
    {lit && <path fill={p.glow} opacity=".34" d="M556 544h54l-20 4h-26ZM576 554h34l-14 3h-16Z" />}
    <path fill={p.mid} d="M0 488Q215 505 526 578Q757 495 1200 466V675H0Z" />
    <path fill={p.far} d="M814 531C806 552 695 552 752 570C798 584 624 606 544 675H426C528 594 756 586 710 572C672 560 776 544 803 531Z" />
    <path fill={p.fore} d="M0 536Q220 524 452 624Q494 644 482 675H0ZM1200 498Q935 552 622 634Q574 648 564 675H1200Z" />
    <Pine x={695} y={514} s={1.05} fill={p.fore} />
    <Pine x={726} y={507} s={0.72} fill={p.fore} />
    {/* Cabin ground shadow and cozy mountain lodge. */}
    <path fill={p.fore} opacity=".36" d="M744 531H915L896 544 720 541Z" />
    <path fill={p.fore} d="M757 531V477L805 436 856 481V531Z" />
    <path fill={p.near} d="M850 480H913V531H850Z" />
    <path fill={p.accent} d="M805 436H880L925 482H850Z" />
    <path fill="none" stroke={p.snowFar} strokeWidth="6" strokeLinecap="round" strokeLinejoin="round" d="M746 485L805 434 853 482H924" />
    <path fill={lit ? p.glow : p.snowDot} d="M770 489h14v20h-14Z M875 489h18v19h-18Z M800 464h10v11h-10Z" />
    <path fill={p.mid} d="M803 489h22v42h-22Z" />
    <circle cx="820" cy="511" r="1.8" fill={p.fore} />
    <path fill={p.fore} d="M858 451V416H876V451ZM854 416V410H880V416Z" />
    <path fill={p.snowFar} d="M853 410Q867 405 881 410Z" />
    <g className="vista-motion-only" transform="translate(867 406)" fill={p.snowDot} opacity=".55">
      {[0, 1, 2].map(i => <g key={i} className="alpine-smoke" style={{ animationDelay: `${-i * 7 / 3}s` }}><circle r="6" /></g>)}
    </g>
    <path className="vista-static-only" fill={p.snowDot} opacity=".5" d="M867 407C857 390 886 382 880 364C874 348 896 340 891 326C908 342 886 356 892 373C897 389 872 396 867 407Z" />
    {lit && <>
      <Glow x={884} y={498} radius={32} color={p.glow} />
      <Glow x={777} y={499} radius={24} color={p.glow} />
      <Glow x={805} y={469} radius={16} color={p.glow} />
    </>}
    <path stroke={p.fore} strokeWidth="2" d="M777 489v20m-7 -10h14M884 489v19m-9 -9h18" />
    {/* A pair of skis and poles leaning against the cabin. */}
    <path d="M745 532l12 -38q1 -4 5 -5M753 532l12 -38q1 -4 5 -5" strokeWidth="3.5" strokeLinecap="round" stroke={p.accent} fill="none" />
    <path d="M740 532l10 -33" strokeWidth="1.5" strokeLinecap="round" stroke={p.snowNear} fill="none" />
    {/* Snow-dusted boulders along the path. */}
    <path fill={p.fore} d="M645 604Q655 591 672 595Q681 598 684 607Z M395 588Q407 576 424 582Q432 586 435 594Z" />
    <path fill={p.snowNear} opacity=".7" d="M649 598Q660 590 674 596Q662 595 649 598Z M399 583Q410 576 424 582Q412 581 399 583Z" />
    <Pine x={164} y={559} s={2.8} fill={p.fore} />
    <Pine x={247} y={573} s={1.8} fill={p.fore} />
    <Pine x={998} y={562} s={2.4} fill={p.fore} />
    <Pine x={1084} y={534} s={3.4} fill={p.fore} />
    {phase !== "night" && <SkyFlock key={phase} kind="eagles" dusk={lit} seed={seed} fill={lit ? p.pale : p.fore} />}
    {phase !== "night" && <Birds palette={p} points={[[202, 206, 0.9], [247, 190, 0.7], [172, 183, 0.5]]} />}
  </g>;
}

export const alpinePeaks: LandscapeScene = {
  id: "alpine-peaks",
  label: "Alpine Peaks",
  pigment: "alpine",
  flock: true,
  meteor: true,
  twinkle: true,
  sceneSelectors: [".alpine-snow", ".alpine-smoke"],
  Component: AlpineScene,
};
