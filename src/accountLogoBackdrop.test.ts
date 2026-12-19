import { afterEach, describe, expect, it, vi } from "vitest";
import { classifyLogoImage, classifyLogoPixels, clearLogoBackdropCache, getCachedLogoBackdrop } from "./accountLogoBackdrop";

function makeCanvas(width: number, height: number, paint: (x: number, y: number) => [number, number, number, number]) {
  const data = new Uint8ClampedArray(width * height * 4);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const [r, g, b, a] = paint(x, y);
      const offset = (y * width + x) * 4;
      data[offset] = r;
      data[offset + 1] = g;
      data[offset + 2] = b;
      data[offset + 3] = a;
    }
  }
  return data;
}

function mockImage(naturalWidth: number, naturalHeight: number) {
  return { naturalWidth, naturalHeight } as HTMLImageElement;
}

function mockCanvasContext(data: Uint8ClampedArray | null, opts: { throwOnRead?: boolean } = {}) {
  const getImageData = vi.fn(() => {
    if (opts.throwOnRead) throw new Error("SecurityError: tainted canvas");
    return { data };
  });
  const ctx = data === null ? null : {
    clearRect: vi.fn(),
    drawImage: vi.fn(),
    getImageData,
  };
  const createElement = vi.spyOn(document, "createElement").mockImplementation(((tagName: string) => {
    if (tagName.toLowerCase() === "canvas") {
      return { width: 0, height: 0, getContext: vi.fn(() => ctx) };
    }
    return document.createElementNS("http://www.w3.org/1999/xhtml", tagName);
  }) as typeof document.createElement);
  return { createElement, getImageData, ctx };
}

describe("classifyLogoPixels", () => {
  it("classifies a solid opaque square as full", () => {
    const data = makeCanvas(32, 32, () => [32, 64, 192, 255]);
    expect(classifyLogoPixels(data, 32, 32)).toBe("full");
  });

  it("classifies a pre-baked opaque circle with transparent corners as full", () => {
    const data = makeCanvas(32, 32, (x, y) => {
      const dx = x + 0.5 - 16;
      const dy = y + 0.5 - 16;
      return dx * dx + dy * dy <= 15.5 * 15.5 ? [20, 120, 220, 255] : [0, 0, 0, 0];
    });
    expect(classifyLogoPixels(data, 32, 32)).toBe("full");
  });

  it("keeps wide opaque banners on the light plate instead of cropping them", () => {
    const data = makeCanvas(32, 12, () => [20, 40, 80, 255]);
    expect(classifyLogoPixels(data, 32, 12)).toBe("light");
  });

  it("classifies an OpenArc-style transparent diamond with dark, orange, and blue quadrants as light", () => {
    const data = makeCanvas(32, 32, (x, y) => {
      const dx = x + 0.5 - 16;
      const dy = y + 0.5 - 16;
      const manhattan = Math.abs(dx) + Math.abs(dy);
      const distSq = dx * dx + dy * dy;
      if (manhattan > 14 || distSq < 36 || Math.abs(dx) < 1 || Math.abs(dy) < 1) return [0, 0, 0, 0];
      if (dx < 0 && dy < 0) return [24, 24, 34, 255]; // dark navy
      if (dx > 0 && dy < 0) return [245, 140, 30, 255]; // orange
      if (dx < 0 && dy > 0) return [20, 145, 220, 255]; // blue
      return [24, 24, 34, 255]; // dark navy
    });
    expect(classifyLogoPixels(data, 32, 32)).toBe("light");
  });

  it("classifies pure black on transparent as light", () => {
    const data = makeCanvas(32, 32, (x, y) => (x >= 10 && x < 22 && y >= 10 && y < 22 ? [0, 0, 0, 255] : [0, 0, 0, 0]));
    expect(classifyLogoPixels(data, 32, 32)).toBe("light");
  });

  it("classifies pure white on transparent as dark", () => {
    const data = makeCanvas(32, 32, (x, y) => (x >= 10 && x < 22 && y >= 10 && y < 22 ? [255, 255, 255, 255] : [0, 0, 0, 0]));
    expect(classifyLogoPixels(data, 32, 32)).toBe("dark");
  });

  it("classifies pale yellow on transparent as dark", () => {
    const data = makeCanvas(32, 32, (x, y) => (x >= 10 && x < 22 && y >= 10 && y < 22 ? [250, 245, 190, 255] : [0, 0, 0, 0]));
    expect(classifyLogoPixels(data, 32, 32)).toBe("dark");
  });

  it("keeps a white mark with a substantial dark outline on the light plate", () => {
    const data = makeCanvas(32, 32, (x, y) => {
      if (x < 10 || x >= 22 || y < 10 || y >= 22) return [0, 0, 0, 0];
      const onBorder = x === 10 || x === 21 || y === 10 || y === 21;
      return onBorder ? [15, 15, 20, 255] : [255, 255, 255, 255];
    });
    expect(classifyLogoPixels(data, 32, 32)).toBe("light");
  });

  it("falls back to light without throwing for empty, transparent, or invalid buffers", () => {
    expect(classifyLogoPixels(makeCanvas(16, 16, () => [0, 0, 0, 0]), 16, 16)).toBe("light");
    expect(classifyLogoPixels(new Uint8ClampedArray(0), 0, 0)).toBe("light");
    expect(classifyLogoPixels(new Uint8ClampedArray(4), 10, 10)).toBe("light");
    expect(classifyLogoPixels(new Uint8ClampedArray(16), -4, 4)).toBe("light");
  });
});

describe("classifyLogoImage", () => {
  afterEach(() => {
    clearLogoBackdropCache();
    vi.restoreAllMocks();
  });

  it("falls back to light without caching when 2D canvas context is unavailable", () => {
    const logo = "data:image/png;base64,noctx";
    mockCanvasContext(null);
    expect(classifyLogoImage(logo, mockImage(32, 32))).toBe("light");
    expect(getCachedLogoBackdrop(logo)).toBeUndefined();
  });

  it("falls back to light without caching when getImageData throws", () => {
    const logo = "https://example.com/tainted.png";
    mockCanvasContext(new Uint8ClampedArray(32 * 32 * 4), { throwOnRead: true });
    expect(classifyLogoImage(logo, mockImage(32, 32))).toBe("light");
    expect(getCachedLogoBackdrop(logo)).toBeUndefined();
  });

  it("classifies and caches results so subsequent calls do not touch canvas", () => {
    const logo = "data:image/png;base64,white";
    const white = makeCanvas(32, 32, (x, y) => (x >= 10 && x < 22 && y >= 10 && y < 22 ? [255, 255, 255, 255] : [0, 0, 0, 0]));
    const { createElement, getImageData } = mockCanvasContext(white);

    expect(classifyLogoImage(logo, mockImage(32, 32))).toBe("dark");
    expect(getCachedLogoBackdrop(logo)).toBe("dark");
    expect(getImageData).toHaveBeenCalledTimes(1);

    createElement.mockClear();
    expect(classifyLogoImage(logo, mockImage(32, 32))).toBe("dark");
    expect(createElement).not.toHaveBeenCalled();
  });
});
