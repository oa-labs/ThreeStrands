/** The parent schedules the next visit when the primary hop finishes. */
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
  // The right cactus and brush are farther apart (952 to 786 vs 277 to 384).
  // Stretch the route, then undo the horizontal stretch on the silhouette.
  const stride = fromRight ? 1.55 : 1;
  return <g className={route} transform={fromRight ? `translate(1381 14) scale(${-stride} 1)` : undefined}>
    <g className="mesa-rabbit-turn">
      <g className="mesa-rabbit" fill={fill}>
        <g transform={`scale(${.72 / stride} .72)`}>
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
