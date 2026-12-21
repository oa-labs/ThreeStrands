#!/bin/sh
# Regenerate the public S/MIME test fixtures in this directory.
#
# Uses the system `openssl` (LibreSSL 3.3.6 on macOS) to build a small
# test chain (root CA -> intermediate CA -> leaves), sign detached and
# opaque messages, and assemble .eml files with python3.
#
# PRIVATE KEYS ARE GENERATED IN A TEMPORARY DIRECTORY THAT IS DELETED
# WHEN THIS SCRIPT EXITS. Never commit a generated key: only the public
# certificates (*.pem) and signed/encrypted messages (*.eml) written to
# this directory may be committed. The trap below removes the work
# directory on success and on failure alike.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/threestrands-smime-fixtures.XXXXXX")
trap 'rm -rf "$work"' EXIT INT TERM

cd "$work"
printf '%s\n' "All intermediate files (including private keys) are in $work" >&2

# --- Chain: root CA -> intermediate CA -----------------------------------
openssl req -x509 -newkey rsa:2048 -keyout root.key -out root.pem -days 36500 -nodes \
  -subj "/CN=ThreeStrands Test Root CA/O=ThreeStrands Fixtures" \
  -addext "basicConstraints=critical,CA:true" \
  -addext "keyUsage=critical,keyCertSign,cRLSign" \
  -addext "subjectKeyIdentifier=hash"

cat > int.ext <<'EOF'
basicConstraints=critical,CA:true,pathlen:0
keyUsage=critical,keyCertSign,cRLSign
subjectKeyIdentifier=hash
authorityKeyIdentifier=keyid:always
EOF
openssl req -newkey rsa:2048 -keyout int.key -out int.csr -nodes \
  -subj "/CN=ThreeStrands Test Intermediate CA/O=ThreeStrands Fixtures"
openssl x509 -req -in int.csr -CA root.pem -CAkey root.key -CAcreateserial \
  -out int.pem -days 36500 -extfile int.ext

cat > leaf.ext <<'EOF'
basicConstraints=critical,CA:false
keyUsage=critical,digitalSignature,nonRepudiation
extendedKeyUsage=emailProtection
subjectAltName=email:alice@example.com
subjectKeyIdentifier=hash
authorityKeyIdentifier=keyid:always
EOF
openssl req -newkey rsa:2048 -keyout leaf.key -out leaf.csr -nodes \
  -subj "/CN=Alice Example/O=ThreeStrands Fixtures/emailAddress=alice@example.com"
openssl x509 -req -in leaf.csr -CA int.pem -CAkey int.key -CAcreateserial \
  -out leaf.pem -days 36500 -extfile leaf.ext

# TLS-server-only leaf: correct SAN, wrong EKU for S/MIME.
cat > leaf-tls.ext <<'EOF'
basicConstraints=critical,CA:false
keyUsage=critical,digitalSignature
extendedKeyUsage=serverAuth
subjectAltName=email:alice@example.com
subjectKeyIdentifier=hash
authorityKeyIdentifier=keyid:always
EOF
openssl req -newkey rsa:2048 -keyout leaf-tls.key -out leaf-tls.csr -nodes \
  -subj "/CN=Alice Example/O=ThreeStrands Fixtures/emailAddress=alice@example.com"
openssl x509 -req -in leaf-tls.csr -CA int.pem -CAkey int.key -CAcreateserial \
  -out leaf-tls.pem -days 36500 -extfile leaf-tls.ext

# ECDSA P-256 leaf with the same S/MIME extensions.
# Named-curve encoding: RFC 5480 forbids explicit curve parameters, and the
# verifier refuses them (see detached-ec-explicit-params.eml).
openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -pkeyopt ec_param_enc:named_curve \
  -keyout leaf-ec.key -out leaf-ec.csr -nodes \
  -subj "/CN=Alice Example/O=ThreeStrands Fixtures/emailAddress=alice@example.com"
openssl x509 -req -in leaf-ec.csr -CA int.pem -CAkey int.key -CAcreateserial \
  -out leaf-ec.pem -days 36500 -extfile leaf.ext

# Weak RSA 1024-bit leaf: valid signature, must be flagged WeakAlgorithm.
openssl req -newkey rsa:1024 -keyout leaf-1024.key -out leaf-1024.csr -nodes \
  -subj "/CN=Alice Example/O=ThreeStrands Fixtures/emailAddress=alice@example.com"
openssl x509 -req -in leaf-1024.csr -CA int.pem -CAkey int.key -CAcreateserial \
  -out leaf-1024.pem -days 36500 -extfile leaf.ext

cat int.pem root.pem > chain.pem

# --- Signed/encrypted payloads --------------------------------------------
# Detached content: the exact MIME entity bytes that get signed. No
# trailing CRLF: the CRLF before the next MIME delimiter belongs to the
# delimiter, not to this content (RFC 1847).
printf 'Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 7bit\r\n\r\nHello from the signed fixture.\r\nSecond line.' > inner.txt

openssl cms -sign -binary -md sha256 -in inner.txt \
  -signer leaf.pem -inkey leaf.key -certfile chain.pem \
  -outform DER -out detached-rsa.der
openssl cms -sign -binary -md sha256 -in inner.txt \
  -signer leaf-ec.pem -inkey leaf-ec.key -certfile chain.pem \
  -outform DER -out detached-ec.der
openssl cms -sign -binary -md sha256 -in inner.txt \
  -signer leaf-tls.pem -inkey leaf-tls.key -certfile chain.pem \
  -outform DER -out detached-tls.der
openssl cms -sign -binary -md sha256 -in inner.txt \
  -signer leaf-1024.pem -inkey leaf-1024.key -certfile chain.pem \
  -outform DER -out detached-rsa1024.der

