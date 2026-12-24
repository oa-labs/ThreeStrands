import { cleanup, render } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { MesaRabbit } from "./MesaRabbit";

afterEach(() => cleanup());

it("draws the jackrabbit silhouette in the caller's fill", () => {
  const { container } = render(<svg viewBox="0 0 1200 675"><MesaRabbit fill="rgb(1, 2, 3)" /></svg>);
  const rabbit = container.querySelector(".mesa-rabbit");
  expect(rabbit).toHaveAttribute("fill", "rgb(1, 2, 3)");
  // Long ears lift as their own group during the pause; the body, head,
  // tail, hind foot, and front leg complete the silhouette.
  expect(rabbit?.querySelector(".mesa-rabbit-ears")).not.toBeNull();
  expect(rabbit?.querySelectorAll("path")).toHaveLength(7);
});
