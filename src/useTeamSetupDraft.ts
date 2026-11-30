import { useState } from "react";
import type { CreateManagedOrgChannelRequest } from "./domain";
import type { GoogleOAuthClientsState } from "./settingsPanelTypes";
import { useSettingsOperation } from "./settingsOperations";

export type TeamSetupDraft = ReturnType<typeof useTeamSetupDraft>;

export function useTeamSetupDraft(
  create: GoogleOAuthClientsState["createManagedChannel"],
  pickLogo: GoogleOAuthClientsState["pickOrganizationLogo"],
) {
  // The form can contain access credentials. Keep the draft in app memory.
  const [draft, setDraft] = useState<CreateManagedOrgChannelRequest | null>(null);
  const [savedName, setSavedName] = useState<string | null>(null);
  const { busy, pending, error, errorKey, runFor, setError } = useSettingsOperation();

  function update(values: Partial<CreateManagedOrgChannelRequest>) {
    setDraft((current) => current ? { ...current, ...values } : current);
  }

  return {
    draft, savedName, busy, pending, error, errorKey,
    open(orgId?: string) {
      setError(null);
      setSavedName(null);
      setDraft({ orgId, orgName: "", sourceKind: "https", encrypted: true, clientIds: [], s3Region: "auto" });
    },
    update,
    close() {
      setError(null);
      setDraft(null);
    },
    chooseLogo: pickLogo ? () => runFor("logo", async () => {
      const logoPngBase64 = await pickLogo();
      if (logoPngBase64) update({ logoPngBase64 });
    }) : undefined,
    save() {
      if (!draft || !create || busy || (!draft.orgId && !draft.orgName.trim())) return;
      const { orgId, orgName, sourceKind, encrypted, clientIds, logoPngBase64 } = draft;
      const request = { orgId, orgName, sourceKind, encrypted, clientIds, logoPngBase64 };
      runFor("save", async () => {
        const saved = await create({
          ...request,
          ...(sourceKind === "https" ? {
            httpsUrl: draft.httpsUrl,
            httpsBearerToken: draft.httpsBearerToken?.trim() ? draft.httpsBearerToken : undefined,
          } : sourceKind === "folder" ? {
            folderPath: draft.folderPath,
          } : {
            s3Endpoint: draft.s3Endpoint,
            s3Region: draft.s3Region,
            s3Bucket: draft.s3Bucket,
            s3Prefix: draft.s3Prefix,
            s3AccessKeyId: draft.s3AccessKeyId,
            s3SecretAccessKey: draft.s3SecretAccessKey,
          }),
        });
        setSavedName(saved.orgName);
        setDraft(null);
      });
    },
  };
}