# Opaque content: a complete inner RFC 5322 message.
printf 'From: Alice Example <alice@example.com>\r\nTo: Bob Example <bob@example.com>\r\nSubject: Opaque S/MIME fixture\r\nDate: Thu, 01 Jan 2026 12:00:00 +0000\r\nMessage-ID: <opaque-rsa@fixtures.threestrands.invalid>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary="three-strands-inner-boundary"\r\n\r\n--three-strands-inner-boundary\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 7bit\r\n\r\nOpaque plain body.\r\n--three-strands-inner-boundary\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: 7bit\r\n\r\n<p>Opaque <b>html</b> body.</p>\r\n--three-strands-inner-boundary--\r\n' > opaque-inner.eml

openssl cms -sign -binary -nodetach -md sha256 -in opaque-inner.eml \
  -signer leaf.pem -inkey leaf.key -certfile chain.pem \
  -outform DER -out opaque-rsa.der

printf 'Secret fixture body.\r\n' > plain.txt
openssl cms -encrypt -binary -aes256 -in plain.txt -recip leaf.pem \
  -outform DER -out enveloped.der

# Sanity-check what we just made before copying anything public out.
openssl cms -verify -binary -inform DER -in detached-rsa.der \
  -content inner.txt -CAfile root.pem -out /dev/null
openssl cms -verify -binary -inform DER -in opaque-rsa.der \
  -CAfile root.pem -out /dev/null

# --- Assemble .eml files and copy public artifacts ------------------------
HERE="$here" WORK="$work" python3 - <<'PYEOF'
import base64
import os
import shutil

here = os.environ["HERE"]
work = os.environ["WORK"]


def read(name):
    with open(os.path.join(work, name), "rb") as fh:
        return fh.read()


def b64_wrapped(data):
    encoded = base64.b64encode(data).decode("ascii")
    return "\r\n".join(
        encoded[i : i + 64] for i in range(0, len(encoded), 64)
    ).encode("ascii")


def write_eml(name, data):
    with open(os.path.join(here, name), "wb") as fh:
        fh.write(data)


def headers(subject, message_id):
    return (
        "From: Alice Example <alice@example.com>\r\n"
        "To: Bob Example <bob@example.com>\r\n"
        f"Subject: {subject}\r\n"
        "Date: Thu, 01 Jan 2026 12:00:00 +0000\r\n"
        f"Message-ID: {message_id}\r\n"
        "MIME-Version: 1.0\r\n"
    ).encode("ascii")


def detached(name, der_name, subject, message_id):
    inner = read("inner.txt")
    boundary = b"three-strands-fixture-boundary"
    data = (
        headers(subject, message_id)
        + b'Content-Type: multipart/signed; protocol="application/pkcs7-signature"; '
          b'micalg=sha-256; boundary="three-strands-fixture-boundary"\r\n'
        + b"\r\n--" + boundary + b"\r\n"
        + inner
        + b"\r\n--" + boundary + b"\r\n"
        + b'Content-Type: application/pkcs7-signature; name="smime.p7s"\r\n'
        + b"Content-Transfer-Encoding: base64\r\n"
        + b'Content-Disposition: attachment; filename="smime.p7s"\r\n'
        + b"\r\n"
        + b64_wrapped(read(der_name))
        + b"\r\n--" + boundary + b"--\r\n"
    )
    write_eml(name, data)


detached("detached-rsa.eml", "detached-rsa.der",
         "Detached S/MIME fixture", "<detached-rsa@fixtures.threestrands.invalid>")
detached("detached-ec-p256.eml", "detached-ec.der",
         "Detached S/MIME EC fixture", "<detached-ec@fixtures.threestrands.invalid>")
detached("detached-tls-eku.eml", "detached-tls.der",
         "Detached S/MIME TLS-EKU fixture", "<detached-tls@fixtures.threestrands.invalid>")
detached("detached-rsa1024.eml", "detached-rsa1024.der",
         "Detached S/MIME RSA-1024 fixture", "<detached-rsa1024@fixtures.threestrands.invalid>")

opaque = (
    headers("Opaque S/MIME fixture", "<opaque-rsa@fixtures.threestrands.invalid>")
    + b'Content-Type: application/pkcs7-mime; smime-type=signed-data; name="smime.p7m"\r\n'
    + b"Content-Transfer-Encoding: base64\r\n"
    + b'Content-Disposition: attachment; filename="smime.p7m"\r\n'
    + b"\r\n"
    + b64_wrapped(read("opaque-rsa.der"))
    + b"\r\n"
)
write_eml("opaque-rsa.eml", opaque)

enveloped = (
    headers("Encrypted S/MIME fixture", "<enveloped@fixtures.threestrands.invalid>")
    + b'Content-Type: application/pkcs7-mime; smime-type=enveloped-data; name="smime.p7m"\r\n'
    + b"Content-Transfer-Encoding: base64\r\n"
    + b'Content-Disposition: attachment; filename="smime.p7m"\r\n'
    + b"\r\n"
    + b64_wrapped(read("enveloped.der"))
    + b"\r\n"
)
write_eml("enveloped.eml", enveloped)

for src, dst in [
    ("root.pem", "test-root-ca.pem"),
    ("int.pem", "test-intermediate-ca.pem"),
    ("leaf.pem", "test-leaf.pem"),
    ("leaf-ec.pem", "test-leaf-ec.pem"),
    ("leaf-tls.pem", "test-leaf-tls.pem"),
    ("leaf-1024.pem", "test-leaf-1024.pem"),
]:
    shutil.copyfile(os.path.join(work, src), os.path.join(here, dst))
PYEOF

printf '%s\n' "Wrote public fixtures to $here (private keys stayed in $work and are now deleted)." >&2
