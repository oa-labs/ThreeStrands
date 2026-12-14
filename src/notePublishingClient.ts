import type { Note, NoteAttachment } from "./domain";
import { BOUNDED_LOCAL_READ, invokeWithPolicy, WAIT_FOR_NATIVE_COMPLETION } from "./invoke";
import type { S3ConnectorConfig, S3Credentials } from "./replicatedSync";

export type S3PublishingDestination = {
  provider?: undefined;
  storage: S3ConnectorConfig & { prefix: string; pathStyle: boolean };
  publicBaseUrl: string;
};

export type PublishingDestination = S3PublishingDestination | {
  provider: "filebase";
  publicBaseUrl: string;
};

export type PublishingCredentials = S3Credentials | { token: string };

export type NotePublication = {
  noteId: string;
  url: string;
  title: string;
  publishedAt: string | null;
};

export type PublishingSettings = {
  destination: PublishingDestination | null;
  publications: NotePublication[];
};

export type PublishingPreview = {
  note: Note;
  destination: PublishingDestination | null;
  publication: NotePublication | null;
  attachments: NoteAttachment[];
  maxAttachmentBytes: number;
  maxAttachments: number;
};

export type PublishRequest = {
  noteId: string;
  expectedUpdatedAt: string;
  destination: PublishingDestination;
  bodyHtml: string;
  attachmentIds: string[];
};

export const notePublishingClient = {
  available: () => "__TAURI_INTERNALS__" in window,
  settings: () => invokeWithPolicy<PublishingSettings>("note_publishing_settings", undefined, BOUNDED_LOCAL_READ),
  /** `stopSharedLinks` stops every stored shared copy through the old
   * destination before a changed destination is saved; it has no effect
   * when the destination is unchanged. */
  saveDestination: (destination: PublishingDestination, credentials: PublishingCredentials, stopSharedLinks = false) =>
    invokeWithPolicy<PublishingSettings>("save_note_publishing_destination", { destination, credentials, stopSharedLinks }, WAIT_FOR_NATIVE_COMPLETION),
  preview: (noteId: string) =>
    invokeWithPolicy<PublishingPreview>("preview_note_publication", { noteId }, BOUNDED_LOCAL_READ),
  publish: (request: PublishRequest) =>
    invokeWithPolicy<NotePublication>("publish_note", { request }, WAIT_FOR_NATIVE_COMPLETION),
  unpublish: (noteId: string) =>
    invokeWithPolicy<void>("unpublish_note", { noteId }, WAIT_FOR_NATIVE_COMPLETION),
};
