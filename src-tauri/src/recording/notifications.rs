//! Actionable macOS notifications for meeting-start and stop-recording offers.
//!
//! Uses `UNUserNotificationCenter` via `objc2` when running inside a bundled
//! `.app` on macOS, and safely no-ops in unit tests / unbundled binaries or on
//! non-macOS targets.

use super::offers::{RecordingNotification, StopPromptReason};

pub const START_CATEGORY_ID: &str = "recording-start-offer";
pub const START_JOIN_CATEGORY_ID: &str = "recording-start-join-offer";
pub const STOP_CATEGORY_ID: &str = "recording-stop-offer";
pub const ACTION_JOIN_AND_RECORD: &str = "recording-join-and-record";
pub const ACTION_START_RECORDING: &str = "recording-start";
pub const ACTION_DISMISS_START: &str = "recording-dismiss";
pub const ACTION_STOP_RECORDING: &str = "recording-stop";
pub const ACTION_KEEP_RECORDING: &str = "recording-keep";

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const SYSTEM_DEFAULT_ACTION: &str = "com.apple.UNNotificationDefaultActionIdentifier";
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const SYSTEM_DISMISS_ACTION: &str = "com.apple.UNNotificationDismissActionIdentifier";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationResponse {
    JoinAndRecord { notification_id: String },
    StartRecording { notification_id: String },
    OpenMeeting { notification_id: String },
    DismissStart { notification_id: String },
    StopRecording { recording_id: String },
    KeepRecording { recording_id: String },
    FocusApp,
}

fn short_notification_title(title: &str) -> String {
    const MAX_CHARS: usize = 48;
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return "Meeting".to_string();
    }
    if trimmed.chars().count() <= MAX_CHARS {
        return trimmed.to_string();
    }
    let kept: String = trimmed.chars().take(MAX_CHARS - 1).collect();
    format!("{}…", kept.trim_end())
}

/// Returns `(title, body, category_id)` for a recording notification.
pub fn notification_copy(notification: &RecordingNotification) -> (String, String, &'static str) {
    match notification {
        RecordingNotification::OfferStart {
            title,
            is_scheduled,
            join_url,
            before_start,
            ..
        } => {
            let heading = if *is_scheduled {
                if *before_start {
                    "Meeting starting"
                } else {
                    "Meeting started"
                }
            } else {
                "Call detected"
            };
            let short = short_notification_title(title);
            let body = if *is_scheduled && *before_start {
                format!("Join and record “{short}”?")
            } else {
                format!("Start recording “{short}”?")
            };
            let category_id = if *is_scheduled && join_url.is_some() {
                START_JOIN_CATEGORY_ID
            } else {
                START_CATEGORY_ID
            };
            (heading.to_string(), body, category_id)
        }
        RecordingNotification::OfferStop { title, reason, .. } => {
            let short = short_notification_title(title);
            let body = match reason {
                StopPromptReason::CallEndedAndPastEnd => {
                    "Your meeting appears to have ended and audio is silent."
                }
                StopPromptReason::CallEndedAndSilent => {
                    "Your call ended and meeting audio is silent."
                }
                StopPromptReason::PastEndAndSilent => {
                    "Scheduled end passed and meeting audio is silent."
                }
            };
            (
                format!("Still recording “{short}”?"),
                body.to_string(),
                STOP_CATEGORY_ID,
            )
        }
    }
}

