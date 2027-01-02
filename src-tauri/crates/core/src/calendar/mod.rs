pub mod google;
pub mod microsoft;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use async_trait::async_trait;

use crate::auth::{AccessTokenError, OAuthCredential};
use crate::models::{
    AttendeeAvailability, BusyInterval, CalendarOption, CalendarProviderKind,
    CreateCalendarEventRequest, EventDeleteScope, ScheduleEvent, UpdateCalendarEventRequest,
};

pub use google::{is_holiday_calendar, rank_locations};

#[derive(Debug, Clone)]
pub struct FreeBusyResult {
    pub busy: Vec<BusyInterval>,
    pub checked_calendar_count: usize,
    /// Selected calendars whose busy times could not be read.
    pub unchecked_calendar_ids: Vec<String>,
    pub errors: Vec<String>,
}

/// A location written on one event, and when that event starts (Unix seconds),
/// for ranking.
#[derive(Debug, Clone, PartialEq)]
pub struct LocationUse {
    pub location: String,
    pub starts_at: Option<i64>,
}

/// The private extended property naming the email an event was added from.
/// Private properties live on this calendar's copy only: guests never see them.
pub(crate) const SOURCE_MESSAGE_PROPERTY: &str = "threestrandsSourceMessage";
/// The private extended property naming the task an event books time for.
pub(crate) const SOURCE_TASK_PROPERTY: &str = "threestrandsSourceTask";
pub(crate) const SOURCE_PLAN_PROPERTY: &str = "threestrandsSourcePlan";
/// The private extended property naming the email sender an event was added from.
pub(crate) const SOURCE_SENDER_PROPERTY: &str = "threestrandsSourceSender";
/// The private extended property naming the non-consumer sender domain.
pub(crate) const SOURCE_DOMAIN_PROPERTY: &str = "threestrandsSourceDomain";
/// Consumer webmail domains skipped for `threestrandsSourceDomain` so two
/// unrelated `@gmail.com` senders never match by domain.
pub(crate) const CONSUMER_EMAIL_DOMAINS: &[&str] = &[
    "gmail.com",
    "googlemail.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "msn.com",
    "yahoo.com",
    "ymail.com",
    "rocketmail.com",
    "aol.com",
    "proton.me",
    "protonmail.com",
    "pm.me",
    "fastmail.com",
    "fastmail.fm",
    "hey.com",
    "tutanota.com",
    "tuta.io",
    "tuta.com",
    "zoho.com",
    "gmx.com",
    "gmx.net",
    "mail.com",
    "yandex.com",
    "comcast.net",
    "verizon.net",
    "att.net",
    "sbcglobal.net",
    "cox.net",
    "charter.net",
    "bellsouth.net",
    "earthlink.net",
];
/// Google's limit on an extended property value; a longer id is not stored.
pub(crate) const MAX_EXTENDED_PROPERTY_VALUE_BYTES: usize = 1024;

/// Bounds the attendee addresses kept per event; Google may list hundreds on
/// large meetings and the client only matches them against contacts.
pub(crate) const MAX_EVENT_ATTENDEES: usize = 100;

pub(crate) fn is_consumer_email_domain(domain: &str) -> bool {
    CONSUMER_EMAIL_DOMAINS.contains(&domain)
}

pub(crate) fn is_valid_email_domain(domain: &str) -> bool {
    !domain.is_empty()
        && domain.len() <= MAX_EXTENDED_PROPERTY_VALUE_BYTES
        && !domain.chars().any(char::is_whitespace)
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
}

pub(crate) fn normalize_source_sender(raw: &str) -> Option<String> {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty()
        || normalized.len() > MAX_EXTENDED_PROPERTY_VALUE_BYTES
        || normalized.chars().any(char::is_whitespace)
    {
        return None;
    }
    let mut parts = normalized.split('@');
    let local = parts.next()?;
    let domain = parts.next()?;
    if parts.next().is_some() || local.is_empty() || !is_valid_email_domain(domain) {
        return None;
    }
    Some(normalized)
}

pub(crate) fn normalize_source_domain(raw: &str) -> Option<String> {
    let normalized = raw.trim().to_ascii_lowercase();
    (is_valid_email_domain(&normalized) && !is_consumer_email_domain(&normalized))
        .then_some(normalized)
}

