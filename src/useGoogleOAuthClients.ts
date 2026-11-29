import { useCallback, useEffect, useState } from "react";
import { mailClient } from "./data/client";
import type { GoogleOAuthClientSummary } from "./domain";
import { logBackgroundFailure } from "./errors";

export function useGoogleOAuthClients(settingsOpen = true) {
  const [clients, setClients] = useState<GoogleOAuthClientSummary[]>([]);

  const refresh = useCallback(async () => {
    const next = await mailClient.listGoogleOAuthClients();
    setClients(next);
    return next;
  }, []);

  useEffect(() => {
    if (!settingsOpen) return;
    void refresh().catch(logBackgroundFailure("Google OAuth client listing"));
  }, [settingsOpen, refresh]);

  const pickFile = useCallback(() => mailClient.pickGoogleOAuthClientFile(), []);

  const saveStaged = useCallback(async (displayName: string) => {
    const saved = await mailClient.saveStagedGoogleOAuthClient(displayName);
    await refresh();
    return saved;
  }, [refresh]);

  const cancelStaged = useCallback(() => mailClient.cancelStagedGoogleOAuthClient(), []);

  const rename = useCallback(async (clientId: string, displayName: string) => {
    const updated = await mailClient.renameGoogleOAuthClient(clientId, displayName);
    await refresh();
    return updated;
  }, [refresh]);

  const remove = useCallback(async (clientId: string) => {
    await mailClient.deleteGoogleOAuthClient(clientId);
    await refresh();
  }, [refresh]);

  return {
    clients,
    refresh,
    pickFile,
    saveStaged,
    cancelStaged,
    rename,
    remove,
  };
}
