# Expiring share links for attachments

Status: proposed, 2026-12-14. This document plans implementation; it does not
change application behavior.

## Product contract

Next to **Save** on a received mail attachment, a **Copy Share Link** button
uploads the file to the user's own S3-compatible storage. It then copies a link
to the clipboard that stops working after **three days**. One click, no dialog.

- The notice that follows says **Link copied · expires Thu, Dec 17, 3:00 PM**.
  It also offers **1 day** and **7 days**. Picking one copies a fresh link
  with that lifetime. This step doesn't upload the file again, because signing
  a link happens on the device. A link copied earlier keeps its own expiry
  until the user chooses **Stop Sharing**. The notice itself offers
  **Stop Sharing**, which deletes the stored copy so every link stops working
  at once.
- The recipient's browser downloads the file under its original name. It never
  shows the file inline on the storage host.
- **Stop Sharing** deletes the stored copy, and every link to it stops working
  at once.
- After a link expires, ThreeStrands deletes the stored copy. If the device is
  offline, the copy stays in the bucket a little longer. The link has still
  stopped working, because the expiry is part of the link's signature.
- Executables can't be shared (see [Blocked files](#blocked-files)). The button
  stays visible, but it is disabled, and its description says why.
- Sharing requires an **S3-compatible** publishing destination. **Filebase with
  IPNS** isn't supported, because content on IPFS can't be made to expire.
  With no destination set up, or with Filebase, the button opens **Settings →
  Notes → Publishing** and explains what's needed.

Today's competitors handle this by saving the file to their cloud drive and
then sharing it from there (Gmail → Drive, Outlook → OneDrive, Proton →
Proton Drive). Only some plans let those links expire. Apple Mail Drop expires
its links but only for large files the user sends. Our version takes a single
step from the received attachment, and the link always expires.

## How it works

### Storage and keys

Sharing reuses the note publishing destination's endpoint, bucket and
keychain credentials. It doesn't need a new connector or a second set of
credentials.

Shared files go in a **sibling folder** of the publishing prefix:
`<prefix>-shared-files/<uuid>`. For example, `notes/` for published notes
and `notes-shared-files/` for shared files. The object key is a random UUID
with no file name or extension, so the URL doesn't reveal what the file is.
The file name appears only in `Content-Disposition`.