pub(crate) fn source_domain_from_sender(sender: &str) -> Option<&str> {
    let domain = sender.rsplit_once('@')?.1;
    (is_valid_email_domain(domain) && !is_consumer_email_domain(domain)).then_some(domain)
}

/// One event as the daily meeting limit sees it, in provider-neutral
/// terms: identity plus the fields `counted_meeting_days` rules on.
/// Providers map their wire shapes onto this (Google deserializes its own
/// `GoogleMeetingCountEvent` and converts).
#[derive(Debug, Clone, PartialEq)]
pub struct MeetingCountEvent {
    pub id: Option<String>,
    pub ical_uid: Option<String>,
    /// Timed start/end as RFC 3339; `None` for all-day events.
    pub start_date_time: Option<String>,
    pub end_date_time: Option<String>,
    /// The provider reported the event cancelled.
    pub cancelled: bool,
    /// The event does not block time (Google `transparent`).
    pub transparent: bool,
    /// Not an ordinary event (Google `eventType` other than `default`).
    pub non_meeting_type: bool,
    /// The account holder declined this event.
    pub self_declined: bool,
}

/// The local days a counted meeting occupies, or `None` when the event does
/// not count toward the daily limit. Counted meetings are timed (not
/// all-day), opaque, not cancelled, not declined by the user, and ordinary
/// events (`eventType` absent or `default`). Malformed wire times skip the
/// event instead of failing the calendar.
fn counted_meeting_days(
    event: &MeetingCountEvent,
    zone: chrono_tz::Tz,
) -> Option<Vec<chrono::NaiveDate>> {
    if event.cancelled || event.transparent || event.non_meeting_type || event.self_declined {
        return None;
    }
    let start_text = event.start_date_time.as_deref()?;
    let end_text = event.end_date_time.as_deref()?;
    let start = chrono::DateTime::parse_from_rfc3339(start_text).ok()?;
    let end = chrono::DateTime::parse_from_rfc3339(end_text).ok()?;
    if end <= start {
        return None;
    }
    let first = start.with_timezone(&zone).date_naive();
    let end_local = end.with_timezone(&zone);
    // An event ending exactly at local midnight occupies no part of the
    // next day.
    let last = if end_local.time() == chrono::NaiveTime::MIN {
        end_local
            .date_naive()
            .checked_sub_signed(chrono::Duration::days(1))?
    } else {
        end_local.date_naive()
    };
    // Defensive bound: a counted span beyond a year is wire nonsense here,
    // and the search range never runs that long.
    if last.signed_duration_since(first).num_days() > 366 {
        return None;
    }
    let mut days = Vec::new();
    let mut day = first;
    while day <= last {
        days.push(day);
        if day == last {
            break;
        }
        day += chrono::Duration::days(1);
    }
    Some(days)
}

/// Counted meetings per local day across every given calendar's events.
/// Copies of one meeting on several calendars (same iCalUID and start, or
/// the same id) count once; instances of a recurring series share an
/// iCalUID but start at different times and each counts.
pub fn count_meetings_per_day(
    events: &[MeetingCountEvent],
    zone: chrono_tz::Tz,
) -> Vec<(chrono::NaiveDate, u32)> {
    let mut seen = std::collections::HashSet::new();
    let mut counts: BTreeMap<chrono::NaiveDate, u32> = BTreeMap::new();
    for event in events {
        let Some(days) = counted_meeting_days(event, zone) else {
            continue;
        };
        let identity = event
            .ical_uid
            .as_deref()
            .filter(|uid| !uid.is_empty())
            .map(|uid| {
                format!(
                    "{uid}|{}",
                    event.start_date_time.as_deref().unwrap_or_default()
                )
            })
            .or_else(|| event.id.clone());
        if let Some(identity) = identity {
            if !seen.insert(identity) {
                continue;
            }
        }
        for day in days {
            *counts.entry(day).or_insert(0) += 1;
        }
    }
    counts.into_iter().collect()
}

