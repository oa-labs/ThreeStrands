# ThreeStrands Organization Join Code Format (`TSORG1-` / `TSORG2-`)

A `TSORG1-` or `TSORG2-` organization join code distributes an organization's shared Google Cloud Desktop OAuth client (and optionally a live, admin-signed read-only organization channel) so employees can onboard onto ThreeStrands with one paste or QR scan, while keeping their personal replicated sync group (`TSJOIN1-`) completely separate.

## Why a One-Way Organization Format Exists

ThreeStrands personal replicated sync (`TSJOIN1-`) is peer-to-peer multi-writer: every enrolled device receives write credentials for shared connectors and can enroll new devices or mutate tasks, notes, drafts, and snippets across devices.

An organization distribution channel has the opposite trust shape:

- **One writer (IT / admin), many read-only readers (employees):** Employees should never receive write access to an organization bucket or be able to overwrite organization-wide OAuth or settings configuration.
- **No cross-user account mixing:** Users keep their personal accounts, synced tasks/notes, and personal multi-device sync groups independent of any organization(s) they belong to.
- **Progressive adoption across two tiers:** Organizations can share a zero-infrastructure Tier-1 static code today while forward-compatible fields reserve clean Tier-2 support for admin-signed polling channels and organization-wide settings later.

## Text and Binary Wire Framing

`TSORG1-` uses the same canonical DAG-CBOR + checksum framing as `TSJOIN1-`:

```text
TSORG1- + base64url_nopad( canonical_dag_cbor(OrgJoinCode) || SHA-256(cbor)[0..4] )
```

- **Prefix family:** `TSORG` + `<u16>-` (`ORG_CODE_PREFIX = "TSORG1-"`, `ORG_CODE_VERSION = 1` for Tier-1 static codes and legacy v1 channels; `ORG_CODE_PREFIX_V2 = "TSORG2-"`, `ORG_CODE_VERSION_V2 = 2` for hybrid Ed25519 + ML-DSA-65 channels).
- **Encoding:** Canonical DAG-CBOR (keys sorted deterministically per RFC 8949 / IPLD DAG-CBOR), followed by the first 4 bytes of `SHA-256(cbor)`, encoded with URL-safe base64 without padding (`URL_SAFE_NO_PAD`).
- **Whitespace tolerance:** All Unicode whitespace and line breaks anywhere in the pasted string are stripped before decoding so email and chat line wrapping never breaks a code.
- **Deterministic error classification:**
  1. Compact text length exceeds `MAX_ORG_CODE_CHARS` (`32768`) → `TooLong`
  2. Prefix matches `TSORG<N>-` with `N > 2` → `NewerVersion`
  3. Prefix does not start with `TSORG1-` or `TSORG2-` → `NotAnOrgCode`
  4. Invalid base64url, payload `<= 4` bytes, or 4-byte SHA-256 checksum mismatch → `Incomplete`
  5. Inner `VersionProbe { version: u16 }` has `version > 2` → `NewerVersion`
  6. Inner `version` does not match prefix version (`1` for `TSORG1-`, `2` for `TSORG2-`) → `Malformed`
  7. Invalid CBOR or failed field validation → `Malformed` / `LimitExceeded`

## `OrgJoinCode` CBOR Schema (v1)

All structs omit `None` and empty `Vec` fields during serialization (`#[serde(default, skip_serializing_if = ...)]`) and **must not** use `#[serde(deny_unknown_fields)]`, so later `1.x` releases can add optional fields without breaking earlier v1 decoders.

### `OrgJoinCode`

| Field | Type | Required | Description |
|---|---|---|---|
| `version` | `u16` | Yes | Format version, always `1` for `TSORG1-`. |
| `org_id` | `bytes(16)` | Yes | Random 16-byte stable organization identifier. Prevents duplicate imports on update and binds Tier-2 signatures/AEAD AAD to this org. |
| `org_name` | `string` | Yes | Human-readable organization name shown in confirmation UI (`1..=80` chars, trimmed, no control chars). |
| `google_oauth` | `OrgGoogleOAuth` | Optional | Tier-1 (or Tier-2 bootstrap) Google Cloud Desktop OAuth client credentials. |
| `channel` | `OrgChannel` | Optional | Tier-2 read-only signed organization channel configuration. Omitted in Tier-1 static codes. |

Invariant: **at least one** of `google_oauth` or `channel` must be present.

### `OrgGoogleOAuth`

| Field | Type | Required | Description |
|---|---|---|---|
| `client_id` | `string` | Yes | Google Desktop app `installed.client_id` (`1..=512` chars, no whitespace or control chars). |
| `client_secret` | `string` | Yes | Google Desktop app `installed.client_secret` (`1..=512` chars, no whitespace or control chars; redacted in `Debug`). |
| `project_id` | `string` | Optional | Google Cloud `project_id` display hint (`1..=128` chars, trimmed, no control chars). |
| `display_name` | `string` | Optional | Optional OAuth client label override; defaults to `org_name` (`1..=80` chars, trimmed, no control chars). |
| `domains` | `string[]` | Optional (omitted when empty) | Optional Workspace domain hints (`0..=16` entries, each `<= 253` lowercase ASCII hostname chars) for UX pre-selection only. |

