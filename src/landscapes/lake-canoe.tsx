import { useState } from "react";
import { LakeFish } from "../LakeFish";
import { Birds, Glow, Grove, mix, Ripples, SkyFlock, SkyMeteor, type LandscapeScene, type SceneCtx } from "./shared";

function LakeScene({ palette: p, phase, lit, now }: SceneCtx) {
  const [seed] = useState(() => now.getTime() % 86_400_000);
  const ridge = "M0 402L134 316 210 351 282 330 439 384 583 319 615 324 708 287 834 344 889 336 1068 391 1200 348V417H0Z";
  const snowCap = "M552 333L583 319 615 324 708 287 784 322 706 303 679 323 668 316 620 341 586 328Z";
  return <g data-detail="lake-canoe">
    {phase !== "night" && <SkyFlock key={phase} dusk={lit} fill={lit ? p.pale : mix(p.fore, "var(--text)", 48)} seed={seed} />}
    <path fill={p.far} d={ridge} />
    <path fill={p.snowNear} d={snowCap} />
    <path fill={p.water} d="M0 417H1200V675H0Z" />
    <path fill={p.far} d={ridge} transform="translate(0 834) scale(1 -1)" opacity=".5" />
    <path fill={p.snowNear} d={snowCap} transform="translate(0 834) scale(1 -1)" opacity=".22" />
    <path fill={p.near} opacity=".28" d="M0 529Q462 495 1200 551V675H0Z" />
    <Grove x={-15} y={409} width={375} height={70} fill={p.mid} />
    <Grove x={812} y={408} width={396} height={57} fill={p.mid} />
    <path fill={p.mid} d="M0 402L327 403 523 422H0ZM745 418L866 396 1200 384V423Z" />
    <path fill={p.near} d="M0 378Q184 390 372 437L461 445H0ZM996 439L1200 389V442Z" />
    <path fill={p.mid} opacity=".42" d="M0 445H448Q310 462 190 472Q95 479 0 488ZM992 442H1200V468Q1095 462 992 442Z" />
    <Ripples palette={p} y={418} depth={223} shimmer />
    {phase === "night"
      ? <SkyMeteor fill={p.star} seed={seed} reflect />
      : <LakeFish seed={seed + 60} fill={p.fore} glint={p.snowDot} />}
    {/* Dock reflections and subtle water rings around the pilings. */}
    <path fill={p.near} opacity=".35" d="M172 552h12v18h-12ZM324 543h10v16h-10ZM0 520L355 517 338 527 0 532Z" />
    <path fill={p.fore} d="M0 498L355 509V518L0 520ZM172 499V552H184V499ZM324 497V543H334V497Z" />
    <path fill={p.pale} d="M0 492L355 505V509L0 498Z" />
    <path stroke={p.near} strokeWidth="1.2" opacity=".45" d="M68 495v5M122 497v5M228 501v5M280 503v5" />
    <path stroke={p.fore} strokeWidth="6" strokeLinecap="round" d="M178 484v27M329 486v25" />
    <path stroke={p.near} strokeWidth="2" fill="none" d="M178 489Q250 510 329 491" />
    {/* Warm lantern on the dock piling after dark. */}
    <path fill={p.fore} d="M325 483h8l-1 -5h-6Z M326 478h6v-3h-6Z" />
    {lit && <>
      <Glow x={329} y={480} radius={26} color={p.glow} />
      <circle cx="329" cy="480" r="3" fill={p.glow} />
      <path stroke={p.glow} strokeWidth="2" strokeLinecap="round" opacity=".45" d="M320 554h18M323 561h12M326 568h6" />
    </>}
    <path stroke={p.snowFar} strokeWidth="1.8" strokeLinecap="round" opacity=".62" d="M156 553h44M164 558h28M306 544h44M314 549h28" />
    <g className="lake-canoe">
      <path fill={p.near} opacity=".4" d="M578 544Q680 554 786 538Q716 554 598 552Z" />
      <g fill={p.fore}>
        <path d="M579 505Q671 535 789 498L768 529Q696 551 613 536Z" />
        <path d="M649 521Q648 491 663 483L677 485 691 524Z" />
        <circle cx="669" cy="473" r="10.5" />
        <path fill={lit ? p.far : p.glow} d="M653 470Q661 466 663 459H676L679 467 690 469Q672 472 653 470Z" />
        <path fill={p.accent} d="M654 496Q658 482 672 485L668 515 652 513Z" />
        <path d="M671 491L693 488L707 485M672 500L695 504L717 501" stroke={p.fore} strokeWidth="6.5" strokeLinecap="round" strokeLinejoin="round" fill="none" />
        <path d="M587 511Q680 538 780 506L771 519Q689 545 606 528Z" fill={p.accent} />
        <g className="lake-paddle">
          <path d="M703 478L742 544" stroke={p.fore} strokeWidth="3.8" strokeLinecap="round" />
          <path d="M729 526Q737 520 747 545H737Q731 536 729 526Z" />
        </g>
      </g>
      <path fill={p.snowFar} opacity=".72" d="M524 544Q600 541 672 545Q598 547 524 544ZM712 553Q772 549 826 553Q772 556 712 553ZM628 564Q690 562 742 565Q688 567 628 564Z" />
      <g transform="translate(718 551)">
        <g className="lake-wake"><ellipse rx="26" ry="3.5" stroke={p.snowDot} fill="none" /></g>
      </g>
    </g>
    {/* Mother duck and three ducklings. */}
    <path fill={p.fore} d="M412 559Q432 547 450 556Q457 557 461 545Q464 536 472 540Q475 544 472 548Q469 564 446 565Q422 566 412 559Z" />
    <path fill={lit ? p.far : p.glow} d="M473 541l12 3.5 -12 2Z" />
    <path fill={p.pale} opacity=".68" d="M380 568Q420 565 462 568Q422 570 380 568Z" />
    {[300, 343, 380].map((x, i) => <g key={x} transform={`translate(${x} ${572 + (i % 2) * 5})`}>
      <path d="M-13 -4Q-4 -9 4 -5Q7 -12 12 -9Q15 -7 12 -3Q8 1 -2 1Q-11 1 -13 -4Z" fill={p.fore} />
      <path fill={lit ? p.far : p.glow} d="M13 -9l6 2 -6 1.5Z" />
      <path fill={p.snowFar} opacity=".65" d="M-21 3Q-5 1 11 3Q-5 4 -21 3Z" />
    </g>)}
    <path fill={p.fore} d="M0 549Q196 572 426 675H0ZM1200 535Q1089 546 846 675H1200Z" />
    {([[84, 622, 0.94, -4, 1], [134, 640, 1.06, 3, -1], [186, 616, 0.86, 5, 1], [952, 626, 0.9, -5, 1], [992, 646, 1.08, 2, -1], [1058, 618, 0.96, -3, 1], [1118, 636, 1.04, 4, -1]] as const).map(([x, y, s, rot, flip]) =>
      <path key={x} fill={p.fore}
        transform={`translate(${x} ${y}) rotate(${rot}) scale(${flip * s} ${s})`}
        d="M0 24Q-9 -70 -44 -90Q-24 -86 -5 -46V-98Q-11 -131 -1 -135Q7 -131 -1 -97L-1 -20Q12 -82 35 -85Q12 -45 9 24Z" />)}
    {/* Slender marsh reeds between the cattails. */}
    <path fill="none" stroke={p.fore} strokeWidth="2.8" strokeLinecap="round"
      d="M52 630Q44 576 34 548M160 642Q166 592 178 564M224 656Q238 614 252 590M922 652Q912 608 898 584M1026 638Q1032 586 1044 558M1156 626Q1164 574 1176 544" />
    {phase !== "night" && <Birds palette={p} points={[[303, 220, 0.8], [264, 208, 0.65], [218, 229, 0.5]]} />}
  </g>;
}

export const lakeCanoe: LandscapeScene = {
  id: "lake-canoe",
  label: "Lake & Canoe",
  pigment: "lake",
  twinkle: true,
  flock: true,
  meteor: true,
  sceneSelectors: [".lake-canoe", ".lake-glint", ".lake-fish"],
  Component: LakeScene,
};
