export type LogoBackdrop = "light" | "dark" | "full";

const SAMPLE_MAX_SIZE = 32;
const MAX_CACHE_ENTRIES = 64;

const backdropCache = new Map<string, LogoBackdrop>();

function linearizeChannel(value: number): number {
  const c = value / 255;
  return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

/**
 * Picks a circular badge framing for a logo from its RGBA pixel data:
 * - `"full"` for near-square opaque/full-bleed icons (no padding, crop to circle);
 * - `"dark"` for transparent marks that are mostly light/white with little dark ink;
 * - `"light"` otherwise (safe default for dark, colorful, mixed, or unreadable logos).
 */
export function classifyLogoPixels(data: Uint8ClampedArray, width: number, height: number): LogoBackdrop {
  if (width <= 0 || height <= 0 || data.length < width * height * 4) return "light";

  const aspect = width / height;
  if (aspect >= 0.85 && aspect <= 1.18) {
    const cx = width / 2;
    const cy = height / 2;
    const radiusSq = (0.45 * Math.min(width, height)) ** 2;
    let inscribedTotal = 0;
    let inscribedOpaque = 0;
    for (let y = 0; y < height; y++) {
      for (let x = 0; x < width; x++) {
        const dx = x + 0.5 - cx;
        const dy = y + 0.5 - cy;
        if (dx * dx + dy * dy <= radiusSq) {
          inscribedTotal++;
          if (data[(y * width + x) * 4 + 3]! >= 220) inscribedOpaque++;
        }
      }
    }
    if (inscribedTotal > 0 && inscribedOpaque / inscribedTotal >= 0.92) return "full";
  }

  let totalWeight = 0;
  let weightedLuminance = 0;
  let darkWeight = 0;
  for (let i = 0; i < width * height * 4; i += 4) {
    const alpha = data[i + 3]!;
    if (alpha < 64) continue;
    const w = alpha / 255;
    const luminance =
      0.2126 * linearizeChannel(data[i]!) +
      0.7152 * linearizeChannel(data[i + 1]!) +
      0.0722 * linearizeChannel(data[i + 2]!);
    totalWeight += w;
    weightedLuminance += w * luminance;
    if (luminance < 0.35) darkWeight += w;
  }

  if (totalWeight === 0) return "light";

  const meanLuminance = weightedLuminance / totalWeight;
  const darkShare = darkWeight / totalWeight;
  if (meanLuminance >= 0.62 && darkShare < 0.15) return "dark";
  return "light";
}

export function getCachedLogoBackdrop(logo: string): LogoBackdrop | undefined {
  return backdropCache.get(logo);
}

export function clearLogoBackdropCache(): void {
  backdropCache.clear();
}

function rememberBackdrop(logo: string, backdrop: LogoBackdrop): void {
  if (!backdropCache.has(logo) && backdropCache.size >= MAX_CACHE_ENTRIES) {
    const oldest = backdropCache.keys().next().value;
    if (oldest !== undefined) backdropCache.delete(oldest);
  }
  backdropCache.set(logo, backdrop);
}

export function classifyLogoImage(logo: string, image: HTMLImageElement): LogoBackdrop {
  const cached = backdropCache.get(logo);
  if (cached) return cached;

  try {
    const { naturalWidth, naturalHeight } = image;
    if (naturalWidth <= 0 || naturalHeight <= 0) return "light";
    const scale = Math.min(1, SAMPLE_MAX_SIZE / Math.max(naturalWidth, naturalHeight));
    const width = Math.max(1, Math.round(naturalWidth * scale));
    const height = Math.max(1, Math.round(naturalHeight * scale));
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) return "light";
    ctx.clearRect(0, 0, width, height);
    ctx.drawImage(image, 0, 0, width, height);
    const { data } = ctx.getImageData(0, 0, width, height);
    const backdrop = classifyLogoPixels(data, width, height);
    rememberBackdrop(logo, backdrop);
    return backdrop;
  } catch {
    return "light";
  }
}
