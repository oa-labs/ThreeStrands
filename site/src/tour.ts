/** Page through feature starts, with overlapping stops inside long features. */
function initTourPaging(list: HTMLElement, tour: HTMLElement) {
  const starts = [...list.querySelectorAll<HTMLElement>(".step-count")];
  document.addEventListener("keydown", (event) => {
    if (event.key !== " " || event.defaultPrevented || event.isComposing || event.altKey || event.ctrlKey || event.metaKey) return;
    if (event.target instanceof Element && event.target.closest("button, input, select, textarea, summary, [contenteditable], [role='button']")) return;

    const top = parseFloat(getComputedStyle(document.documentElement).scrollPaddingTop);
    const pageDistance = window.innerHeight - top - 32;
    if (pageDistance <= 0 || tour.getBoundingClientRect().top > top + 1 || list.getBoundingClientRect().bottom <= top) return;

    const anchors = starts.map((start) => ({ start, offset: start.getBoundingClientRect().top - top }));
    const previous = anchors.filter(({ offset }) => offset <= 1);
    const next = anchors[previous.length];
    // True when nothing in the step is cut off with its title at the top stop.
    const fits = (start: HTMLElement, offset: number) => {
      const lastVisible = [...start.parentElement!.children].reverse().find((child) => child.getClientRects().length > 0);
      return !lastVisible || lastVisible.getBoundingClientRect().bottom - offset <= window.innerHeight;
    };
    let distance: number;
    if (event.shiftKey) {
      const target = previous.filter(({ offset }) => offset < -1).at(-1);
      if (!target) return;
      // Mirror Space: a step that fits is one stop, even when its title is
      // more than a page back.
      distance = fits(target.start, target.offset) ? target.offset : Math.max(target.offset, -pageDistance);
    } else {
      const current = previous.at(-1);
      // The desktop layout adds empty space around each step. Page within a
      // step only while it still has content below the viewport.
      const atEnd = current && fits(current.start, 0);
      if (!next && atEnd) return;
      distance = next && atEnd ? next.offset : Math.min(next?.offset ?? pageDistance, pageDistance);
    }

    event.preventDefault();
    window.scrollBy({ top: distance });
  });
}

/** Crossfades the sticky tour window to whichever step sits in the middle of the viewport. */
export function initTour() {
  const list = document.querySelector<HTMLElement>("[data-tour-steps]");
  const tour = list?.closest<HTMLElement>("#features");
  if (list && tour) initTourPaging(list, tour);
  const frames = document.querySelector<HTMLElement>("[data-tour-frames]");
  const progress = document.querySelector<HTMLElement>("[data-tour-progress]");
  if (!list || !frames || !("IntersectionObserver" in window)) return;
  const steps = [...list.querySelectorAll<HTMLElement>("[data-step]")];
  const pictures = new Map(
    [...frames.querySelectorAll<HTMLElement>("[data-scene]")].map((picture) => [picture.dataset.scene!, picture]),
  );

  const activate = (step: HTMLElement) => {
    const scene = step.dataset.step!;
    for (const candidate of steps) candidate.toggleAttribute("data-active", candidate === step);
    for (const [name, picture] of pictures) picture.toggleAttribute("data-active", name === scene);
    progress?.style.setProperty("--progress", String((steps.indexOf(step) + 1) / steps.length));
  };

  activate(steps[0]!);
  list.dataset.ready = "";
  const observer = new IntersectionObserver(
    (entries) => {
      const entering = entries.filter((entry) => entry.isIntersecting);
      if (entering.length > 0) activate(entering.at(-1)!.target as HTMLElement);
    },
    { rootMargin: "-45% 0px -45% 0px" },
  );
  for (const step of steps) observer.observe(step);
}
