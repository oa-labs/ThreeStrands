use super::MailSyncActivityEvent;

#[test]
fn serializes_the_shape_the_frontend_listens_for() {
    assert_eq!(
        serde_json::to_value(MailSyncActivityEvent {
            account_id: "a@example.com",
            active: true
        })
        .unwrap(),
        serde_json::json!({ "accountId": "a@example.com", "active": true })
    );
}
