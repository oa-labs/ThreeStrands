import { useId } from "react";
import { Birds, Glow, mix, Pine, type LandscapeScene, type SceneCtx } from "./shared";

function CanyonScene({ palette: p, phase, lit }: SceneCtx) {
  const headlight = useId();
  return <g data-detail="canyon-river">
    <defs>
      <linearGradient id={headlight}>
        <stop stopColor={p.glow} stopOpacity=".65" />
        <stop offset="1" stopColor={p.glow} stopOpacity="0" />
      </linearGradient>
    </defs>
    <path fill={p.far} opacity=".63" d="M0 297L168 320 247 316 259 361 421 390 489 427 630 442 789 368 916 341 939 301 1048 286 1200 324V576H0Z" />
    <path fill={p.mid} opacity=".43" d="M0 343L344 387 357 416 543 447 555 470 724 419 842 394 880 351 1200 340V550H0Z" />
    {/* Asymmetric stratified canyon walls. */}
    <path d="M0 675V312L152 356 232 362 248 394 342 426 408 675Z" style={{ fill: p.far }} />
    <path d="M1200 675V336L1066 364 1020 398 872 426 792 675Z" style={{ fill: p.far }} />
    <path d="M336 675 V514 Q600 486 864 514 V675 Z" style={{ fill: p.far }} />
    <g fill="none" strokeWidth="3.5" strokeLinecap="round" opacity="0.34" style={{ stroke: p.pale }}>
      <path d="M388 556 Q600 532 812 556" />
      <path d="M430 600 Q600 578 770 600" />
    </g>
    <path d="M0 675 V418 L148 456 276 488 346 675 Z" style={{ fill: p.mid }} />
    <path d="M1200 675 V408 L1034 452 924 486 854 675 Z" style={{ fill: p.mid }} />
    {/* Sandstone strata ledges. */}
    <path fill={p.pale} opacity=".34" d="M0 364L142 398 296 442 292 448 136 406 0 374ZM1200 378L1044 412 898 446 904 452 1052 420 1200 388ZM0 456L136 488 262 518 258 525 128 496 0 466ZM1200 444L1068 478 938 512 942 519 1076 486 1200 454Z" />
    <g fill="none" strokeWidth="3.5" strokeLinecap="round" opacity="0.42" style={{ stroke: p.near }}>
      <path d="M18 488 Q148 524 294 562" />
      <path d="M44 544 Q166 580 310 618" />
      <path d="M1182 478 Q1054 516 906 556" />
      <path d="M1156 536 Q1034 574 888 612" />
    </g>
    {/* Winding canyon river with riffle highlights. */}
    <path d="M558 476C650 486 550 502 624 522C692 540 478 582 586 675H752C504 576 806 554 664 514C590 494 670 484 558 476Z" style={{ fill: p.water }} />
    <path fill={p.pale} opacity=".78" d="M636 525L688 532 674 535ZM604 574L658 567 650 571ZM574 613L624 615 612 619ZM622 648L672 645 660 650Z" />
    <path d="M0 675V504L212 536 356 544 382 574 488 598 510 675Z" style={{ fill: p.near }} />
    <path d="M1200 675V512L962 522 886 550 806 546 766 606 696 626 742 675Z" style={{ fill: p.near }} />
    {/* Angular red-rock foreground canyon rim ledges. */}
    <path d="M0 675V598L76 614 134 606 208 634 256 675Z" style={{ fill: p.fore }} />
    <path d="M1200 675V606L1104 618 1032 632 978 656 952 675Z" style={{ fill: p.fore }} />
    <path fill={p.near} opacity=".45" d="M16 616L76 614 134 606 168 622 108 622ZM1184 618L1104 618 1032 632 1072 638 1142 628Z" />
    {/* Rocky mid-river shoal and whitewater foam grounding the center pier. */}
    <path fill={p.near} d="M558 542L578 525 622 525 642 542 626 548 574 548Z" />
    <path fill={p.snowDot} opacity=".72" d="M552 544Q600 549 648 544Q600 553 552 544Z" />
    {/* Steam train resting cleanly on the viaduct deck. */}
    <g fill={p.fore} transform="translate(0 -6)">
      {lit && <path d="M684 416L776 404V436L684 424Z" fill={`url(#${headlight})`} />}
      <path d="M476 443V406H564V438H577V394H617V409H669Q684 409 684 429L702 445H476Z" />
      {/* Coupler between coach and locomotive, plus front cowcatcher ribs. */}
      <rect x="563" y="432" width="15" height="5" />
      {[491, 550, 595, 626, 657].map(x => <circle key={x} cx={x} cy="445" r="7.5" />)}
      <path fill={p.accent} d="M470 402H569V408H470ZM571 390H623V396H571ZM478 428H562V435H478ZM578 426H679V435H578Z" />
      <path d="M641 410V397L636 387H660L655 397V410Z" />
      <path fill={lit ? p.glow : p.snowNear} d="M484 412h13v11h-13ZM504 412h13v11h-13ZM524 412h13v11h-13ZM544 412h13v11h-13ZM586 400h20v17h-20Z" />
      <path fill={mix(p.snowDot, p.far, 68)} opacity=".78" d="M648 383Q647 369 620 368T574 356Q542 362 508 343C543 355 557 330 600 350Q647 350 648 383Z" />
      {lit && <Glow x={681} y={420} radius={24} color={p.glow} />}
      <circle cx="681" cy="420" r="3.8" fill={p.glow} />
    </g>
    {/* Symmetric stone-and-timber viaduct bridge. */}
    <g>
      {[332, 376, 434, 496, 556, 644, 704, 766, 824, 868].map((x) =>
        <rect key={x} x={x} y={445 + ((x - 600) / 96) ** 2} width="7" height="18" style={{ fill: p.fore }} />)}
      <rect x="415" y="444" width="6" height="14" style={{ fill: p.fore }} />
      <rect x="779" y="444" width="6" height="14" style={{ fill: p.fore }} />
      <path d="M296 462 Q600 440 904 462 L904 480 Q600 458 296 480 Z" style={{ fill: p.fore }} />
      <path d="M322 453 Q600 434 878 453" fill="none" strokeWidth="5" strokeLinecap="round" style={{ stroke: p.fore }} />
      <rect x="340" y="462" width="26" height="102" style={{ fill: p.fore }} />
      <rect x="587" y="458" width="26" height="72" style={{ fill: p.fore }} />
      <rect x="834" y="462" width="26" height="102" style={{ fill: p.fore }} />
      <path d="M366 492 Q476.5 432 587 492" fill="none" strokeWidth="12" style={{ stroke: p.fore }} />
      <path d="M613 492 Q723.5 432 834 492" fill="none" strokeWidth="12" style={{ stroke: p.fore }} />
      <path d="M359 480V552M606 476V522M853 480V552" fill="none" strokeWidth="4" opacity=".52" stroke={p.mid} />
      {lit && <>
        <Glow x={418} y={442} radius={22} color={p.glow} />
        <Glow x={782} y={442} radius={22} color={p.glow} />
        <g style={{ fill: p.glow }}>
          <circle cx="418" cy="442" r="4.8" />
          <circle cx="782" cy="442" r="4.8" />
        </g>
      </>}
    </g>
    <path fill={p.near} d="M302 566l34 -14h36l25 19ZM808 567l15 -15h43l37 19Z" />
    {/* Varied canyon rim pines and a small rim boulder. */}
    <Pine x={126} y={386} s={1.12} fill={p.fore} />
    <Pine x={208} y={422} s={0.76} fill={p.fore} />
    <Pine x={1082} y={394} s={0.96} fill={p.fore} />
    <Pine x={998} y={428} s={0.72} fill={p.fore} />
    <path fill={p.fore} d="M254 432q8 -9 20 -6q7 2 9 8Z" />
    {phase !== "night" && <Birds palette={p} points={[[280, 224, 1], [324, 206, 0.8], [213, 207, 0.6]]} />}
  </g>;
}

export const canyonRiver: LandscapeScene = {
  id: "canyon-river",
  label: "Canyon River",
  pigment: "canyon",
  Component: CanyonScene,
};