/// Why a calendar operation could not be completed. Only a rejected OAuth
/// refresh (`invalid_grant` and kin) counts as needing a reconnect; a
/// provider API failure such as an HTTP 401 stays `Other`, so a transient
/// rejection never forces one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarError {
    ReauthenticationRequired(String),
    Unsupported(String),
    NotFound(String),
    Transient(String),
    Other(String),
}

pub type CalendarResult<T> = Result<T, CalendarError>;

impl CalendarError {
    pub fn needs_reconnect(&self) -> bool {
        matches!(self, Self::ReauthenticationRequired(_))
    }

    pub fn is_unsupported(&self) -> bool {
        matches!(self, Self::Unsupported(_))
    }

    pub fn message(&self) -> &str {
        match self {
            Self::ReauthenticationRequired(message)
            | Self::Unsupported(message)
            | Self::NotFound(message)
            | Self::Transient(message)
            | Self::Other(message) => message,
        }
    }
}

impl std::fmt::Display for CalendarError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for CalendarError {}

impl From<AccessTokenError> for CalendarError {
    fn from(error: AccessTokenError) -> Self {
        match error {
            AccessTokenError::ReauthenticationRequired(message) => {
                Self::ReauthenticationRequired(message)
            }
            AccessTokenError::Transient(message) => Self::Transient(message),
        }
    }
}

impl From<String> for CalendarError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl From<&str> for CalendarError {
    fn from(message: &str) -> Self {
        Self::Other(message.to_string())
    }
}

impl From<CalendarError> for String {
    fn from(error: CalendarError) -> Self {
        error.to_string()
    }
}

impl From<CalendarError> for crate::AppError {
    fn from(error: CalendarError) -> Self {
        Self::Message(error.to_string())
    }
}

/// What a calendar provider can do, so callers can skip the operations a
/// backend does not offer instead of discovering that per call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarCapabilities {
    pub writable: bool,
    pub supports_rsvp: bool,
    pub supports_following_delete: bool,
    pub supports_guest_availability: bool,
    pub supports_created_between: bool,
    pub supports_location_search: bool,
    pub auto_holiday_feeds: bool,
}

/// The credential a calendar provider holds. Only OAuth exists today;
/// later providers carry their own auth shape behind this seam so
/// construction sites do not name `OAuthCredential` directly.
pub enum CalendarAuth {
    OAuth(OAuthCredential),
}

/// A meeting the user set up, with when they created it.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedEvent {
    #[serde(flatten)]
    pub event: ScheduleEvent,
    /// When the user created the event (RFC 3339), as Google reports it.
    pub created: String,
}

/// Adds contact names for guests Google did not name. Google's own display
/// name wins, and an address with no name anywhere gets no entry.
pub fn fill_attendee_names(events: &mut [CreatedEvent], contact_names: &HashMap<String, String>) {
    for meeting in events {
        for email in &meeting.event.attendees {
            if let Some(name) = contact_names.get(email) {
                meeting
                    .event
                    .attendee_names
                    .entry(email.clone())
                    .or_insert_with(|| name.clone());
            }
        }
    }
}

/// A calendar backend: one connected account's calendars behind a single
/// seam, so Tauri commands, services, and MCP tools call the same
/// operations whoever owns the calendars. Implementations hold the
/// account's credential; `account_id` is the connected account's email,
/// which for Google is also its primary calendar ID.
#[async_trait]
pub trait CalendarProvider: Send + Sync {
    fn kind(&self) -> CalendarProviderKind;

    fn capabilities(&self) -> CalendarCapabilities;

    /// Whether `id` names one of this provider's automatic holiday feeds.
    fn is_holiday_calendar(&self, _id: &str) -> bool {
        false
    }

    async fn list_calendar_options(&self, account_id: &str) -> CalendarResult<Vec<CalendarOption>>;

    async fn fetch_schedule(
        &self,
        account_id: &str,
        calendar_ids: &[String],
        time_min: &str,
        time_max: &str,
        time_zone: &str,
    ) -> CalendarResult<Vec<ScheduleEvent>>;

    async fn fetch_event(
        &self,
        account_id: &str,
        calendar_id: &str,
        schedule_id: &str,
    ) -> CalendarResult<ScheduleEvent>;

