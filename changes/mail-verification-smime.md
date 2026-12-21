### New
- Messages signed with S/MIME now show in the Trust section whether the
  signature and the sender's certificate check out, with **View certificate**
  for the details. An invalid signature is flagged at the top of the message.
- Messages signed with S/MIME in the opaque format now show their content
  instead of a `.p7m` attachment, and the `smime.p7s` signature file no
  longer appears among a signed message's attachments.

### Improved
- When you confirm a delivery on a message with a trusted S/MIME signature,
  the confirmation now also applies to that sender's future messages, as it
  already did for mail that passes DMARC.