### `OrgChannel` (Tier 2)

| Field | Type | Required | Description |
|---|---|---|---|
| `verify_key` | `bytes(32)` | Yes | Ed25519 verifying public key pinning trust to the org administrator. |
| `mldsa_verify_key_hash` | `bytes(32)` | Required for `TSORG2-`, forbidden for `TSORG1-` | Domain-separated `SHA-256(b"threestrands/org-channel/mldsa65-key-hash/v2" \|\| mldsa_verify_key)` pinning the admin's ML-DSA-65 verifying key without bloating the QR code. |
| `read_key` | `bytes(32)` | Optional | Symmetric root key for decrypting E2EE hosted manifests (`None` = signed plaintext manifest; redacted in `Debug`). |
| `sources` | `OrgSource[]` | Yes | `1..=4` read-only manifest locations (mirrors `JoinConnector` transport neutrality). |
| `poll_interval_secs` | `u32` | Optional | Non-zero advisory polling interval; clients clamp locally (e.g., 15 minutes to 7 days). |

### `OrgSource`

| Field | Type | Required | Description |
|---|---|---|---|
| `kind` | `string` | Yes | Transport identifier (`1..=32` bytes, no whitespace or control chars, e.g. `"https"`, `"s3"`, `"folder"`). |
| `config_json` | `string` | Yes | Non-secret JSON locator (`<= 4 KiB`). |
| `secrets_json` | `string` | Optional | Read-only credential JSON (`<= 8 KiB`, redacted in `Debug`). |

## Numeric Limits

All protocol bounds are enforced in `crates/sync-envelope/src/limits.rs`:

| Constant | Limit |
|---|---|
| `MAX_ORG_CODE_CHARS` | `32 * 1024` (after whitespace removal) |
| `ORG_ID_LEN` | `16` bytes |
| `ORG_VERIFY_KEY_LEN` | `32` bytes |
| `ORG_READ_KEY_LEN` | `32` bytes |
| `MAX_ORG_NAME_CHARS` | `80` characters |
| `MAX_ORG_CREDENTIAL_FIELD_CHARS` | `512` characters |
| `MAX_ORG_PROJECT_ID_CHARS` | `128` characters |
| `MAX_ORG_DOMAINS` | `16` domains |
| `MAX_ORG_DOMAIN_CHARS` | `253` ASCII characters per domain |
| `MAX_ORG_SOURCES` | `4` sources |
| `MAX_ORG_SOURCE_KIND_BYTES` | `32` bytes |
| `MAX_ORG_SOURCE_CONFIG_BYTES` | `4 * 1024` bytes |
| `MAX_ORG_SOURCE_SECRETS_BYTES` | `8 * 1024` bytes |
| `MAX_ORG_MANIFEST_ENVELOPE_BYTES` | `256 * 1024` bytes |
| `MAX_ORG_MANIFEST_OAUTH_CLIENTS` | `8` Google OAuth clients |
| `MAX_ORG_LOGO_PNG_BYTES` | `128 * 1024` bytes |

## Security Invariants