    async fn create_event(
        &self,
        _request: &CreateCalendarEventRequest,
    ) -> CalendarResult<ScheduleEvent> {
        Err(CalendarError::Unsupported(
            "This calendar provider does not support creating events.".into(),
        ))
    }

    async fn update_event(
        &self,
        _request: &UpdateCalendarEventRequest,
    ) -> CalendarResult<ScheduleEvent> {
        Err(CalendarError::Unsupported(
            "This calendar provider does not support updating events.".into(),
        ))
    }

    async fn delete_event(
        &self,
        _calendar_id: &str,
        _schedule_id: &str,
        _scope: EventDeleteScope,
    ) -> CalendarResult<Option<String>> {
        Err(CalendarError::Unsupported(
            "This calendar provider does not support deleting events.".into(),
        ))
    }

    async fn update_response(
        &self,
        _account_id: &str,
        _calendar_id: &str,
        _schedule_id: &str,
        _response_status: &str,
    ) -> CalendarResult<ScheduleEvent> {
        Err(CalendarError::Unsupported(
            "This calendar provider does not support RSVPs.".into(),
        ))
    }

    /// `calendar_ids: None` checks the account's primary calendar.
    async fn fetch_freebusy(
        &self,
        account_id: &str,
        calendar_ids: Option<&[String]>,
        time_min: &str,
        time_max: &str,
        time_zone: &str,
        drive_time_buffer_minutes: u32,
    ) -> CalendarResult<FreeBusyResult>;

    async fn fetch_holiday_busy(
        &self,
        _calendar_id: &str,
        _time_min: &str,
        _time_max: &str,
        _time_zone: &str,
    ) -> CalendarResult<Vec<BusyInterval>> {
        Ok(Vec::new())
    }

    async fn fetch_guest_availability(
        &self,
        emails: &[String],
        _time_min: &str,
        _time_max: &str,
        _time_zone: &str,
    ) -> Vec<AttendeeAvailability> {
        emails
            .iter()
            .map(|email| AttendeeAvailability {
                email: email.clone(),
                busy: Vec::new(),
                checked: false,
            })
            .collect()
    }

    /// `calendar_id: None` reads the account's primary calendar.
    async fn fetch_meeting_count_events(
        &self,
        account_id: &str,
        calendar_id: Option<&str>,
        time_min: &str,
        time_max: &str,
        time_zone: &str,
    ) -> CalendarResult<Vec<MeetingCountEvent>>;

    async fn fetch_events_created_between(
        &self,
        _account_id: &str,
        _calendar_ids: &[String],
        _created_min: &str,
        _created_max: &str,
        _time_zone: &str,
    ) -> CalendarResult<Vec<CreatedEvent>> {
        Ok(Vec::new())
    }

    async fn find_invitation(
        &self,
        _account_id: &str,
        _uid: &str,
    ) -> CalendarResult<Option<ScheduleEvent>> {
        Ok(None)
    }

    async fn validate_rescheduling_event(
        &self,
        _calendar_id: &str,
        _event_id: &str,
    ) -> CalendarResult<()> {
        Err(CalendarError::Unsupported(
            "This calendar provider does not support rescheduling events.".into(),
        ))
    }

    async fn fetch_series_recurrence(
        &self,
        _calendar_id: &str,
        _series_id: &str,
    ) -> CalendarResult<Vec<String>> {
        Ok(Vec::new())
    }

    /// `calendar_id: None` searches the account's primary calendar.
    async fn search_event_locations(
        &self,
        _account_id: &str,
        _calendar_id: Option<&str>,
        _query: &str,
    ) -> CalendarResult<Vec<LocationUse>> {
        Ok(Vec::new())
    }
}

