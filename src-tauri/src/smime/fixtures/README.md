# S/MIME test fixtures

Public artifacts only: certificates and signed/encrypted messages.
**Private keys are never committed.** They exist only inside the
temporary directory created by `generate-fixtures.sh`, which deletes
them on exit.

## Regenerating

```sh
sh generate-fixtures.sh
```

Requires the system `openssl` (developed against LibreSSL 3.3.6, as
shipped on macOS) and `python3` for MIME assembly. Regeneration
creates a fresh chain and fresh signatures, so the files will differ
byte-for-byte from the committed ones; validity is 36,500 days from
the generation date. Tests must not hard-code dates from these files —
derive the test instant from the leaf certificate's validity window.

## Chain

`test-root-ca.pem` → `test-intermediate-ca.pem` → leaves. All leaves
name `alice@example.com` (SAN `rfc822Name` plus a subject
`emailAddress` attribute) unless noted.

| File | What it is |
| --- | --- |
| `test-leaf.pem` | RSA 2048 leaf, emailProtection EKU, digitalSignature+nonRepudiation KeyUsage |
| `test-leaf-ec.pem` | ECDSA P-256 leaf, same extensions |
| `test-leaf-tls.pem` | RSA 2048 leaf with **serverAuth-only** EKU (must be rejected for S/MIME) |
| `detached-rsa.eml` | `multipart/signed`, RSA/SHA-256, chain embedded |
| `detached-ec-p256.eml` | `multipart/signed`, ECDSA P-256/SHA-256 |
| `detached-ec-explicit-params.eml` | Like the above, but the leaf key uses explicit EC curve parameters (RFC 5480 forbids them); must be refused as malformed. Not produced by the script: kept from an earlier run that lacked `ec_param_enc:named_curve`. |
| `detached-tls-eku.eml` | `multipart/signed` signed by the TLS-EKU leaf |
| `test-leaf-1024.pem` / `detached-rsa1024.eml` | RSA **1024-bit** leaf and its detached signature (valid signature, must be flagged `WeakAlgorithm`) |
| `opaque-rsa.eml` | `application/pkcs7-mime; smime-type=signed-data` wrapping a `multipart/alternative` inner message |
| `enveloped.eml` | `application/pkcs7-mime; smime-type=enveloped-data` (detection only; decryption is a later phase) |

Expired-certificate behaviour is tested by injecting a `now` after
the leaf's `notAfter` (with an old `signingTime`), rather than with a
committed expired leaf.

Cases LibreSSL cannot produce (RSA-PSS, Ed25519, P-384, SHA-1/MD5
digests, 1024-bit RSA, malformed CMS) are built in test code with
`rcgen` certificates and the `cms`/`der` types; see the tests in
`src-tauri/src/smime/`.
