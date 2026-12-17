import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ProfilesSettings, type ProfileSummary, type ProfilesSnapshot } from "./ProfilesSettings";

const DEFAULT_PROFILE: ProfileSummary = {
  id: "default",
  name: "Default",
  path: "/Users/test/Library/Application Support/app.threestrands.mail",
  isActive: true,
  isDefault: true,
  isBuiltinDefault: true,
  createdAt: "2026-01-01T00:00:00Z",
};

const DEMO_PROFILE: ProfileSummary = {
  id: "demo-video",
  name: "Demo Video",
  path: "/Users/test/Library/Application Support/app.threestrands.mail/profiles/demo-video",
  isActive: false,
  isDefault: false,
  isBuiltinDefault: false,
  createdAt: "2026-02-01T00:00:00Z",
};

function makeSnapshot(overrides: Partial<ProfilesSnapshot> = {}): ProfilesSnapshot {
  return {
    activeProfileId: "default",
    activeProfileName: "Default",
    activeDataDir: DEFAULT_PROFILE.path,
    isCustomDir: false,
    defaultProfileId: "default",
    profiles: [DEFAULT_PROFILE, DEMO_PROFILE],
    ...overrides,
  };
}

function installDesktopInvoke(
  handler: (command: string, args?: Record<string, unknown>) => unknown | Promise<unknown>,
) {
  const calls: Array<[string, Record<string, unknown> | undefined]> = [];
  const invoke = vi.fn(async (command: string, args?: Record<string, unknown>) => {
    calls.push([command, args]);
    return handler(command, args);
  });
  Object.defineProperty(window, "__TAURI_INTERNALS__", {
    configurable: true,
    value: {
      transformCallback: vi.fn(() => 1),
      unregisterCallback: vi.fn(),
      invoke,
    },
  });
  return { invoke, calls };
}