/// Maps a `UNNotificationResponse` category and action identifier into an app response.
pub fn parse_notification_action(
    category_id: &str,
    action_id: &str,
    notification_id: &str,
    recording_id: Option<&str>,
) -> Option<NotificationResponse> {
    match category_id {
        START_CATEGORY_ID | START_JOIN_CATEGORY_ID => match action_id {
            ACTION_JOIN_AND_RECORD => Some(NotificationResponse::JoinAndRecord {
                notification_id: notification_id.to_string(),
            }),
            ACTION_START_RECORDING => Some(NotificationResponse::StartRecording {
                notification_id: notification_id.to_string(),
            }),
            ACTION_DISMISS_START | SYSTEM_DISMISS_ACTION => {
                Some(NotificationResponse::DismissStart {
                    notification_id: notification_id.to_string(),
                })
            }
            SYSTEM_DEFAULT_ACTION => Some(NotificationResponse::OpenMeeting {
                notification_id: notification_id.to_string(),
            }),
            _ => None,
        },
        STOP_CATEGORY_ID => {
            let rec_id = recording_id.or_else(|| notification_id.strip_prefix("stop:"))?;
            if rec_id.is_empty() {
                return None;
            }
            match action_id {
                ACTION_STOP_RECORDING => Some(NotificationResponse::StopRecording {
                    recording_id: rec_id.to_string(),
                }),
                ACTION_KEEP_RECORDING | SYSTEM_DISMISS_ACTION => {
                    Some(NotificationResponse::KeepRecording {
                        recording_id: rec_id.to_string(),
                    })
                }
                SYSTEM_DEFAULT_ACTION => Some(NotificationResponse::FocusApp),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{
        notification_copy, parse_notification_action, NotificationResponse, ACTION_DISMISS_START,
        ACTION_JOIN_AND_RECORD, ACTION_KEEP_RECORDING, ACTION_START_RECORDING,
        ACTION_STOP_RECORDING, START_CATEGORY_ID, START_JOIN_CATEGORY_ID, STOP_CATEGORY_ID,
    };
    use crate::recording::offers::RecordingNotification;
    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, AnyThread, ClassType, DefinedClass};
    use objc2_foundation::{NSArray, NSBundle, NSDictionary, NSError, NSProcessInfo, NSString};
    use std::ptr::NonNull;
    use std::sync::Arc;

    const UN_AUTH_STATUS_NOT_DETERMINED: isize = 0;
    const UN_AUTH_STATUS_AUTHORIZED: isize = 2;
    const UN_AUTH_STATUS_PROVISIONAL: isize = 3;
    const UN_AUTH_OPTION_ALERT: usize = 1 << 2;
    const UN_CATEGORY_OPTION_CUSTOM_DISMISS_ACTION: usize = 1 << 0;
    const UN_PRESENTATION_ALERT: usize = 1 << 2;
    const UN_PRESENTATION_LIST_AND_BANNER: usize = (1 << 3) | (1 << 4);

    /// `UNUserNotificationCenter.currentNotificationCenter` throws an Objective-C
    /// `NSInternalInconsistencyException` when called from an unbundled binary such as
    /// `cargo test`. Only use it from a signed/bundled `.app`.
    pub fn is_bundled_macos_app() -> bool {
        let bundle = NSBundle::mainBundle();
        let has_id = bundle
            .bundleIdentifier()
            .is_some_and(|id| !id.to_string().trim().is_empty());
        let is_app_bundle = bundle
            .bundleURL()
            .pathExtension()
            .is_some_and(|ext| ext.to_string().eq_ignore_ascii_case("app"));
        has_id && is_app_bundle
    }

    type Callback = Arc<dyn Fn(NotificationResponse) + Send + Sync>;

    struct DelegateIvars {
        on_response: Callback,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "ThreeStrandsRecordingNotificationDelegate"]
        #[ivars = DelegateIvars]
        struct NotificationDelegate;

        unsafe impl NSObjectProtocol for NotificationDelegate {}

        impl NotificationDelegate {
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &AnyObject,
                _notification: &AnyObject,
                completion: &DynBlock<dyn Fn(usize)>,
            ) {
                let version = NSProcessInfo::processInfo().operatingSystemVersion();
                let options = if version.majorVersion >= 11 {
                    UN_PRESENTATION_LIST_AND_BANNER
                } else {
                    UN_PRESENTATION_ALERT
                };
                completion.call((options,));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &AnyObject,
                response: &AnyObject,
                completion: &DynBlock<dyn Fn()>,
            ) {
                let parsed = extract_response(response);
                if let Some(parsed) = parsed {
                    let callback = self.ivars().on_response.clone();
                    let _ = std::thread::Builder::new()
                        .name("recording-notification-action".into())
                        .spawn(move || callback(parsed));
                }
                completion.call(());
            }
        }
    );

    fn extract_response(response: &AnyObject) -> Option<NotificationResponse> {
        let action_id: Option<Retained<NSString>> =
            unsafe { msg_send![response, actionIdentifier] };
        let notification: Option<Retained<AnyObject>> =
            unsafe { msg_send![response, notification] };
        let notification = notification?;
        let request: Option<Retained<AnyObject>> = unsafe { msg_send![&*notification, request] };
        let request = request?;
        let notif_id: Option<Retained<NSString>> = unsafe { msg_send![&*request, identifier] };
        let content: Option<Retained<AnyObject>> = unsafe { msg_send![&*request, content] };
        let content = content?;
        let category_id: Option<Retained<NSString>> =
            unsafe { msg_send![&*content, categoryIdentifier] };
        let user_info: Option<Retained<NSDictionary<NSString, AnyObject>>> =
            unsafe { msg_send![&*content, userInfo] };
        let recording_id = user_info.and_then(|dict| {
            let key = NSString::from_str("recordingId");
            let val = dict.objectForKey(&key)?;
            let is_str: Bool = unsafe { msg_send![&*val, isKindOfClass: NSString::class()] };
            if is_str.as_bool() {
                let str_ref: &NSString = unsafe { &*(Retained::as_ptr(&val) as *const NSString) };
                Some(str_ref.to_string())
            } else {
                None
            }
        });
        parse_notification_action(
            &category_id?.to_string(),
            &action_id?.to_string(),
            &notif_id?.to_string(),
            recording_id.as_deref(),
        )
    }

    fn current_center() -> Option<Retained<AnyObject>> {
        if !is_bundled_macos_app() {
            return None;
        }
        let cls = AnyClass::get(c"UNUserNotificationCenter")?;
        let center: Option<Retained<AnyObject>> =
            unsafe { msg_send![cls, currentNotificationCenter] };
        center
    }

    fn make_action(id: &str, title: &str) -> Option<Retained<AnyObject>> {
        let cls = AnyClass::get(c"UNNotificationAction")?;
        let ns_id = NSString::from_str(id);
        let ns_title = NSString::from_str(title);
        unsafe {
            msg_send![
                cls,
                actionWithIdentifier: &*ns_id,
                title: &*ns_title,
                options: 0usize
            ]
        }
    }

    fn make_category(id: &str, actions: &[Retained<AnyObject>]) -> Option<Retained<AnyObject>> {
        let cls = AnyClass::get(c"UNNotificationCategory")?;
        let ns_id = NSString::from_str(id);
        let actions_arr = NSArray::from_retained_slice(actions);
        let empty_intents: Retained<NSArray<NSString>> = NSArray::new();
        unsafe {
            msg_send![
                cls,
                categoryWithIdentifier: &*ns_id,
                actions: &*actions_arr,
                intentIdentifiers: &*empty_intents,
                options: UN_CATEGORY_OPTION_CUSTOM_DISMISS_ACTION
            ]
        }
    }

    fn build_request(
        notification: &RecordingNotification,
    ) -> Option<(String, Retained<AnyObject>)> {
        let content_cls = AnyClass::get(c"UNMutableNotificationContent")?;
        let request_cls = AnyClass::get(c"UNNotificationRequest")?;
        let content: Retained<AnyObject> = unsafe { msg_send![content_cls, new] };
        let (title, body, category_id) = notification_copy(notification);
        let ns_title = NSString::from_str(&title);
        let ns_body = NSString::from_str(&body);
        let ns_category = NSString::from_str(category_id);
        unsafe {
            let _: () = msg_send![&*content, setTitle: &*ns_title];
            let _: () = msg_send![&*content, setBody: &*ns_body];
            let _: () = msg_send![&*content, setCategoryIdentifier: &*ns_category];
        }
        let notif_id = match notification {
            RecordingNotification::OfferStart {
                notification_id, ..
            } => notification_id.clone(),
            RecordingNotification::OfferStop {
                notification_id,
                recording_id,
                ..
            } => {
                let k = NSString::from_str("recordingId");
                let v = NSString::from_str(recording_id);
                let user_info = NSDictionary::from_slices(&[&*k], &[&*v]);
                unsafe {
                    let _: () = msg_send![&*content, setUserInfo: &*user_info];
                }
                notification_id.clone()
            }
        };
        let ns_id = NSString::from_str(&notif_id);
        let req: Option<Retained<AnyObject>> = unsafe {
            msg_send![
                request_cls,
                requestWithIdentifier: &*ns_id,
                content: &*content,
                trigger: std::ptr::null::<AnyObject>()
            ]
        };
        req.map(|r| (notif_id, r))
    }

    fn enqueue_request(center: &AnyObject, request: &AnyObject, label: &str) {
        let label = label.to_string();
        let completion = RcBlock::new(move |error: *mut NSError| {
            if !error.is_null() {
                let err = unsafe { &*error };
                log::warn!(target: "recording", "posting {label} notification: {err:?}");
            }
        });
        unsafe {
            let _: () = msg_send![
                center,
                addNotificationRequest: request,
                withCompletionHandler: &*completion
            ];
        }
    }

    pub struct NotificationCenter {
        _delegate: Option<Retained<NotificationDelegate>>,
    }

    // SAFETY: `NotificationDelegate` only holds an `Arc<dyn Fn(...) + Send + Sync>` and is
    // retained for the lifetime of `AppNotifier`; `UNUserNotificationCenter` is thread-safe.
    unsafe impl Send for NotificationCenter {}
    unsafe impl Sync for NotificationCenter {}

    impl NotificationCenter {
        pub fn new(on_response: Callback) -> Self {
            let Some(center) = current_center() else {
                return Self { _delegate: None };
            };
            let delegate = NotificationDelegate::alloc().set_ivars(DelegateIvars { on_response });
            let delegate: Retained<NotificationDelegate> =
                unsafe { msg_send![super(delegate), init] };
            let proto: &ProtocolObject<dyn NSObjectProtocol> = ProtocolObject::from_ref(&*delegate);
            unsafe {
                let _: () = msg_send![&*center, setDelegate: proto];
            }
            if let (
                Some(start_action),
                Some(join_and_record_action),
                Some(dismiss_action),
                Some(stop_action),
                Some(keep_action),
            ) = (
                make_action(ACTION_START_RECORDING, "Record"),
                make_action(ACTION_JOIN_AND_RECORD, "Join & Record"),
                make_action(ACTION_DISMISS_START, "Dismiss"),
                make_action(ACTION_STOP_RECORDING, "Stop Recording"),
                make_action(ACTION_KEEP_RECORDING, "Keep Recording"),
            ) {
                let mut categories = Vec::new();
                if let Some(cat) = make_category(
                    START_CATEGORY_ID,
                    &[start_action.clone(), dismiss_action.clone()],
                ) {
                    categories.push(cat);
                }
                if let Some(cat) = make_category(
                    START_JOIN_CATEGORY_ID,
                    &[join_and_record_action, start_action, dismiss_action],
                ) {
                    categories.push(cat);
                }
                if let Some(cat) = make_category(STOP_CATEGORY_ID, &[stop_action, keep_action]) {
                    categories.push(cat);
                }
                if !categories.is_empty() {
                    if let Some(nsset_cls) = AnyClass::get(c"NSSet") {
                        let arr = NSArray::from_retained_slice(&categories);
                        let set: Option<Retained<AnyObject>> =
                            unsafe { msg_send![nsset_cls, setWithArray: &*arr] };
                        if let Some(set) = set {
                            unsafe {
                                let _: () = msg_send![&*center, setNotificationCategories: &*set];
                            }
                        }
                    }
                }
            }
            Self {
                _delegate: Some(delegate),
            }
        }

        pub fn show(&self, notification: &RecordingNotification) {
            let Some(center) = current_center() else {
                return;
            };
            let Some((notif_id, request)) = build_request(notification) else {
                return;
            };
            let center_clone = center.clone();
            let req_clone = request.clone();
            let handler = RcBlock::new(move |settings: NonNull<AnyObject>| {
                let status: isize = unsafe { msg_send![settings.as_ref(), authorizationStatus] };
                match status {
                    UN_AUTH_STATUS_AUTHORIZED | UN_AUTH_STATUS_PROVISIONAL => {
                        enqueue_request(&center_clone, &req_clone, &notif_id);
                    }
                    UN_AUTH_STATUS_NOT_DETERMINED => {
                        let c2 = center_clone.clone();
                        let r2 = req_clone.clone();
                        let id2 = notif_id.clone();
                        let auth_handler =
                            RcBlock::new(move |granted: Bool, error: *mut NSError| {
                                if !error.is_null() {
                                    let err = unsafe { &*error };
                                    log::warn!(
                                        target: "recording",
                                        "requesting notification authorization: {err:?}"
                                    );
                                    return;
                                }
                                if granted.as_bool() {
                                    enqueue_request(&c2, &r2, &id2);
                                }
                            });
                        unsafe {
                            let _: () = msg_send![
                                &*center_clone,
                                requestAuthorizationWithOptions: UN_AUTH_OPTION_ALERT,
                                completionHandler: &*auth_handler
                            ];
                        }
                    }
                    _ => {}
                }
            });
            unsafe {
                let _: () = msg_send![
                    &*center,
                    getNotificationSettingsWithCompletionHandler: &*handler
                ];
            }
        }

        pub fn dismiss(&self, notification_id: &str) {
            let Some(center) = current_center() else {
                return;
            };
            let ids = NSArray::from_retained_slice(&[NSString::from_str(notification_id)]);
            unsafe {
                let _: () = msg_send![&*center, removeDeliveredNotificationsWithIdentifiers: &*ids];
                let _: () =
                    msg_send![&*center, removePendingNotificationRequestsWithIdentifiers: &*ids];
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod non_mac {
    use super::NotificationResponse;
    use crate::recording::offers::RecordingNotification;
    use std::sync::Arc;

    pub fn is_bundled_macos_app() -> bool {
        false
    }

    pub struct NotificationCenter;

    impl NotificationCenter {
        pub fn new(_on_response: Arc<dyn Fn(NotificationResponse) + Send + Sync>) -> Self {
            Self
        }
        pub fn show(&self, _notification: &RecordingNotification) {}
        pub fn dismiss(&self, _notification_id: &str) {}
    }
}

#[cfg(all(target_os = "macos", test))]
pub use mac::is_bundled_macos_app;
#[cfg(target_os = "macos")]
pub use mac::NotificationCenter;
#[cfg(all(not(target_os = "macos"), test))]
pub use non_mac::is_bundled_macos_app;
#[cfg(not(target_os = "macos"))]
pub use non_mac::NotificationCenter;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn notification_copy_formats_start_and_stop_variants() {
        let scheduled = RecordingNotification::OfferStart {
            notification_id: "start:evt-1".into(),
            event_ref: None,
            title: "Weekly Sync".into(),
            attendees: Vec::new(),
            is_scheduled: true,
            join_url: None,
            before_start: false,
        };
        assert_eq!(
            notification_copy(&scheduled),
            (
                "Meeting started".into(),
                "Start recording “Weekly Sync”?".into(),
                START_CATEGORY_ID
            )
        );

        let unscheduled = RecordingNotification::OfferStart {
            notification_id: "start:unscheduled:zoom".into(),
            event_ref: None,
            title: "Zoom Call".into(),
            attendees: Vec::new(),
            is_scheduled: false,
            join_url: None,
            before_start: false,
        };
        assert_eq!(
            notification_copy(&unscheduled),
            (
                "Call detected".into(),
                "Start recording “Zoom Call”?".into(),
                START_CATEGORY_ID
            )
        );

        // Scheduled with a join link, before the start: join category and copy.
        let join_before = RecordingNotification::OfferStart {
            notification_id: "start:evt-1".into(),
            event_ref: None,
            title: "Weekly Sync".into(),
            attendees: Vec::new(),
            is_scheduled: true,
            join_url: Some("https://zoom.us/j/123456".into()),
            before_start: true,
        };
        assert_eq!(
            notification_copy(&join_before),
            (
                "Meeting starting".into(),
                "Join and record “Weekly Sync”?".into(),
                START_JOIN_CATEGORY_ID
            )
        );

        // Scheduled with a join link, once started: join category, start copy.
        let join_started = RecordingNotification::OfferStart {
            notification_id: "start:evt-1".into(),
            event_ref: None,
            title: "Weekly Sync".into(),
            attendees: Vec::new(),
            is_scheduled: true,
            join_url: Some("https://zoom.us/j/123456".into()),
            before_start: false,
        };
        assert_eq!(
            notification_copy(&join_started),
            (
                "Meeting started".into(),
                "Start recording “Weekly Sync”?".into(),
                START_JOIN_CATEGORY_ID
            )
        );

        let stop = RecordingNotification::OfferStop {
            notification_id: "stop:rec-1".into(),
            recording_id: "rec-1".into(),
            title: "Design Review".into(),
            reason: StopPromptReason::CallEndedAndPastEnd,
        };
        assert_eq!(
            notification_copy(&stop),
            (
                "Still recording “Design Review”?".into(),
                "Your meeting appears to have ended and audio is silent.".into(),
                STOP_CATEGORY_ID
            )
        );
    }

    #[test]
    fn parse_notification_action_maps_all_categories_and_ignores_unknowns() {
        assert_eq!(
            parse_notification_action(
                START_CATEGORY_ID,
                ACTION_START_RECORDING,
                "start:evt-1",
                None
            ),
            Some(NotificationResponse::StartRecording {
                notification_id: "start:evt-1".into()
            })
        );
        assert_eq!(
            parse_notification_action(START_CATEGORY_ID, ACTION_DISMISS_START, "start:evt-1", None),
            Some(NotificationResponse::DismissStart {
                notification_id: "start:evt-1".into()
            })
        );
        assert_eq!(
            parse_notification_action(
                START_CATEGORY_ID,
                SYSTEM_DISMISS_ACTION,
                "start:evt-1",
                None
            ),
            Some(NotificationResponse::DismissStart {
                notification_id: "start:evt-1".into()
            })
        );
        assert_eq!(
            parse_notification_action(
                START_CATEGORY_ID,
                SYSTEM_DEFAULT_ACTION,
                "start:evt-1",
                None
            ),
            Some(NotificationResponse::OpenMeeting {
                notification_id: "start:evt-1".into()
            })
        );
        // The join category maps like the start category, plus Join & Record.
        assert_eq!(
            parse_notification_action(
                START_JOIN_CATEGORY_ID,
                ACTION_JOIN_AND_RECORD,
                "start:evt-1",
                None
            ),
            Some(NotificationResponse::JoinAndRecord {
                notification_id: "start:evt-1".into()
            })
        );
        assert_eq!(
            parse_notification_action(
                START_JOIN_CATEGORY_ID,
                ACTION_START_RECORDING,
                "start:evt-1",
                None
            ),
            Some(NotificationResponse::StartRecording {
                notification_id: "start:evt-1".into()
            })
        );
        assert_eq!(
            parse_notification_action(
                START_JOIN_CATEGORY_ID,
                ACTION_DISMISS_START,
                "start:evt-1",
                None
            ),
            Some(NotificationResponse::DismissStart {
                notification_id: "start:evt-1".into()
            })
        );
        assert_eq!(
            parse_notification_action(
                START_JOIN_CATEGORY_ID,
                SYSTEM_DISMISS_ACTION,
                "start:evt-1",
                None
            ),
            Some(NotificationResponse::DismissStart {
                notification_id: "start:evt-1".into()
            })
        );
        assert_eq!(
            parse_notification_action(
                START_JOIN_CATEGORY_ID,
                SYSTEM_DEFAULT_ACTION,
                "start:evt-1",
                None
            ),
            Some(NotificationResponse::OpenMeeting {
                notification_id: "start:evt-1".into()
            })
        );
        assert_eq!(
            parse_notification_action(
                STOP_CATEGORY_ID,
                ACTION_STOP_RECORDING,
                "stop:rec-1",
                Some("rec-1")
            ),
            Some(NotificationResponse::StopRecording {
                recording_id: "rec-1".into()
            })
        );
        assert_eq!(
            parse_notification_action(STOP_CATEGORY_ID, ACTION_KEEP_RECORDING, "stop:rec-1", None),
            Some(NotificationResponse::KeepRecording {
                recording_id: "rec-1".into()
            })
        );
        assert_eq!(
            parse_notification_action(STOP_CATEGORY_ID, SYSTEM_DISMISS_ACTION, "stop:rec-1", None),
            Some(NotificationResponse::KeepRecording {
                recording_id: "rec-1".into()
            })
        );
        assert_eq!(
            parse_notification_action(STOP_CATEGORY_ID, SYSTEM_DEFAULT_ACTION, "stop:rec-1", None),
            Some(NotificationResponse::FocusApp)
        );
        assert_eq!(
            parse_notification_action("other", ACTION_START_RECORDING, "x", None),
            None
        );
        assert_eq!(
            parse_notification_action(STOP_CATEGORY_ID, ACTION_STOP_RECORDING, "bad", None),
            None
        );
    }

    #[test]
    fn unbundled_test_runner_never_touches_user_notification_center() {
        assert!(!is_bundled_macos_app());
        let center = NotificationCenter::new(Arc::new(|_| {}));
        center.show(&RecordingNotification::OfferStart {
            notification_id: "start:test".into(),
            event_ref: None,
            title: "Test".into(),
            attendees: Vec::new(),
            is_scheduled: true,
            join_url: None,
            before_start: false,
        });
        center.dismiss("start:test");
    }
}