/// The provider for a connected account of `kind`, holding `auth`.
pub fn provider_for(
    kind: CalendarProviderKind,
    auth: CalendarAuth,
) -> CalendarResult<Arc<dyn CalendarProvider>> {
    match (kind, auth) {
        (CalendarProviderKind::Google, CalendarAuth::OAuth(auth)) => {
            Ok(Arc::new(google::GoogleCalendarProvider::new(auth)))
        }
        (CalendarProviderKind::Microsoft, CalendarAuth::OAuth(auth)) => {
            Ok(Arc::new(microsoft::MicrosoftCalendarProvider::new(auth)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Tokens;

    fn credential() -> OAuthCredential {
        OAuthCredential::in_memory_for_test(
            "https://example.com/token",
            Tokens {
                access_token: "test-token".into(),
                refresh_token: None,
                expires_at: 0,
            },
        )
    }

    #[test]
    fn calendar_error_variants_report_reconnect_and_unsupported() {
        let reauth = CalendarError::ReauthenticationRequired("invalid_grant".into());
        assert!(reauth.needs_reconnect());
        assert!(!reauth.is_unsupported());
        assert_eq!(reauth.message(), "invalid_grant");
        assert_eq!(reauth.to_string(), "invalid_grant");
        assert_eq!(String::from(reauth.clone()), "invalid_grant");
        assert_eq!(crate::AppError::from(reauth).to_string(), "invalid_grant");

        let transient: CalendarError = AccessTokenError::Transient("offline".into()).into();
        assert_eq!(transient, CalendarError::Transient("offline".into()));
        assert!(!transient.needs_reconnect());
        assert!(!transient.is_unsupported());

        let from_reauth: CalendarError =
            AccessTokenError::ReauthenticationRequired("invalid_grant".into()).into();
        assert_eq!(
            from_reauth,
            CalendarError::ReauthenticationRequired("invalid_grant".into())
        );
        assert!(from_reauth.needs_reconnect());

        let unsupported = CalendarError::Unsupported("nope".into());
        assert!(unsupported.is_unsupported());
        assert!(!unsupported.needs_reconnect());
        assert_eq!(unsupported.message(), "nope");

        let not_found = CalendarError::NotFound("missing".into());
        assert!(!not_found.needs_reconnect());
        assert!(!not_found.is_unsupported());
        assert_eq!(not_found.message(), "missing");

        let other: CalendarError = "401 Unauthorized".into();
        assert_eq!(other, CalendarError::Other("401 Unauthorized".into()));
        assert!(!other.needs_reconnect());
        let other_owned: CalendarError = String::from("boom").into();
        assert_eq!(other_owned, CalendarError::Other("boom".into()));
    }

    /// A read-only provider in the shape of a WebCal feed: only the
    /// required reads are implemented, everything else is the default.
    struct ReadOnlyProvider;

    #[async_trait]
    impl CalendarProvider for ReadOnlyProvider {
        fn kind(&self) -> CalendarProviderKind {
            CalendarProviderKind::Microsoft
        }

        fn capabilities(&self) -> CalendarCapabilities {
            CalendarCapabilities {
                writable: false,
                supports_rsvp: false,
                supports_following_delete: false,
                supports_guest_availability: false,
                supports_created_between: false,
                supports_location_search: false,
                auto_holiday_feeds: false,
            }
        }

        async fn list_calendar_options(
            &self,
            _account_id: &str,
        ) -> CalendarResult<Vec<CalendarOption>> {
            Ok(Vec::new())
        }

        async fn fetch_schedule(
            &self,
            _account_id: &str,
            _calendar_ids: &[String],
            _time_min: &str,
            _time_max: &str,
            _time_zone: &str,
        ) -> CalendarResult<Vec<ScheduleEvent>> {
            Ok(Vec::new())
        }

        async fn fetch_event(
            &self,
            _account_id: &str,
            _calendar_id: &str,
            _schedule_id: &str,
        ) -> CalendarResult<ScheduleEvent> {
            Err(CalendarError::Other("no such event".into()))
        }

        async fn fetch_freebusy(
            &self,
            _account_id: &str,
            _calendar_ids: Option<&[String]>,
            _time_min: &str,
            _time_max: &str,
            _time_zone: &str,
            _drive_time_buffer_minutes: u32,
        ) -> CalendarResult<FreeBusyResult> {
            Ok(FreeBusyResult {
                busy: Vec::new(),
                checked_calendar_count: 0,
                unchecked_calendar_ids: Vec::new(),
                errors: Vec::new(),
            })
        }

        async fn fetch_meeting_count_events(
            &self,
            _account_id: &str,
            _calendar_id: Option<&str>,
            _time_min: &str,
            _time_max: &str,
            _time_zone: &str,
        ) -> CalendarResult<Vec<MeetingCountEvent>> {
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn defaults_refuse_writes_and_answer_optional_reads_empty() {
        let provider = ReadOnlyProvider;
        assert!(!provider.is_holiday_calendar("anything"));
        assert!(!provider.capabilities().writable);

        let create = CreateCalendarEventRequest {
            account_id: "feed@example.com".into(),
            calendar_id: "feed".into(),
            title: "Planning".into(),
            start: "2099-09-21T09:00:00Z".into(),
            end: "2099-09-21T10:00:00Z".into(),
            all_day: false,
            location: String::new(),
            description: String::new(),
            attendees: Vec::new(),
            source_message_id: None,
            source_task_id: None,
            source_plan_key: None,
            source_sender: None,
        };
        let created = provider.create_event(&create).await.unwrap_err();
        assert!(matches!(created, CalendarError::Unsupported(_)));
        assert!(created.is_unsupported());

        let update = UpdateCalendarEventRequest {
            account_id: "feed@example.com".into(),
            calendar_id: "feed".into(),
            event_id: "feed:evt".into(),
            title: "Planning".into(),
            start: "2099-09-21T09:00:00Z".into(),
            end: "2099-09-21T10:00:00Z".into(),
            all_day: false,
            location: String::new(),
            description: String::new(),
            attendees: Vec::new(),
            scope: Default::default(),
        };
        assert!(provider
            .update_event(&update)
            .await
            .unwrap_err()
            .is_unsupported());
        assert!(provider
            .delete_event("feed", "feed:evt", EventDeleteScope::Instance)
            .await
            .unwrap_err()
            .is_unsupported());
        assert!(provider
            .update_response("feed@example.com", "feed", "feed:evt", "accepted")
            .await
            .unwrap_err()
            .is_unsupported());
        assert!(provider
            .validate_rescheduling_event("feed", "feed:evt")
            .await
            .unwrap_err()
            .is_unsupported());

        assert!(provider
            .fetch_holiday_busy(
                "feed",
                "2099-09-21T00:00:00Z",
                "2099-09-22T00:00:00Z",
                "UTC"
            )
            .await
            .unwrap()
            .is_empty());
        assert!(provider
            .fetch_events_created_between(
                "feed@example.com",
                &["feed".into()],
                "2099-09-21T00:00:00Z",
                "2099-09-22T00:00:00Z",
                "UTC",
            )
            .await
            .unwrap()
            .is_empty());
        assert!(provider
            .fetch_series_recurrence("feed", "feed:series")
            .await
            .unwrap()
            .is_empty());
        assert!(provider
            .search_event_locations("feed@example.com", None, "Room")
            .await
            .unwrap()
            .is_empty());
        assert!(provider
            .find_invitation("feed@example.com", "uid-1")
            .await
            .unwrap()
            .is_none());

        let guests = provider
            .fetch_guest_availability(
                &["a@example.com".into(), "b@example.com".into()],
                "2099-09-21T00:00:00Z",
                "2099-09-22T00:00:00Z",
                "UTC",
            )
            .await;
        assert_eq!(guests.len(), 2);
        assert_eq!(guests[0].email, "a@example.com");
        assert!(guests
            .iter()
            .all(|guest| !guest.checked && guest.busy.is_empty()));
    }

    #[test]
    fn provider_for_constructs_google_and_microsoft_providers() {
        let microsoft = provider_for(
            CalendarProviderKind::Microsoft,
            CalendarAuth::OAuth(credential()),
        )
        .unwrap();
        assert_eq!(microsoft.kind(), CalendarProviderKind::Microsoft);
        let capabilities = microsoft.capabilities();
        assert!(capabilities.writable);
        assert!(capabilities.supports_rsvp);
        assert!(!capabilities.supports_following_delete);
        assert!(!capabilities.supports_guest_availability);
        assert!(!capabilities.supports_created_between);
        assert!(!capabilities.supports_location_search);
        assert!(!capabilities.auto_holiday_feeds);
        let google = provider_for(
            CalendarProviderKind::Google,
            CalendarAuth::OAuth(credential()),
        );
        assert_eq!(google.unwrap().kind(), CalendarProviderKind::Google);
    }
}