describe("ProfilesSettings", () => {
  beforeEach(() => {
    delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  afterEach(() => {
    cleanup();
    delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    vi.restoreAllMocks();
  });

  it("renders a desktop-only explanation outside Tauri", () => {
    render(<ProfilesSettings />);
    expect(screen.getByRole("region", { name: "App Profiles" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Active Profile", level: 3 })).toBeInTheDocument();
    expect(screen.getByText(/Manage and switch profiles in the desktop app/i)).toBeInTheDocument();
  });

  it("displays the active profile, lists all profiles, and respects built-in/active delete guards", async () => {
    installDesktopInvoke((command) => {
      if (command === "profiles_snapshot") return makeSnapshot();
      return null;
    });

    render(<ProfilesSettings />);
    const region = screen.getByRole("region", { name: "App Profiles" });
    await within(region).findByText("Demo Video");

    expect(within(region).getByText("Default · Active · Default")).toBeInTheDocument();
    expect(within(region).queryByRole("button", { name: "Delete Default" })).not.toBeInTheDocument();
    expect(within(region).queryByRole("button", { name: "Switch to Default" })).not.toBeInTheDocument();
    expect(within(region).getByRole("button", { name: "Delete Demo Video" })).toBeInTheDocument();
    expect(within(region).getByRole("button", { name: "Switch to Demo Video" })).toBeInTheDocument();
    expect(within(region).getByRole("button", { name: "Open Demo Video in New Window" })).toBeInTheDocument();
  });

  it("creates a profile in the default folder or a custom chosen directory", async () => {
    let current = makeSnapshot({ profiles: [DEFAULT_PROFILE] });
    const { calls } = installDesktopInvoke((command, args) => {
      if (command === "profiles_snapshot") return current;
      if (command === "choose_profile_directory") return "/tmp/custom-demo-dir";
      if (command === "create_profile") {
        const created: ProfileSummary = {
          id: "recording-setup",
          name: String(args?.name ?? ""),
          path: (args?.customPath as string | null) ?? "/Users/test/profiles/recording-setup",
          isActive: false,
          isDefault: false,
          isBuiltinDefault: false,
          createdAt: "2026-03-01T00:00:00Z",
        };
        current = makeSnapshot({ profiles: [DEFAULT_PROFILE, created] });
        return { created, snapshot: current };
      }
      return null;
    });

    render(<ProfilesSettings />);
    await screen.findByText("Default · Active · Default");

    fireEvent.click(screen.getByRole("button", { name: "Choose Folder…" }));
    await screen.findByText("/tmp/custom-demo-dir");

    fireEvent.change(screen.getByLabelText("Profile Name"), { target: { value: "  Recording Setup  " } });
    fireEvent.click(screen.getByRole("button", { name: "Create Profile" }));

    await screen.findByText('Created profile "Recording Setup".');
    expect(calls).toContainEqual([
      "create_profile",
      {
        name: "Recording Setup",
        customPath: "/tmp/custom-demo-dir",
      },
    ]);
    expect(screen.getByText("Recording Setup")).toBeInTheDocument();
    expect(screen.getByText("Default profile folder")).toBeInTheDocument();
  });

  it("supports renaming, setting default, launching, opening folder, and deleting with or without disk files", async () => {
    let current = makeSnapshot();
    const { calls } = installDesktopInvoke((command, args) => {
      if (command === "profiles_snapshot") return current;
      if (command === "rename_profile") {
        const renamed: ProfileSummary = { ...DEMO_PROFILE, name: String(args?.name ?? "") };
        current = makeSnapshot({ profiles: [DEFAULT_PROFILE, renamed] });
        return current;
      }
      if (command === "set_default_profile") {
        current = makeSnapshot({
          defaultProfileId: "demo-video",
          profiles: [
            { ...DEFAULT_PROFILE, isDefault: false },
            { ...DEMO_PROFILE, isDefault: true, name: "Launch Ready" },
          ],
        });
        return current;
      }
      if (command === "delete_profile") {
        current = makeSnapshot({
          profiles: [{ ...DEFAULT_PROFILE, isDefault: false }],
        });
        return current;
      }
      return null;
    });

    render(<ProfilesSettings />);
    await screen.findByText("Demo Video");

    fireEvent.click(screen.getByRole("button", { name: "Open Folder" }));
    await waitFor(() => {
      expect(calls.some(([command]) => command === "open_profile_folder")).toBe(true);
    });

    fireEvent.click(screen.getByRole("button", { name: "Switch to Demo Video" }));
    await waitFor(() => {
      expect(calls).toContainEqual(["launch_profile", { id: "demo-video", switchCurrent: true }]);
    });

    fireEvent.click(screen.getByRole("button", { name: "Open Demo Video in New Window" }));
    await screen.findByText('Opened "Demo Video" in a new window.');
    expect(calls).toContainEqual(["launch_profile", { id: "demo-video", switchCurrent: false }]);

    fireEvent.click(screen.getByRole("button", { name: "Rename Demo Video" }));
    fireEvent.change(screen.getByLabelText("New name for Demo Video"), { target: { value: "Launch Ready" } });
    fireEvent.click(screen.getByRole("button", { name: "Save Name" }));
    await screen.findByText('Renamed profile to "Launch Ready".');
    expect(calls).toContainEqual(["rename_profile", { id: "demo-video", name: "Launch Ready" }]);

    fireEvent.click(screen.getByRole("button", { name: "Set Launch Ready as Default" }));
    await screen.findByText('"Launch Ready" will open by default on future launches.');

    fireEvent.click(screen.getByRole("button", { name: "Delete Launch Ready" }));
    const confirmRegion = screen.getByRole("region", { name: "Delete Launch Ready" });
    fireEvent.click(within(confirmRegion).getByRole("checkbox"));
    fireEvent.click(within(confirmRegion).getByRole("button", { name: "Confirm Delete" }));

    await screen.findByText('Deleted profile "Launch Ready" and removed its folder.');
    expect(calls).toContainEqual(["delete_profile", { id: "demo-video", deleteFiles: true }]);
  });

  it("shows an alert when creating a profile fails on the backend", async () => {
    installDesktopInvoke((command) => {
      if (command === "profiles_snapshot") return makeSnapshot();
      if (command === "create_profile") return Promise.reject(new Error("A profile named \"Demo Video\" already exists."));
      return null;
    });

    render(<ProfilesSettings />);
    await screen.findByText("Demo Video");

    fireEvent.change(screen.getByLabelText("Profile Name"), { target: { value: "Demo Video" } });
    fireEvent.click(screen.getByRole("button", { name: "Create Profile" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent('A profile named "Demo Video" already exists.');
  });
});
