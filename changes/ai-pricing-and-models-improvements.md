### Improved
- Store AI model prices in the app database so background features such as **Inbox Assistants** always use your saved prices without relying on the settings screen.
- Automatically refresh listed model prices for your active provider (OpenRouter, Straitly, or a custom endpoint) once a day at startup and after syncing or importing settings, and fetch available models from custom endpoints when a URL is configured.
- Track prompt-cache read and write tokens separately so usage totals and daily budget costs reflect cached input pricing more accurately.
- Scope custom endpoint prices to each configured endpoint so two endpoints with the same model name keep separate prices.
- Show compact per-million-token prices (or **Free**) directly inside the model picker, remember your last selected models per provider, and prefill the active default **Reasoning Model** instead of leaving the field blank.
- Show an inline warning beside **Daily AI Budget (USD)** naming any active model that still needs prices, and add a **Reset to Provider Price** button when overriding a provider's listed price.

### Fixed
- Fill model price inputs automatically in **Settings → AI Features → Models & Features** when listed catalog prices finish loading after the panel opens.