The folder has to be a sibling, not a subfolder. Published notes live under a
publicly readable prefix. If a shared file were stored under it, anyone could
remove the signature from a link and download the file at its permanent
address, and the expiry would mean nothing. See [Privacy check](#privacy-check).

### Upload

The upload is one signed `PUT` through `S3Transport`, with these headers:

- `Content-Type: application/octet-stream`.
- `Content-Disposition: attachment; filename="<ASCII fallback>";
  filename*=UTF-8''<percent-encoded name>`, following RFC 6266 and RFC 8187.
  The name goes through `attachment_security::normalize_filename` first. The
  ASCII fallback replaces non-ASCII characters, quotes, backslashes and
  control characters with `_`. CR and LF can never reach the header.
- `Cache-Control: private, no-store`, so shared caches don't keep a copy
  after the link expires or after **Stop Sharing**.
- `Content-MD5`, as on the existing publishing uploads.

The signature has to cover these headers. The fake S3 server already rejects
unsigned content metadata, so tests catch any header that isn't signed.
`put_storage_object` gains an optional `content_disposition` argument.

The transport's `MAX_OBJECT_BYTES` (8 MiB) also limits sync reads, so it
stays as it is. Share uploads get their own limit of 25 MiB. That covers the
largest mail attachment the parser keeps (`MAX_ATTACHMENT_BYTES`, 18 MiB) and
the largest note attachment (20 MiB). The limit can't grow beyond what a
single `PUT` can carry without adding multipart upload, which is out of scope
here.

### Link

The link is a presigned SigV4 `GET` made with rusty-s3's `GetObject` signing.
rusty-s3 is already a dependency, so nothing new is added.

- `X-Amz-Expires` is 86 400, 259 200 or 604 800 seconds. Seven days is the
  longest SigV4 allows, so the choices stop there.
- The link carries `response-content-disposition` with the same value as
  the stored header only when the provider needs it. Some providers ignore
  stored metadata and others ignore the query override. The privacy check
  records which one works. When the provider serves the stored header
  unchanged, links leave the override out. That roughly halves their length,
  because the override repeats the file name twice, percent-encoded.
  Otherwise links carry the override. A link with no matching privacy check
  that passed, such as a reissue after the destination changed, carries it
  too.
- The signing time comes from the device clock. A clock that is more than 15
  minutes off already makes the upload fail with `RequestTimeTooSkewed`, so
  once the upload has succeeded, the expiry shown is accurate to within about
  15 minutes.
- Temporary credentials that include a session token are refused for
  sharing. A link signed with them stops working when the session ends, which
  is usually long before the expiry shown. The message tells the user to use
  a long-lived access key.

### Privacy check

The privacy check runs before the first share to a destination. It runs again
whenever the destination or its credentials change, and the result is stored
with the destination. It works on a small test object in the shared-files
folder:

1. Upload the object with the headers above.
2. An unsigned `GET` of its endpoint URL must not succeed. Any 2xx response
   fails the check.
3. If `publicBaseUrl` ends with the publishing prefix, ThreeStrands also
   makes an unsigned `GET` of the matching public address
   (`<publicBaseUrl without prefix>/<prefix>-shared-files/<key>`). This
   catches buckets that are entirely public through a custom domain or an
   `r2.dev` address. Any 2xx response fails the check.
4. A presigned `GET` without the override must succeed and return the same
   bytes. If its `Content-Disposition` is exactly the stored header, links
   for this destination leave the override out. Otherwise a presigned `GET`
   with the override must succeed, return the same bytes, and include
   `Content-Disposition: attachment`. A pass stored before this step learned
   which kind of link to use runs the check again on the next share.
5. Delete the test object.

On failure, the file isn't shared. The message names the step that failed. It
tells the user either to make the shared-files folder private, or that the
provider doesn't support signed links. The shared files are never made public
as a fallback.

Step 3 only covers public addresses that can be worked out from settings
ThreeStrands already has. The setup guide asks users not to make the whole
bucket public.

### Records and cleanup

A new device-local table, `shared_attachment_links`, has these columns:
`id`, `object_key`, `filename`, `size`, `source` (a message and attachment
id, or a note attachment id), `created_at`, `expires_at` (the latest expiry
of any link issued for this upload), and `deleted_at`.

- Sharing the same attachment again while its copy is still stored issues a
  new link for that copy. It doesn't upload the file again.
  `expires_at` is updated to the latest expiry.
- On launch, and then every hour, ThreeStrands deletes the stored copy of any
  row whose `expires_at` has passed and sets `deleted_at`. A failed delete is
  retried on the next run. Rows are kept for 30 days after deletion, so the
  list can show "Expired".
- Changing the publishing destination stops shared links instead of refusing:
  Settings confirms once with the count of stored copies, then the backend
  deletes every copy through the old destination and its credentials and only
  then saves the new destination, all inside the `note_publishing_lock` hold.
  `save_note_publishing_destination` takes an optional `stopSharedLinks`
  argument for this; without it, a changed destination with stored copies is
  refused as before. If any delete fails, nothing is switched and the error
  names how many copies couldn't be deleted, so saving again retries just
  those. The guard that refuses a destination change while managed pages are
  published is unchanged, and a same-destination save (including credential
  rotation) is unaffected.
- A storage lifecycle rule on `<prefix>-shared-files/` that deletes objects
  after 8 days is a recommended backstop in the setup guide. ThreeStrands
  doesn't need it in order to work.

The table, the shared-files folder and the stored privacy check are all
device-local. Like the publishing destination, they stay out of encrypted
sync and settings transfer, so the settings transfer format doesn't change.
Another device doesn't see these links and can't stop them.

**Settings → Notes → Publishing** gains a **Shared Links** list showing name,
size and expiry. Each row has **Copy Link** and **Stop Sharing**. Other
publishing settings may move to their own section later (see
[Open questions](#open-questions)).

### Blocked files

The backend decides what is blocked, using a new
`attachment_security::share_block_reason(filename, bytes)`. It blocks:

- every extension in `DANGEROUS_EXTENSIONS`;
- content detected as a Mach-O, ELF or PE program, or as a script, whatever
  the extension.

The frontend shows the same reason on the disabled button, using the
`attachmentRisk` result for the chip. The backend check still runs on upload,
because a renamed file or a changed attachment could get past the frontend.

These files are allowed. Their existing risk warning stays on the chip, but
sharing isn't blocked:

- Office files with macros;
- ZIP archives (their contents aren't inspected);
- HTML and SVG files. They are served as `octet-stream` with
  `Content-Disposition: attachment`, so they never render on the storage
  host.

### What leaves the device

On first use, the share notice says that the file is uploaded to the user's
storage at `<endpoint>`, and that anyone with the link can download it until
it expires.

A link reveals three things: the bucket host, the access key **ID** (part of
`X-Amz-Credential`), and the random key. The secret key is never in it. The
setup guide recommends an access key that can only read, write and delete
objects in the publishing and shared-files folders.

None of this touches the email rendering policy. The attachment bytes come
from the same `load_attachment` path that **Save** uses.

## Code touch points

| Area | File | Change |
| --- | --- | --- |
| Executable blocking | `src-tauri/src/attachment_security.rs` | `share_block_reason`, with tests for each blocked kind and for renamed executables |
| Upload and signing | `src-tauri/src/s3_transport.rs` | Shared-files folder on `S3PublicationTransport`; signed `Content-Disposition`; separate 25 MiB limit; presigned `GET`; privacy check steps |
| Commands | new `src-tauri/src/attachment_sharing.rs` | `share_attachment`, `reissue_share_link`, `stop_sharing`, `list_shared_links`, cleanup task; reuses `note_publishing_lock` and the destination's keychain entry |
| Storage | `src-tauri/src/db/` migration + `db/shared_links.rs` | `shared_attachment_links` table |
| Mail UI | `src/AttachmentChip.tsx`, `src/MessageCard.tsx` | **Copy Share Link** button, disabled when blocked; notice with expiry and the 1-day and 7-day choices |
| Settings | `src/NotePublishingSettings.tsx` | Privacy check status; **Shared Links** list |
| Help | `site/docs/notes.md` or a new mail help section | Setup, privacy notes, lifecycle-rule tip |

Note attachments and **Files** can use the same command later by passing a
note attachment as the `source`. The first release covers mail attachments
only.

## Tests

- **Rust unit tests:**
  - `Content-Disposition` encoding: non-ASCII names, quotes, `;`, CR and LF,
    a 255-character name, an empty name;
  - `X-Amz-Expires` for each duration;
  - temporary credentials refused;
  - `share_block_reason` cases.
- **Fake S3 server:**
  - the upload signs `content-disposition`;
  - the privacy check fails when the server answers unsigned `GET`s, and
    when it drops the disposition header;
  - **Stop Sharing** deletes the stored copy;
  - a destination change with `stopSharedLinks` deletes every stored copy
    through the old destination before saving, and a failed delete switches
    nothing;
  - cleanup deletes only expired rows, and retries after a failed delete;
  - a second share of the same copy doesn't upload again;
  - errors never leak the secret key, the signature or the session token
    (reusing `assert_no_secrets`).
- **Frontend:** render `AttachmentChip` directly:
  - the button calls the command and copies the returned URL;
  - a blocked file gets a disabled button whose accessible description is
    the reason;
  - with no destination or with Filebase, the button opens settings;
  - in the notice, picking a duration asks for a new link.

  Test the **Shared Links** list in the settings harness. Keep one slim App
  test checking that the message attachment chip reaches the command.
- **Browser:** a Playwright mail spec covering the chip button and its
  notice, run in WebKit too.

## Open questions

1. **Picking the lifetime when sharing.** This design copies a 3-day link and
   then offers 1 day and 7 days in the notice. Two alternatives: a fixed
   3 days with the default set in Settings, or a small menu before anything
   is copied. The notice keeps sharing to one click, but it leaves the
   earlier 3-day link working.
2. **Where the settings live.** If IPFS support is removed, **Settings →
   Notes → Publishing** could become **Settings → Publishing**, covering
   notes and shared files.
3. **Archives.** ZIP files are allowed. Blocking archives that contain
   executables means reading their contents, which is a separate change.
