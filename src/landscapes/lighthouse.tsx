import { useId, useState, type CSSProperties } from "react";
import { hash01 } from "../landscapeRandom";
import { Birds, Glow, Ripples, SkyFlock, type LandscapeScene, type Palette, type SceneCtx } from "./shared";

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
    {phase !== "night" && <SkyFlock key={phase} kind="gulls" dusk={lit} fill={lit ? p.pale : p.fore} seed={seed} />}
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
    <path fill={p.snowDot} opacity=".78" d="M472 544Q512 539 559 545Q516 547 472 544Z" />
    <path fill={p.near} opacity=".35" d="M482 546L552 546 534 553 494 552Z" />
    {lit && <g transform="translate(306 272)">
      <g data-beam="true">
        <path d="M0 -5L655 6V150L0 5Z" fill={`url(#${beam})`} />
      </g>
    </g>}
    <path fill={p.snowDot} d="M276 423L290 293H322L337 423Z" />
    <path fill={p.accent} d="M285 336H327L330 361H282ZM279 389H333L336 412H277Z" />
    <path fill={p.fore} opacity=".3" d="M276 423L290 293H304L299 423Z" />
    <path fill={p.fore} d="M275 285H337V293H275Z M285 285V259H327V285Z M277 259L306 240 335 259Z M304 241L306 221 308 241Z M299 392Q306 382 313 392V423H299Z M303 314h6v11h-6Z" />
    <circle cx="306" cy="238" r="2.8" fill={p.fore} />
    <path fill={lit ? p.glow : p.snowDot} d="M291 264h8v17h-8Z M302 264h11v17h-11Z M316 264h7v17h-7Z" />
    <path fill="none" stroke={p.fore} strokeWidth="2" d="M276 286V280H336V286M286 280V286M296 280V286M306 280V286M316 280V286M326 280V286" />
    {lit && <Glow x={308} y={273} radius={44} color={p.glow} />}
    <path fill={p.fore} d="M242 372V355H251V372Z" />
    <path fill={p.pale} d="M192 423V384H263V423Z" />
    <path fill={p.accent} d="M179 386L199 366H251L274 386Z" />
    <path fill={lit ? p.glow : p.fore} d="M204 395h11v13h-11Z M237 395h11v13h-11Z" />
    {lit && <>
      <Glow x={209.5} y={401.5} radius={18} color={p.glow} />
      <Glow x={242.5} y={401.5} radius={18} color={p.glow} />
    </>}
    <path stroke={p.pale} strokeWidth="1.2" opacity=".7" d="M209.5 395v13m-5.5 -6.5h11M242.5 395v13m-5.5 -6.5h11" />
    <path fill={p.fore} d="M222 423V403H232V423Z" />
    <path stroke={p.near} fill="none" strokeWidth="2.6" d="M350 430V409M378 434V415M406 438V421M350 413L407 425M350 422L407 433" />
    <path fill={p.snowDot} opacity=".22" d="M742 529L779 565 782 529ZM792 529L825 552 792 548Z" />
    <path fill={p.fore} d="M721 510Q777 517 845 504L823 525H742Z M784 513V423H787V513Z" />
    <path fill={p.snowDot} d="M779 429L738 503 779 499ZM792 452Q819 463 832 496L792 500Z" />
    <path stroke={p.fore} strokeWidth="2" d="M737 503L784 499" />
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

export const lighthouse: LandscapeScene = {
  id: "lighthouse",
  label: "Lighthouse",
  pigment: "coast",
  twinkle: true,
  flock: true,
  sceneSelectors: ["[data-beam]", ".coast-whale", ".coast-wave", ".coast-buoy"],
  Component: LighthouseScene,
};
