use super::allow_in_app_navigation;
use url::Url;

#[test]
fn keeps_only_application_documents_in_the_webview() {
    assert!(allow_in_app_navigation(
        &Url::parse("tauri://localhost/").unwrap()
    ));
    assert!(allow_in_app_navigation(
        &Url::parse("http://tauri.localhost/thread/1").unwrap()
    ));
    assert!(allow_in_app_navigation(
        &Url::parse("about:srcdoc").unwrap()
    ));
}

#[test]
fn rejects_remote_and_active_navigation_from_the_webview() {
    for value in [
        "https://calendar.example/event?action=respond",
        "http://example.com/",
        "mailto:person@example.com",
        "tel:+15551234567",
        "file:///etc/passwd",
        "javascript:alert(1)",
    ] {
        assert!(!allow_in_app_navigation(&Url::parse(value).unwrap()));
    }
}
