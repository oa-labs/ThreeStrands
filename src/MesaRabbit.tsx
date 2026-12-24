/**
 * Original jackrabbit silhouette for Desert Mesa, drawn facing right in a
 * local box whose origin is the feet. The caller mounts it just before the
 * cacti so a saguaro and the brush tuft occlude it at each end of its
 * crossing; the finite hop animation lives in inboxZero.css.
 *
 * Variants are wrapper classes, so `.mesa-rabbit` always runs the primary
 * `mesa-rabbit-hop` animation (the caller's completion event) at the
 * inherited `--rabbit-wait` delay: `fromRight` mirrors the whole route onto
 * the right saguaro and tuft, `retreat` turns the rabbit at the listening
 * pause and sends it back to its origin cactus, and `linger` stretches every
 * track to the longer duration so the ears twitch during a longer listen.
 */
export function MesaRabbit({ fill, fromRight, retreat, linger }: {
  fill: string;
  fromRight?: boolean;
  retreat?: boolean;
  linger?: boolean;
}) {
  const route = [
    "mesa-rabbit-wrap",
    fromRight && "mesa-rabbit-from-right",
    retreat && "mesa-rabbit-retreat",
    linger && "mesa-rabbit-linger",
  ].filter(Boolean).join(" ");
  return <g className={route}>
    <g className="mesa-rabbit-turn">
      <g className="mesa-rabbit" fill={fill}>
        <g transform="scale(0.72)">
          <g className="mesa-rabbit-ears">
            <path d="M11 -31Q7 -47 9 -59Q10 -64 14 -62Q17 -60 17 -48Q17 -38 18 -31Z" />
            <path d="M17 -33Q13 -51 15 -63Q17 -68 21 -65Q24 -62 24 -49Q24 -40 25 -33Z" />
          </g>
          <path d="M-19 -17Q-27 -19 -27 -12Q-27 -6 -20 -8Q-17 -12 -19 -17Z" />
          <path d="M-21 -13Q-22 -27 -7 -30Q10 -33 18 -25Q24 -17 17 -10Q6 -4 -9 -5Q-20 -6 -21 -13Z" />
          <path d="M12 -24Q11 -35 19 -40Q26 -43 31 -37Q35 -32 32 -27Q31 -23 26 -23Q28 -19 23 -17Q14 -16 12 -24Z" />
          <g className="mesa-rabbit-kick">
            <path d="M-17 -16Q-4 -21 -6 -5Q5 -5 7 0L-13 0Q-20 -3 -17 -16Z" />
          </g>
          <path d="M13 -12Q16 -12 17 -8L18 -1Q18 0 15 0L12 0Q11 -6 13 -12Z" />
        </g>
      </g>
    </g>
  </g>;
}