1. **No OAuth endpoint overrides:** `OrgGoogleOAuth` intentionally carries no `auth_uri`, `token_uri`, or `redirect_uris`. Google OAuth endpoints and loopback PKCE handling remain hardcoded in ThreeStrands (`src-tauri/src/auth.rs`).
2. **Native secret isolation:** Importing a `TSORG1-` code stages credentials natively in `AppState::staged_oauth_client` and saves `client_secret` straight to the OS keychain on confirmation. Neither `client_secret` nor raw code secrets are returned to the WebView during import, and `Debug` implementations redact `client_secret`, `read_key`, and `secrets_json` as `"<redacted>"`.
3. **Device-local storage:** Just like JSON-imported OAuth clients, `TSORG1-`-imported OAuth clients stay device-local (excluded from personal replicated sync and encrypted settings exports).
4. **Scoped future Tier-2 org settings:** Any future Tier-2 settings carried in org manifests must be scoped to that organization (e.g., defaults for accounts using that org's OAuth client/domain or opt-in templates) and must never silently modify personal accounts or sensitive endpoints (AI providers, network proxies, OAuth endpoints) without explicit user approval.

## Forward-Compatibility Matrix (Tier 1 vs. Tier 2)

| Payload contents | Tier-1 build behavior | Tier-2 build behavior |
|---|---|---|
| `google_oauth: Some`, `channel: None` | Imports Google Desktop OAuth client after user confirmation. | Imports Google Desktop OAuth client (static org). |
| `google_oauth: Some`, `channel: Some` | Validates `channel`, stages `google_oauth`, and notifies the user that automatic org updates require a newer ThreeStrands build. | Imports `google_oauth` and subscribes to `channel` for background updates. |
| `google_oauth: None`, `channel: Some` | Decodes cleanly, rejects staging with an explicit update-required message (not "damaged"). | Subscribes to `channel` and fetches initial signed manifest immediately. |

## Companion Tier-2 Wire Formats (`OrgManifestEnvelope` / `OrgManifestEnvelopeV2`)

Tier-2 live organization channels pair `OrgChannel` in `TSORG1-` / `TSORG2-` with fetched signed manifests:

```text
OrgManifestEnvelope (v1, legacy TSORG1-) = canonical_dag_cbor({
  version: u16,         // 1
  org_id: bytes(16),    // must equal OrgJoinCode.org_id
  revision: u64,        // strictly monotonic (reject <= last applied)
  encrypted: bool,      // false = canonical OrgManifest CBOR; true = XNonce(24 B) || AEAD
  payload: bytes,       // raw manifest CBOR or ciphertext
  signature: bytes(64), // Ed25519 signature under OrgChannel.verify_key
})

OrgManifestEnvelopeV2 (v2, hybrid TSORG2-) = canonical_dag_cbor({
  version: u16,             // 2
  org_id: bytes(16),        // must equal OrgJoinCode.org_id
  revision: u64,            // strictly monotonic (reject <= last applied)
  encrypted: bool,          // false = canonical OrgManifest CBOR; true = XNonce(24 B) || AEAD
  mldsa_verify_key: bytes(1952), // must hash to pinned OrgChannel.mldsa_verify_key_hash
  payload: bytes,           // raw manifest CBOR or ciphertext
  signature: bytes(3373),   // HybridSignature: ed25519(64) || mldsa65(3309)
})
```

- **Encrypt-then-Sign:** Signatures are verified against the exact raw envelope fields **before** rollback checks, decryption, or CBOR decoding (`MANIFEST_SIGNATURE_DOMAIN = b"threestrands/org-channel/manifest-signature/v1"` for v1; `MANIFEST_SIGNATURE_DOMAIN_V2 = b"threestrands/org-channel/manifest-signature/v2"` covering `mldsa_verify_key` as well for v2). In v2, **both** Ed25519 and ML-DSA-65 must verify and `org_mldsa_verify_key_hash(mldsa_verify_key)` must match the pinned hash.
- **No downgrade:** A v2 subscription (`mldsa_verify_key_hash_hex IS NOT NULL`) calls `open_org_manifest_v2` exclusively and refuses v1 manifest envelopes as well as re-imports of `TSORG1-` codes that omit `mldsa_verify_key_hash`. New managed channels created on this build generate both Ed25519 and ML-DSA-65 keys (storing `admin:{org_id}:mldsa_seed` in the OS keychain) and export `TSORG2-` codes.
- **Per-revision AEAD key & AAD (when `encrypted == true`):**
  - Key: `HKDF-SHA256(ikm = read_key, info = b"threestrands/org-channel/aead-key/v1" || org_id || revision.to_be_bytes())` (`XChaCha20Poly1305`)
  - AAD: `b"threestrands/org-channel/aead-aad/v1" || org_id || revision.to_be_bytes()`
- **Key rotation:** Inside `OrgManifest`, `next_verify_key: Option<bytes(32)>` (v1) or the paired `next_verify_key` + `next_mldsa_verify_key_hash: Option<bytes(32)>` (v2 — both must be present or both absent) lets an administrator publish a signed rollover before retiring the current keys.

## Frozen Vector Contract

Canonical encodings are pinned in `crates/sync-envelope/tests/org_code_vectors.rs`:
- v1: `org_code_v1_static.txt`, `org_code_v1_hybrid.txt`, `org_manifest_v1_plain.hex`, and `org_manifest_v1_encrypted.hex`
- v2: `org_code_v2_hybrid.txt`, `org_manifest_v2_plain.hex`, and `org_manifest_v2_encrypted.hex`

Existing v1 codes and manifests continue decoding identically across future builds; incompatible format changes must bump `ORG_CODE_VERSION` / `ORG_MANIFEST_VERSION` while keeping earlier decoders intact.

### Organization logo

An optional `logo_png` byte string in `OrgManifest` carries a still PNG up to 128 KiB and 512 × 512 pixels. ThreeStrands verifies the signed update before decoding and storing the image. A newer revision without a logo clears the previously shared logo. Earlier readers can ignore the additive field and still apply their supported Google OAuth settings. Joining a channel that only carries organization settings requires a build with Organizations support.

Mail account links are chosen explicitly on each device and are excluded from the join code, signed update, personal replicated sync, and encrypted settings transfer. The published logo only applies to mail accounts linked to that organization.
