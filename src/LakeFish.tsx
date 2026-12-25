import { useState, type CSSProperties } from "react";
import { hash01 } from "./landscapeRandom";

// A fish arcs out of the lake (CSS supplied by the scene integration, using
// --fish-wait and a 3s leap) and lands at +32, where the splash rings spread.
// The splash's fish-ring ending schedules the next visit; no timers here.
export function LakeFish({ seed, fill, glint }: { seed: number; fill: string; glint: string }) {
  const [pass, setPass] = useState(0);
  const route = seed + pass * 100;
  const wait = Math.round(pass ? 65_000 + hash01(route) * 70_000 : 20_000 + hash01(route) * 20_000);
  const near = hash01(route + 1) < .5;
  const x = near ? 456 + hash01(route + 2) * 19 : 841 + hash01(route + 2) * 23;
  const y = 482 + hash01(route + 3) * 13;
  const direction = hash01(route + 4) < .5 ? -1 : 1;
  return <g key={pass} transform={`translate(${x} ${y}) scale(${direction} 1)`}
    style={{ "--fish-wait": `${wait}ms` } as CSSProperties}>
    <g className="lake-fish">
      <path fill={fill} d="M12 0C7 -2.5 3.5 -3.4 1.5 -3.3L-1 -6.2 -5.5 -3.4C-6.5 -2.2 -7.5 -1.8 -9 -1.4L-12 -5.5 -9 0 -12 5.5 -9 1.4C-6 3.2 -1 4.4 3 3.6 6.5 3 10 1.6 12 0Z" />
    </g>
    <g transform="translate(32 0)">
      <g className="lake-splash" fill="none" stroke={glint} onAnimationEnd={event => {
        if (event.animationName === "fish-ring") setPass(p => p + 1);
      }}>
        <ellipse cx="0" cy="0" rx="27" ry="4" stroke={glint} fill="none" />
        <ellipse cx="0" cy="0" rx="18" ry="2.7" stroke={glint} fill="none" strokeWidth="0.7" />
      </g>
      <g className="lake-spray" fill={glint}>
        <circle cx="-4" cy="-5" r="1.1" fill={glint} />
        <circle cx="1" cy="-8" r="1.3" fill={glint} />
        <circle cx="5" cy="-4" r="0.9" fill={glint} />
      </g>
    </g>
  </g>;
}
