mod accounts;
mod ai;
mod calendar;
mod contacts;
mod mail;
mod notes;
mod organize;
mod proposals;
mod sync;
mod tasks;
mod workspace;

pub use accounts::{is_known_account_provider, Account, AuthStatus, MailProviderKind};
pub use ai::{
    AiActivity, AiUsageDay, BriefEvidence, ChatAttachmentRef, ChatAttachmentSource,
    ChatAvailability, ChatEvidence, ChatSource, ChatTurn, ReplyAssistContext, ReplyAssistMessage,
    ReplyAssistResult, SummaryResult, ThreadBriefResult, ThreadChatReply, ThreadChatRequest,
};
pub(crate) use calendar::DEFAULT_MINIMUM_NOTICE_MINUTES;
pub use calendar::{
    AttendeeAvailability, AvailabilityCandidate, AvailabilityPreferences, AvailabilityResult,
    AvailabilityWindow, BusyInterval, CalendarAccount, CalendarOption, CheckProposedTimeRequest,
    CoworkerCalendars, CreateCalendarEventRequest, CreatedEventsResult, EventChangeScope,
    FindAvailabilityRequest, MeetingAvailabilityRequest, MeetingAvailabilityResult,
    ProposedTimeCheck, ScheduleEvent, ScheduleResult, UpdateCalendarEventRequest,
};
pub use contacts::{
    ContactActivity, ContactFieldSuggestion, ContactFile, ContactFiles, ContactGroup,
    ContactGroupRecipients, ContactGroupSuggestion, ContactProfile, ContactRecord,
    ContactSuggestion, ContactTimelineItem, GroupRecipient, KeepInTouch, MuteResult,
    SaveContactRequest, SenderDeliveryPattern, SenderFamiliarity, SenderHistory, SenderRule,
    SenderThread, ThreadMutationsResult,
};
pub(crate) use mail::ReaderMessageBody;
#[allow(unused_imports)]
pub use mail::{
    CommitmentReply, DoneNote, MailMessageFilter, Message, MessageAttachment, OpenPromise,
    SearchThreadsRequest, SentInRange, Thread, ThreadDetail, ThreadPage, TodayMail, TodayMailPage,
    TriageAction, TriageContext, TriageEvent, TriageEventKind, TriageSenderStats, UnsubscribeInfo,
    UnsubscribeMethod, UnsubscribeResult, UnsubscribeTarget,
};
pub use notes::{
    CreateNoteRequest, Note, NoteAttachment, NoteBacklink, NoteLinks, NoteRelink, NoteSave,
    NoteSearchHit, NoteSearchScope, NoteSummary, NoteTitle, NotesStorage, UpdateNoteRequest,
};
pub use organize::{
    CreateLabelRequest, CreateSnippetRequest, CreateSplitInboxRequest, Label, MailboxUnreadCounts,
    Snippet, SplitInbox, UpdateLabelRequest, UpdateSnippetRequest, UpdateSplitInboxRequest,
};
#[allow(unused_imports)]
pub use proposals::{
    ActionAnalysis, ActionProposal, MeetingProposal, ProposalEvidence, TaskProposal,
};
pub use sync::{AccountSyncError, FailedMutation, QuarantinedMessage, SyncStatus, ThreadMutation};
pub use tasks::{
    CompletedByEmail, CreateGoalRequest, CreateTaskRequest, Goal, MessageLocation, ThreadTask,
    UpdateGoalRequest, UpdateTaskRequest,
};
pub(crate) use workspace::AttachmentThumbnail;
pub use workspace::{
    ContextQuery, FilePage, FileQuery, NoteFileSource, WorkspaceConversation, WorkspaceFile,
};
