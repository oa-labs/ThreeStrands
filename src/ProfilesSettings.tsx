import { invoke } from "@tauri-apps/api/core";
import { FolderOpen, Play, Plus, RefreshCw, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";

export interface ProfileSummary {
  id: string;
  name: string;
  path: string;
  isActive: boolean;
  isDefault: boolean;
  isBuiltinDefault: boolean;
  createdAt: string;
  isOpen: boolean;
  lastUsedAt: string | null;
  mailAccounts: string[];
  calendarAccounts: string[];
}

/**
 * "Last used 3 days ago" for `lastUsedAt`, or "Never opened" when the
 * timestamp is missing or unparseable (older snapshots may omit it).
 */
export function formatRelativeLastUsed(lastUsedAt: string | null | undefined, now: Date = new Date()): string {
  if (!lastUsedAt) return "Never opened";
  const usedMs = new Date(lastUsedAt).getTime();
  if (!Number.isFinite(usedMs)) return "Never opened";
  const diffSecs = Math.max(0, Math.floor((now.getTime() - usedMs) / 1000));
  if (diffSecs < 60) return "Last used just now";
  const diffMins = Math.floor(diffSecs / 60);
  const diffHours = Math.floor(diffMins / 60);
  const diffDays = Math.floor(diffHours / 24);
  let value: number;
  let unit: Intl.RelativeTimeFormatUnit;
  if (diffMins < 60) {
    value = diffMins;
    unit = "minute";
  } else if (diffHours < 24) {
    value = diffHours;
    unit = "hour";
  } else if (diffDays < 7) {
    value = diffDays;
    unit = "day";
  } else if (diffDays < 30) {
    value = Math.floor(diffDays / 7);
    unit = "week";
  } else if (diffDays < 365) {
    value = Math.floor(diffDays / 30);
    unit = "month";
  } else {
    value = Math.floor(diffDays / 365);
    unit = "year";
  }
  const relative = new Intl.RelativeTimeFormat("en", { numeric: "auto", style: "long" }).format(-value, unit);
  return `Last used ${relative}`;
}

function accountList(profile: ProfileSummary): { mailAccounts: string[]; calendarAccounts: string[] } {
  return {
    // Older snapshots may omit these fields; treat anything non-array as none.
    mailAccounts: Array.isArray(profile.mailAccounts) ? profile.mailAccounts : [],
    calendarAccounts: Array.isArray(profile.calendarAccounts) ? profile.calendarAccounts : [],
  };
}

function countLabel(count: number, singular: string, plural: string): string {
  return `${count} ${count === 1 ? singular : plural}`;
}

function profileDetailsLine(profile: ProfileSummary, mailAccounts: string[], calendarAccounts: string[]): string {
  const accounts =
    mailAccounts.length === 0 && calendarAccounts.length === 0
      ? "No accounts"
      : [
          countLabel(mailAccounts.length, "mail account", "mail accounts"),
          countLabel(calendarAccounts.length, "calendar account", "calendar accounts"),
        ].join(" · ");
  const status = profile.isOpen ? "Open now" : formatRelativeLastUsed(profile.lastUsedAt);
  return `${accounts} · ${status}`;
}

export interface ProfilesSnapshot {
  activeProfileId: string;
  activeProfileName: string;
  activeDataDir: string;
  isCustomDir: boolean;
  defaultProfileId: string;
  profiles: ProfileSummary[];
}

interface CreateProfileResponse {
  created: ProfileSummary;
  snapshot: ProfilesSnapshot;
}

/**
 * Manage isolated application profiles: inspect the active storage directory,
 * create profiles (at the default location or a chosen directory), rename,
 * set the startup default, launch in a separate window or switch windows, and
 * delete unused profiles.
 */
export function ProfilesSettings() {
  const isDesktop = "__TAURI_INTERNALS__" in window;
  const [snapshot, setSnapshot] = useState<ProfilesSnapshot | null>(null);
  const [loading, setLoading] = useState(isDesktop);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const [newName, setNewName] = useState("");
  const [customPath, setCustomPath] = useState<string | null>(null);

  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");

  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [deleteFiles, setDeleteFiles] = useState(false);

  const refresh = useCallback(async () => {
    if (!isDesktop) return;
    setLoading(true);
    try {
      const next = await invoke<ProfilesSnapshot>("profiles_snapshot");
      setSnapshot(next);
      setError(null);
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setLoading(false);
    }
  }, [isDesktop]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const runAction = useCallback(async (action: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      await action();
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  }, []);

  const handleChooseFolder = () => {
    void runAction(async () => {
      const chosen = await invoke<string | null>("choose_profile_directory", {
        defaultPath: customPath,
      });
      if (chosen) {
        setCustomPath(chosen);
      }
    });
  };

  const handleCreate = (event: React.FormEvent) => {
    event.preventDefault();
    const trimmed = newName.trim();
    if (!trimmed) {
      setError("Enter a profile name.");
      return;
    }
    void runAction(async () => {
      const result = await invoke<CreateProfileResponse>("create_profile", {
        name: trimmed,
        customPath,
      });
      setSnapshot(result.snapshot);
      setNewName("");
      setCustomPath(null);
      setStatus(`Created profile "${result.created.name}".`);
    });
  };

  const handleSaveRename = (id: string) => {
    const trimmed = renameValue.trim();
    if (!trimmed) {
      setError("Enter a profile name.");
      return;
    }
    void runAction(async () => {
      const next = await invoke<ProfilesSnapshot>("rename_profile", {
        id,
        name: trimmed,
      });
      setSnapshot(next);
      setRenamingId(null);
      setRenameValue("");
      setStatus(`Renamed profile to "${trimmed}".`);
    });
  };

  const handleSetDefault = (profile: ProfileSummary) => {
    void runAction(async () => {
      const next = await invoke<ProfilesSnapshot>("set_default_profile", {
        id: profile.id,
      });
      setSnapshot(next);
      setStatus(`"${profile.name}" will open by default on future launches.`);
    });
  };

  const handleLaunch = (profile: ProfileSummary, switchCurrent: boolean) => {
    void runAction(async () => {
      await invoke("launch_profile", {
        id: profile.id,
        switchCurrent,
      });
      if (!switchCurrent) {
        setStatus(`Opened "${profile.name}" in a new window.`);
      }
    });
  };

  const handleDelete = (profile: ProfileSummary) => {
    void runAction(async () => {
      const next = await invoke<ProfilesSnapshot>("delete_profile", {
        id: profile.id,
        deleteFiles,
      });
      setSnapshot(next);
      setConfirmDeleteId(null);
      setDeleteFiles(false);
      setStatus(
        deleteFiles
          ? `Deleted profile "${profile.name}" and removed its folder.`
          : `Removed profile "${profile.name}" from the profile list.`,
      );
    });
  };

  const handleOpenFolder = () => {
    void runAction(async () => {
      await invoke("open_profile_folder");
    });
  };

  if (!isDesktop) {
    return (
      <section className="settings-section" aria-label="App Profiles">
        <h3>Active Profile</h3>
        <p className="settings-hint">
          Profiles isolate accounts, local mail databases, settings, and AI configuration into separate folders.
          Manage and switch profiles in the desktop app.
        </p>
      </section>
    );
  }

  return (
    <section className="settings-section" aria-label="App Profiles">
      <h3>Active Profile</h3>
      {loading && !snapshot ? (
        <p className="settings-hint">Loading profiles…</p>
      ) : snapshot ? (
        <>
          <div className="account-card">
            <div className="account-card-row">
              <div className="account-card-identity">
                <strong>
                  {snapshot.activeProfileName}
                  {snapshot.isCustomDir ? " (Custom folder)" : ""}
                </strong>
                <span className="account-card-email">{snapshot.activeDataDir}</span>
              </div>
              <div className="account-card-controls">
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={busy}
                  onClick={handleOpenFolder}
                >
                  <FolderOpen size={ICON_SIZE.xs} aria-hidden="true" />
                  Open Folder
                </button>
              </div>
            </div>
          </div>
          <p className="settings-hint">
            Each profile keeps its own accounts, settings, local database, and keychain entries while sharing
            downloaded transcription models. Launch a specific profile from the command line with{" "}
            <code>--profile &lt;name&gt;</code> or <code>--profile-dir &lt;path&gt;</code>.
          </p>

          <h3>All Profiles</h3>
          <ul className="accounts-list">
            {snapshot.profiles.map((profile) => {
              const { mailAccounts, calendarAccounts } = accountList(profile);
              const isRenaming = renamingId === profile.id;
              const isConfirmingDelete = confirmDeleteId === profile.id;
              return (
                <li className="account-card" key={profile.id}>
                  <div className="account-card-row">
                    <div className="account-card-identity">
                      <strong>
                        {profile.name}
                        {profile.isActive ? " · Active" : ""}
                        {profile.isDefault ? " · Default" : ""}
                      </strong>
                      <span className="account-card-email">{profile.path}</span>
                      <span className="account-card-email">
                        {profileDetailsLine(profile, mailAccounts, calendarAccounts)}
                      </span>
                      {mailAccounts.length > 0 ? (
                        <span className="account-card-email">Mail: {mailAccounts.join(", ")}</span>
                      ) : null}
                      {calendarAccounts.length > 0 ? (
                        <span className="account-card-email">Calendar: {calendarAccounts.join(", ")}</span>
                      ) : null}
                    </div>
                  </div>
                  <div className="account-card-controls">
                    <span className="accounts-list-actions">
                      {!profile.isActive ? (
                        <>
                          <button
                            type="button"
                            className="btn btn-sm"
                            aria-label={`Switch to ${profile.name}`}
                            disabled={busy}
                            onClick={() => handleLaunch(profile, true)}
                          >
                            <RefreshCw size={ICON_SIZE.xs} aria-hidden="true" />
                            Switch
                          </button>
                          <button
                            type="button"
                            className="btn btn-sm"
                            aria-label={`Open ${profile.name} in New Window`}
                            disabled={busy}
                            onClick={() => handleLaunch(profile, false)}
                          >
                            <Play size={ICON_SIZE.xs} aria-hidden="true" />
                            New Window
                          </button>
                        </>
                      ) : null}
                      {!profile.isDefault ? (
                        <button
                          type="button"
                          className="btn btn-sm"
                          aria-label={`Set ${profile.name} as Default`}
                          disabled={busy}
                          onClick={() => handleSetDefault(profile)}
                        >
                          Set Default
                        </button>
                      ) : null}
                      <button
                        type="button"
                        className="btn btn-sm"
                        aria-label={`Rename ${profile.name}`}
                        disabled={busy}
                        onClick={() => {
                          setConfirmDeleteId(null);
                          setRenamingId(isRenaming ? null : profile.id);
                          setRenameValue(profile.name);
                          setError(null);
                        }}
                      >
                        Rename
                      </button>
                      {!profile.isBuiltinDefault && !profile.isActive ? (
                        <button
                          type="button"
                          className="btn btn-sm btn-danger"
                          aria-label={`Delete ${profile.name}`}
                          disabled={busy}
                          onClick={() => {
                            setRenamingId(null);
                            setConfirmDeleteId(isConfirmingDelete ? null : profile.id);
                            setDeleteFiles(false);
                            setError(null);
                          }}
                        >
                          <Trash2 size={ICON_SIZE.xs} aria-hidden="true" />
                          Delete
                        </button>
                      ) : null}
                    </span>
                  </div>

                  {isRenaming ? (
                    <div className="settings-inline-panel">
                      <label className="settings-field settings-field-row">
                        <span>New name for {profile.name}</span>
                        <input
                          type="text"
                          value={renameValue}
                          onChange={(event) => setRenameValue(event.target.value)}
                          disabled={busy}
                        />
                      </label>
                      <div className="settings-row">
                        <button
                          type="button"
                          className="btn btn-sm"
                          disabled={busy}
                          onClick={() => handleSaveRename(profile.id)}
                        >
                          Save Name
                        </button>
                        <button
                          type="button"
                          className="btn btn-sm"
                          disabled={busy}
                          onClick={() => {
                            setRenamingId(null);
                            setRenameValue("");
                          }}
                        >
                          Cancel
                        </button>
                      </div>
                    </div>
                  ) : null}

                  {isConfirmingDelete ? (
                    <div className="settings-inline-confirm" role="region" aria-label={`Delete ${profile.name}`}>
                      <p>
                        Remove <strong>{profile.name}</strong> from the profile list?
                      </p>
                      <label className="settings-toggle">
                        <input
                          type="checkbox"
                          checked={deleteFiles}
                          onChange={(event) => setDeleteFiles(event.target.checked)}
                          disabled={busy}
                        />
                        <span>Also delete the profile folder and stored credentials from disk</span>
                      </label>
                      <div className="settings-row">
                        <button
                          type="button"
                          className="btn btn-sm btn-danger"
                          disabled={busy}
                          onClick={() => handleDelete(profile)}
                        >
                          Confirm Delete
                        </button>
                        <button
                          type="button"
                          className="btn btn-sm"
                          disabled={busy}
                          onClick={() => {
                            setConfirmDeleteId(null);
                            setDeleteFiles(false);
                          }}
                        >
                          Cancel
                        </button>
                      </div>
                    </div>
                  ) : null}
                </li>
              );
            })}
          </ul>
        </>
      ) : null}

      <h3>Create Profile</h3>
      <form onSubmit={handleCreate}>
        <label className="settings-field settings-field-row">
          <span>Profile Name</span>
          <input
            type="text"
            placeholder="e.g. Demo Video"
            value={newName}
            onChange={(event) => setNewName(event.target.value)}
            disabled={busy}
          />
        </label>
        <div className="settings-field settings-field-row">
          <span>Storage Location</span>
          <div className="settings-row">
            <span className="settings-hint">{customPath ?? "Default profile folder"}</span>
            <button
              type="button"
              className="btn btn-sm"
              disabled={busy}
              onClick={handleChooseFolder}
            >
              Choose Folder…
            </button>
            {customPath ? (
              <button
                type="button"
                className="btn btn-sm"
                disabled={busy}
                onClick={() => setCustomPath(null)}
              >
                Use Default Location
              </button>
            ) : null}
          </div>
        </div>
        <button type="submit" className="btn settings-field-offset" disabled={busy || !newName.trim()}>
          <Plus size={ICON_SIZE.xs} aria-hidden="true" />
          Create Profile
        </button>
      </form>

      {status ? (
        <p className="settings-hint" role="status">
          {status}
        </p>
      ) : null}
      {error ? (
        <p className="form-error" role="alert">
          {error}
        </p>
      ) : null}
    </section>
  );
}
