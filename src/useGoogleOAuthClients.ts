import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { mailClient } from "./data/client";
import type {
  CreateManagedOrgChannelRequest,
  GoogleOAuthClientSummary,
  ManagedOrgChannelSummary,
  OrgSubscriptionSummary,
} from "./domain";
import { logBackgroundFailure } from "./errors";

export function useGoogleOAuthClients(settingsOpen = true) {
  const [clients, setClients] = useState<GoogleOAuthClientSummary[]>([]);
  const [subscriptions, setSubscriptions] = useState<OrgSubscriptionSummary[]>([]);
  const [managedChannels, setManagedChannels] = useState<ManagedOrgChannelSummary[]>([]);

  const refresh = useCallback(async () => {
    const [nextClients, nextSubs, nextManaged] = await Promise.all([
      mailClient.listGoogleOAuthClients(),
      mailClient.listOrgSubscriptions(),
      mailClient.listManagedOrgChannels(),
    ]);
    setClients(nextClients);
    setSubscriptions(nextSubs);
    setManagedChannels(nextManaged);
    return nextClients;
  }, []);

  useEffect(() => {
    if (!settingsOpen) return;
    void refresh().catch(logBackgroundFailure("Google OAuth client listing"));
  }, [settingsOpen, refresh]);

  useEffect(() => {
    let listening = true;
    let stop: (() => void) | undefined;
    void listen("google-oauth-clients-changed", () => {
      void refresh().catch(logBackgroundFailure("Google OAuth client update"));
    })
      .then((unlisten) => {
        if (listening) stop = unlisten;
        else unlisten();
      })
      .catch(logBackgroundFailure("Google OAuth client listener"));
    return () => {
      listening = false;
      stop?.();
    };
  }, [refresh]);

  const pickFile = useCallback(() => mailClient.pickGoogleOAuthClientFile(), []);

  const stageOrgCode = useCallback(
    (code: string) => mailClient.stageGoogleOAuthOrgCode(code),
    [],
  );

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

  const exportOrgCode = useCallback(
    (clientId: string, orgName?: string) => mailClient.exportGoogleOAuthOrgCode(clientId, orgName),
    [],
  );

  const pollSubscription = useCallback(async (orgId: string) => {
    const updated = await mailClient.pollOrgSubscriptionNow(orgId);
    await refresh();
    return updated;
  }, [refresh]);

  const unsubscribe = useCallback(async (orgId: string) => {
    await mailClient.unsubscribeOrgChannel(orgId);
    await refresh();
  }, [refresh]);

  const createManagedChannel = useCallback(async (request: CreateManagedOrgChannelRequest) => {
    const created = await mailClient.createManagedOrgChannel(request);
    await refresh();
    return created;
  }, [refresh]);

  const publishManagedChannel = useCallback(
    async (orgId: string, clientIds?: string[], rotateSigningKey = false) => {
      const result = await mailClient.publishManagedOrgChannel(orgId, clientIds, rotateSigningKey);
      await refresh();
      return result;
    },
    [refresh],
  );

  const exportManagedJoinCode = useCallback(
    (orgId: string, includeInlineOAuth: boolean) =>
      mailClient.exportManagedOrgJoinCode(orgId, includeInlineOAuth),
    [],
  );

  const deleteManagedChannel = useCallback(async (orgId: string) => {
    await mailClient.deleteManagedOrgChannel(orgId);
    await refresh();
  }, [refresh]);

  return {
    clients,
    subscriptions,
    managedChannels,
    refresh,
    pickFile,
    stageOrgCode,
    saveStaged,
    cancelStaged,
    rename,
    remove,
    exportOrgCode,
    pollSubscription,
    unsubscribe,
    createManagedChannel,
    publishManagedChannel,
    exportManagedJoinCode,
    deleteManagedChannel,
  };
}
