import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { useMobileNavigation } from "./useMobileNavigation";

const back = (state: unknown) => act(() => { window.dispatchEvent(new PopStateEvent("popstate", { state })); });
afterEach(() => { window.history.scrollRestoration = "auto"; });

describe("useMobileNavigation", () => {
  it("starts on today's note and takes over scroll restoration until unmounted", () => {
    window.history.scrollRestoration = "auto";
    const { result, unmount } = renderHook(() => useMobileNavigation());
    expect(result.current.page.screen).toBe("daily");
    expect(result.current.workspace).toBe("daily");
    expect(window.history.scrollRestoration).toBe("manual");
    unmount();
    expect(window.history.scrollRestoration).toBe("auto");
  });

  it("returns to the previous page on popstate, as the Android back button does", () => {
    const { result } = renderHook(() => useMobileNavigation());
    const start = window.history.state;
    act(() => result.current.navigate({ screen: "notes" }));
    expect(result.current.page.screen).toBe("notes");
    expect(window.history.state.page.screen).toBe("notes");
    back(start);
    expect(result.current.page.screen).toBe("daily");
    expect(result.current.entryId).toBe(start.id);
  });

  it("falls back to the initial page when popstate carries no state", () => {
    const { result } = renderHook(() => useMobileNavigation());
    act(() => result.current.navigate({ screen: "tasks" }));
    back(null);
    expect(result.current.page.screen).toBe("daily");
  });

  it("restores the scroll offset of the page you return to", () => {
    const { result } = renderHook(() => useMobileNavigation());
    const panel = document.createElement("main");
    const inner = document.createElement("div");
    document.body.append(panel);
    panel.append(inner);
    Object.defineProperty(panel, "scrollTop", { value: 0, writable: true });
    result.current.scroller.current = panel;
    result.current.content.current = inner;
    const start = window.history.state;

    panel.scrollTop = 240;
    act(() => result.current.navigate({ screen: "notes" }));
    expect(panel.scrollTop).toBe(0);
    back(start);
    expect(panel.scrollTop).toBe(240);
    panel.remove();
  });

  it("starts a new page at the requested scroll offset", () => {
    const { result } = renderHook(() => useMobileNavigation());
    const panel = document.createElement("main");
    Object.defineProperty(panel, "scrollTop", { value: 0, writable: true });
    result.current.scroller.current = panel;
    result.current.content.current = document.createElement("div");
    act(() => result.current.navigate({ screen: "notes" }, { scroll: 90 }));
    expect(panel.scrollTop).toBe(90);
  });

  it("restores a workspace's detail path when switching back to its tab", () => {
    const { result } = renderHook(() => useMobileNavigation());
    act(() => result.current.navigate({ screen: "notes" }));
    act(() => result.current.navigate({ screen: "note", target: { kind: "note", id: "n1" } }));
    act(() => result.current.switchWorkspace("tasks"));
    expect(result.current.workspace).toBe("tasks");
    act(() => result.current.switchWorkspace("notes"));
    expect(result.current.page.screen).toBe("note");
  });
});
