import { useCallback, useEffect, useRef, useState } from "react";
import {
  isAiApiKeyConfigured,
  migrateLegacyAiApiKey,
  readAiCustomEndpointId,
  readAiFeatures,
  readAiProvider,
} from "./aiSettings";

/**
 * Which AI features to show. A feature is *enabled* when an AI provider is
 * chosen and its switch is on, and hidden otherwise. It is *available* when
 * an API key is also configured (or not known to be missing); enabled but
 * unavailable features show how to finish setting up instead of their
 * actions. When the key status cannot be checked — for example the keychain
 * is locked — features keep their enabled availability instead of showing
 * setup prompts for a key that may already be saved; native requests still
 * enforce the key and surface the real keychain error on use.
 */
export function useAiAvailability(settingsOpen: boolean) {
  const [aiProviderChosen, setAiProviderChosen] = useState(false);
  const [aiSummaryAvailable, setAiSummaryAvailable] = useState(false);
  const [aiSummaryFeatureEnabled, setAiSummaryFeatureEnabled] = useState(false);
  const [aiProactive, setAiProactive] = useState<{ enabled: boolean; knownSendersOnly: boolean }>({ enabled: false, knownSendersOnly: false });
  const [aiActionFeatureEnabled, setAiActionFeatureEnabled] = useState(false);
  const [aiActionAvailable, setAiActionAvailable] = useState(false);
  const [aiChatFeatureEnabled, setAiChatFeatureEnabled] = useState(false);
  const [aiChatAvailable, setAiChatAvailable] = useState(false);
  const [aiContactFeatureEnabled, setAiContactFeatureEnabled] = useState(false);
  const [aiContactAvailable, setAiContactAvailable] = useState(false);
  const [aiDraftFeatureEnabled, setAiDraftFeatureEnabled] = useState(false);
  const [aiDraftAvailable, setAiDraftAvailable] = useState(false);
  const generation = useRef(0);
  const refreshAiAvailability = useCallback(() => {
    const request = ++generation.current;
    const provider = readAiProvider();
    const features = readAiFeatures();
    const summaryEnabled = provider !== "none" && features.summarize;
    const actionEnabled = provider !== "none" && features.actionExtraction;
    const chatEnabled = provider !== "none" && features.threadChat;
    const contactEnabled = provider !== "none" && features.contactEnrichment;
    const draftEnabled = provider !== "none" && features.draftAssist;
    setAiContactFeatureEnabled(contactEnabled);
    setAiProviderChosen(provider !== "none");
    setAiChatFeatureEnabled(chatEnabled);
    setAiSummaryFeatureEnabled(summaryEnabled);
    setAiProactive({ enabled: features.proactiveBriefs, knownSendersOnly: features.proactiveKnownSendersOnly });
    setAiActionFeatureEnabled(actionEnabled);
    setAiDraftFeatureEnabled(draftEnabled);
    if (!summaryEnabled && !actionEnabled && !chatEnabled && !draftEnabled && !contactEnabled) {
      setAiSummaryAvailable(false);
      setAiActionAvailable(false);
      setAiChatAvailable(false);
      setAiDraftAvailable(false);
      setAiContactAvailable(false);
      return;
    }
    const customEndpointId = provider === "custom" ? readAiCustomEndpointId() : null;
    void migrateLegacyAiApiKey(provider, customEndpointId)
      .then(() => isAiApiKeyConfigured(provider, customEndpointId))
      .then((configured) => {
        if (request !== generation.current) return;
        setAiSummaryAvailable(configured && summaryEnabled);
        setAiActionAvailable(configured && actionEnabled);
        setAiChatAvailable(configured && chatEnabled);
        setAiDraftAvailable(configured && draftEnabled);
        setAiContactAvailable(configured && contactEnabled);
      })
      .catch(() => {
        if (request !== generation.current) return;
        // The key status is unknown (for example a locked keychain), not
        // "no key saved": keep each feature's enabled availability so a
        // failed check never masquerades as a missing key.
        setAiSummaryAvailable(summaryEnabled);
        setAiActionAvailable(actionEnabled);
        setAiChatAvailable(chatEnabled);
        setAiDraftAvailable(draftEnabled);
        setAiContactAvailable(contactEnabled);
      });
  }, []);
  useEffect(() => {
    // Also covers the initial mount, since `settingsOpen` starts `false`.
    if (!settingsOpen) refreshAiAvailability();
    return () => { generation.current += 1; };
  }, [settingsOpen, refreshAiAvailability]);
  return {
    aiProviderChosen, aiSummaryAvailable, aiSummaryFeatureEnabled, aiProactive, aiActionFeatureEnabled, aiContactFeatureEnabled, aiContactAvailable,
    aiActionAvailable, aiChatFeatureEnabled, aiChatAvailable, aiDraftFeatureEnabled, aiDraftAvailable, refreshAiAvailability,
  };
}
