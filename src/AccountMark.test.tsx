import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { clearLogoBackdropCache } from "./accountLogoBackdrop";
import { AccountMark } from "./AccountMark";

function mockLogoCanvas(paint: (x: number, y: number) => [number, number, number, number]) {
  const data = new Uint8ClampedArray(32 * 32 * 4);
  for (let y = 0; y < 32; y++) {
    for (let x = 0; x < 32; x++) {
      const [r, g, b, a] = paint(x, y);
      const offset = (y * 32 + x) * 4;
      data[offset] = r;
      data[offset + 1] = g;
      data[offset + 2] = b;
      data[offset + 3] = a;
    }
  }
  const ctx = {
    clearRect: vi.fn(),
    drawImage: vi.fn(),
    getImageData: vi.fn(() => ({ data })),
  };
  return vi.spyOn(document, "createElement").mockImplementation(((tagName: string) => {
    if (tagName.toLowerCase() === "canvas") {
      return { width: 0, height: 0, getContext: vi.fn(() => ctx) };
    }
    return document.createElementNS("http://www.w3.org/1999/xhtml", tagName);
  }) as typeof document.createElement);
}

function setNaturalSize(img: HTMLImageElement, width = 32, height = 32) {
  Object.defineProperty(img, "naturalWidth", { value: width, configurable: true });
  Object.defineProperty(img, "naturalHeight", { value: height, configurable: true });
}

describe("AccountMark", () => {
  afterEach(() => {
    cleanup();
    clearLogoBackdropCache();
    vi.restoreAllMocks();
  });

  it("uses the light circular plate immediately as a fallback before load", () => {
    const logo = "data:image/png;base64,pending";
    const { container } = render(<AccountMark name="OpenArc" logo={logo} />);
    const img = container.querySelector("img.account-logo");
    expect(img).toHaveAttribute("data-backdrop", "light");
    expect(img).toHaveAttribute("src", logo);
  });

  it("updates to dark or full on load and reuses the cached backdrop on remount", () => {
    const whiteLogo = "data:image/png;base64,white-mark";
    const solidLogo = "data:image/png;base64,solid-icon";

    const spy = mockLogoCanvas((x, y) => (x >= 10 && x < 22 && y >= 10 && y < 22 ? [255, 255, 255, 255] : [0, 0, 0, 0]));
    const first = render(<AccountMark name="Acme" logo={whiteLogo} />);
    const img = first.container.querySelector("img.account-logo") as HTMLImageElement;
    expect(img).toHaveAttribute("data-backdrop", "light");
    setNaturalSize(img);
    fireEvent.load(img);
    expect(img).toHaveAttribute("data-backdrop", "dark");
    first.unmount();

    spy.mockClear();
    const remount = render(<AccountMark name="Acme" logo={whiteLogo} />);
    expect(remount.container.querySelector("img.account-logo")).toHaveAttribute("data-backdrop", "dark");
    remount.unmount();

    spy.mockRestore();
    mockLogoCanvas(() => [40, 90, 200, 255]);
    const switched = render(<AccountMark name="Acme" logo={whiteLogo} />);
    switched.rerender(<AccountMark name="Acme" logo={solidLogo} />);
    const nextImg = switched.container.querySelector("img.account-logo") as HTMLImageElement;
    expect(nextImg).toHaveAttribute("data-backdrop", "light");
    setNaturalSize(nextImg);
    fireEvent.load(nextImg);
    expect(nextImg).toHaveAttribute("data-backdrop", "full");
  });

  it("falls back to the initial letter if loading the logo fails", () => {
    const logo = "data:image/png;base64,broken";
    const { container } = render(<AccountMark name="openarc" logo={logo} />);
    const img = container.querySelector("img.account-logo")!;
    fireEvent.error(img);
    expect(container.querySelector("img.account-logo")).toBeNull();
    expect(container).toHaveTextContent("O");
  });
});
