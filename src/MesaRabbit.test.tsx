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
  expect(container.querySelector(".mesa-rabbit-wrap")).toHaveClass("mesa-rabbit-wrap");
  expect(container.querySelector(".mesa-rabbit-wrap")).not.toHaveClass("mesa-rabbit-from-right");
  expect(container.querySelector(".mesa-rabbit-wrap")).not.toHaveClass("mesa-rabbit-retreat");
  expect(container.querySelector(".mesa-rabbit-wrap")).not.toHaveClass("mesa-rabbit-linger");
});

it("marks each route variant on the wrapper, keeping the hop element itself plain", () => {
  const cases: Array<{ props: Parameters<typeof MesaRabbit>[0]; classes: string[] }> = [
    { props: { fill: "red", fromRight: true }, classes: ["mesa-rabbit-from-right"] },
    { props: { fill: "red", retreat: true }, classes: ["mesa-rabbit-retreat"] },
    { props: { fill: "red", linger: true }, classes: ["mesa-rabbit-linger"] },
    {
      props: { fill: "red", fromRight: true, retreat: true, linger: true },
      classes: ["mesa-rabbit-from-right", "mesa-rabbit-retreat", "mesa-rabbit-linger"],
    },
  ];
  for (const { props, classes } of cases) {
    const { container, unmount } = render(<svg viewBox="0 0 1200 675"><MesaRabbit {...props} /></svg>);
    const wrap = container.querySelector(".mesa-rabbit-wrap");
    for (const name of classes) expect(wrap).toHaveClass(name);
    // The turn wrapper exists in every variant; only the retreat class
    // animates it. The silhouette group stays the unadorned hop element.
    expect(container.querySelector(".mesa-rabbit-turn")).not.toBeNull();
    expect(container.querySelector(".mesa-rabbit")).toHaveAttribute("fill", "red");
    expect(container.querySelector(".mesa-rabbit")?.querySelectorAll("path")).toHaveLength(7);
    unmount();
  }
});
