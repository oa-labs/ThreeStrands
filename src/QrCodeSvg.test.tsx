import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { QrCodeSvg } from "./QrCodeSvg";

describe("QrCodeSvg", () => {
  it("renders a scannable monochrome SVG for static and hybrid TSORG1- codes", () => {
    const codes = [
      "TSORG1-pGZvcmdfaWRQQkJCQkJCQkJCQkJCQkJCQmd2ZXJzaW9uAWhvcmdfbmFtZW5BY21lIFdvcmtzcGFjZWxnb29nbGVfb2F1dGikZ2RvbWFpbnOBbGFjbWUuZXhhbXBsZWljbGllbnRfaWR4JTEyMzQ1Ni1hYmMuYXBwcy5nb29nbGV1c2VyY29udGVudC5jb21qcHJvamVjdF9pZHNhY21lLXdvcmtzcGFjZS1tYWlsbWNsaWVudF9zZWNyZXR4G0dPQ1NQWC1nb2xkZW4tc3RhdGljLXNlY3JldDxxBJc",
      "TSORG1-pWZvcmdfaWRQhISEhISEhISEhISEhISEhGdjaGFubmVspGdzb3VyY2VzgqJka2luZGVodHRwc2tjb25maWdfanNvbngzeyJ1cmwiOiJodHRwczovL2NvbmZpZy5ub3J0aHdpbmQuZXhhbXBsZS9vcmcuY2JvciJ9omRraW5kYnMza2NvbmZpZ19qc29ueCJ7ImJ1Y2tldCI6Im53LW9yZyIsInByZWZpeCI6ImNmZyJ9aHJlYWRfa2V5WCAiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiImp2ZXJpZnlfa2V5WCAREREREREREREREREREREREREREREREREREREREREREXJwb2xsX2ludGVydmFsX3NlY3MZDhBndmVyc2lvbgFob3JnX25hbWVuTm9ydGh3aW5kIENvcnBsZ29vZ2xlX29hdXRopWdkb21haW5zgXFub3J0aHdpbmQuZXhhbXBsZWljbGllbnRfaWR4JTk4NzY1NC14eXouYXBwcy5nb29nbGV1c2VyY29udGVudC5jb21qcHJvamVjdF9pZG5ub3J0aHdpbmQtbWFpbGxkaXNwbGF5X25hbWVuTm9ydGh3aW5kIE1haWxtY2xpZW50X3NlY3JldHgbR09DU1BYLWdvbGRlbi1oeWJyaWQtc2VjcmV0Ciqj6w",
    ];

    for (const [index, code] of codes.entries()) {
      const { unmount } = render(<QrCodeSvg value={code} label={`Org QR ${index}`} />);
      const svg = screen.getByRole("img", { name: `Org QR ${index}` });
      expect(svg).toHaveAttribute("viewBox");
      const rect = svg.querySelector("rect");
      const path = svg.querySelector("path");
      expect(rect).toHaveAttribute("fill", "#ffffff");
      expect(path).toHaveAttribute("fill", "#000000");
      expect(path?.getAttribute("d")?.length).toBeGreaterThan(20);
      unmount();
    }
  });
});
