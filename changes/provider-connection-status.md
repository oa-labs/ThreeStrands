### Fixed
- In **Settings → AI → Providers**, provider cards now show **API key saved** until a connection test succeeds, switching to **Connection verified** or **Connection failed** based on the test result instead of showing a checkmark while the key is failing.
- Testing a connection for Fireworks, OpenAI, or Anthropic in **Settings → AI → Providers** now verifies the API key directly against the provider's authenticated model list instead of depending on a hardcoded chat model ID, fixing false `404 Not Found` errors on valid Fireworks keys.
