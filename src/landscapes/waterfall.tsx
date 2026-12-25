import { useId } from "react";
import { hash01 } from "../landscapeRandom";
import { Grove, Pine, Ripples, type LandscapeScene, type SceneCtx } from "./shared";

function WaterfallScene({ palette: p, phase }: SceneCtx) {
  const mist = useId();
  const chute = useId();
  const rainbowRed = useId();
  const rainbowGold = useId();
  const rainbowGreen = useId();
  const rainbowBlue = useId();
  return <g data-detail="waterfall">
    <defs>
      <radialGradient id={mist}>
        <stop stopColor={p.snowDot} stopOpacity=".86" />
        <stop offset="1" stopColor={p.snowDot} stopOpacity="0" />
      </radialGradient>
      <linearGradient id={chute} x2="0" y2="1">
        <stop stopColor={p.snowDot} />
        <stop offset=".52" stopColor={p.water} />
        <stop offset="1" stopColor={p.snowFar} />
      </linearGradient>
      {[
        [rainbowRed, p.accent],
        [rainbowGold, p.glow],
        [rainbowGreen, p.mid],
        [rainbowBlue, p.water],
      ].map(([id, color]) =>
        <linearGradient key={id} id={id} x1="0" y1="0" x2="1" y2="0">
          <stop offset="0" stopColor={color} stopOpacity="0" />
          <stop offset=".22" stopColor={color} stopOpacity="1" />
          <stop offset=".78" stopColor={color} stopOpacity="1" />
          <stop offset="1" stopColor={color} stopOpacity="0" />
        </linearGradient>)}
    </defs>
    <path fill={p.far} d="M0 278Q115 220 357 323T720 330Q1060 284 1200 300V675H0Z" />
    <Grove x={187} y={362} width={812} height={64} fill={p.mid} />
    <path fill={p.mid} d="M260 355L500 353 740 355 890 350V376H260Z" />
    <path fill={p.near} d="M0 316L340 356 442 336 518 357 740 357 827 312 1200 332V675H0Z" />
    <path fill={p.fore} d="M356 382L494 356 566 368 748 356 854 394 768 546 416 546Z" />
    {/* Layered stratified gorge cliffs framing the falls. */}
    <path fill={p.mid} d="M0 274L235 312 316 350 456 360 478 396 426 422 472 454 416 492 372 548H0ZM1200 316L884 305 828 338 726 354 714 396 764 422 722 458 742 526 1200 560Z" />
    <path fill={p.near} d="M0 366L288 398 448 412 396 442 436 468 366 504 224 562 0 544ZM1200 333L872 348 810 374 824 408 756 448 776 512 946 556 1200 568Z" />
    <path fill={p.water} d="M0 519Q602 496 1200 519V675H0Z" />
    <path fill={p.mid} opacity=".45" d="M0 534Q260 544 432 562Q586 588 762 562Q980 540 1200 520V675H0Z" />
    {/* Natural vertical cascade pouring over the mossy lip and fanning gently into the pool. */}
    <path fill={`url(#${chute})`} d="M498 354Q598 351 696 355Q706 426 718 526H474Q488 426 498 354Z" />
    <path fill={p.snowDot} opacity=".78" d="M498 354Q524 366 512 486Q538 380 532 356H572Q582 406 566 516H606Q590 452 606 356H646Q634 426 654 506Q648 378 672 356L696 355Q602 348 498 354Z" />
    {/* Mossy rocks along the crest and wet boulders splitting the lower falls. */}
    <path fill={p.fore} d="M484 357Q496 344 514 354L508 362H486ZM612 356Q624 346 640 356L635 361H614ZM684 358Q698 345 712 356L706 364H686Z" />
    <path fill={p.snowDot} opacity=".9" d="M608 358Q626 355 644 358Q626 365 608 358ZM496 359Q506 356 518 360L508 364Z M678 360Q688 356 700 360L690 364Z" />
    <path fill={p.fore} d="M524 516Q534 484 550 472Q564 482 566 516Z M624 514Q634 480 652 470Q666 484 668 514Z" />
    <path fill={p.snowDot} opacity=".82" d="M532 478Q548 468 560 480Q548 476 532 478ZM632 476Q648 466 662 478Q648 474 632 476Z" />
    <path stroke={p.snowFar} strokeWidth="2.8" strokeLinecap="round" fill="none" d="M526 376Q522 426 516 488M572 372L568 432M614 388L614 486M668 376Q674 434 684 494M692 374L700 442" />
    <Ripples palette={p} y={523} depth={130} />
    <ellipse cx="596" cy="512" rx="242" ry="92" fill={`url(#${mist})`} />
    <g fill={p.snowDot}>
      {Array.from({ length: 32 }, (_, i) => {
        const t = hash01(i);
        return <circle key={i} cx={456 + i * 9} cy={503 - 49 * t} r={1 + hash01(i + 55) * 2.8} opacity={.88 - .52 * t} />;
      })}
    </g>
    <path fill={p.snowDot} opacity=".84" d="M402 531Q498 520 486 486Q508 502 532 492Q560 510 575 488Q617 506 652 486Q684 510 711 493Q705 516 788 526L640 536Z M482 549L705 539 603 551ZM557 570L650 561 697 566Z" />
    {phase === "day" && <g data-rainbow="true" fill="none" strokeWidth="5.5" opacity=".42">
      <path d="M369 516A143 121 0 0 1 655 516" stroke={`url(#${rainbowRed})`} />
      <path d="M375 516A137 115 0 0 1 649 516" stroke={`url(#${rainbowGold})`} />
      <path d="M381 516A131 109 0 0 1 643 516" stroke={`url(#${rainbowGreen})`} />
      <path d="M387 516A125 103 0 0 1 637 516" stroke={`url(#${rainbowBlue})`} />
    </g>}
    {/* One salmon above the plunge pool, with droplets and splash ring trailing behind. */}
    <g transform="translate(745 527) rotate(22)">
      <path fill={p.fore} d="M-34 3Q-20 -15 -3 -13L9 -20 8 -12Q23 -10 33 2L46 -2 40 8 42 18 30 6Q11 -2 -3 3Q-21 11 -34 3Z" />
      <path fill={p.accent} d="M-29 4Q4 -12 28 2Q9 -4 -13 6Z" />
      <circle cx="-23" cy="-1" r="2" fill={p.snowDot} />
    </g>
    <ellipse cx="776" cy="558" rx="18" ry="3.5" fill="none" stroke={p.snowDot} strokeWidth="2" opacity=".78" />
    <path stroke={p.snowDot} fill="none" strokeLinecap="round" strokeWidth="2.4" d="M778 552l11 -11m-6 14 14 -4M639 588h74m-32 8h59" />
    <g fill={p.snowDot} opacity=".85">
      <circle cx="793" cy="536" r="1.8" /><circle cx="786" cy="542" r="1.4" /><circle cx="801" cy="547" r="1.5" />
    </g>
    <Pine x={273} y={364} s={1.9} fill={p.near} />
    <Pine x={332} y={367} s={1.15} fill={p.near} />
    <Pine x={853} y={377} s={1.68} fill={p.near} />
    {/* Natural rounded gorge banks and riverside boulders framing the plunge pool. */}
    <path fill={p.fore} d="M0 278L176 339 246 436Q312 456 352 478Q386 498 370 526Q338 548 286 558Q356 574 378 602Q448 626 536 675H0ZM1200 270L1093 360 1041 367 992 456Q916 466 866 484Q816 508 824 538Q862 556 908 566Q846 588 806 618Q756 644 696 675H1200Z" />
    <path fill={p.near} d="M0 357L246 436 352 478 210 472ZM824 538Q864 494 992 456L948 486 876 502ZM886 584Q982 560 1118 550L994 584Z" />
    {/* Smooth riverside boulders and wet highlights at the pool edge. */}
    <path fill={p.fore} d="M276 560Q296 544 328 548Q346 552 354 566H272ZM848 556Q868 540 898 546Q914 552 920 564H842Z" />
    <path fill={p.snowFar} opacity=".45" d="M294 561Q332 558 358 564Q328 565 294 561ZM814 554Q848 551 878 558Q846 559 814 554Z" />
    <Pine x={127} y={421} s={3.5} fill={p.fore} />
    <Pine x={209} y={465} s={2.6} fill={p.fore} />
    <Pine x={1023} y={468} s={2.2} fill={p.fore} />
    <Pine x={1109} y={410} s={3.1} fill={p.fore} />
  </g>;
}

export const waterfall: LandscapeScene = {
  id: "waterfall",
  label: "Waterfall",
  pigment: "gorge",
  Component: WaterfallScene,
};
