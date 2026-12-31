import { encode } from "uqr";

/**
 * Renders a scannable monochrome SVG QR code for a text payload such as a
 * `TSORG1-` organization join code. Uses explicit white/black fills on the
 * SVG surface so cameras and phones read it reliably in both light and dark
 * themes.
 */
export function QrCodeSvg({
  value,
  label,
}: {
  value: string;
  label: string;
}) {
  let encoded: ReturnType<typeof encode>;
  try {
    encoded = encode(value, { ecc: "M", border: 2 });
  } catch {
    return null;
  }
  const { size, data } = encoded;
  const commands: string[] = [];
  for (let row = 0; row < data.length; row += 1) {
    const line = data[row]!;
    let col = 0;
    while (col < line.length) {
      if (!line[col]) {
        col += 1;
        continue;
      }
      const start = col;
      while (col < line.length && line[col]) {
        col += 1;
      }
      commands.push(`M${start} ${row}h${col - start}v1h-${col - start}z`);
    }
  }

  return (
    <div className="oauth-qr-container">
      <svg
        role="img"
        aria-label={label}
        viewBox={`0 0 ${size} ${size}`}
        className="oauth-qr-svg"
        shapeRendering="crispEdges"
      >
        <rect x="0" y="0" width={size} height={size} fill="#ffffff" />
        <path d={commands.join("")} fill="#000000" />
      </svg>
    </div>
  );
}
