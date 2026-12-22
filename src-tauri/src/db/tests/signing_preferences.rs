use super::*;

const ACCOUNT: &str = "you@example.com";
const FINGERPRINT: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn database() -> Database {
    let db = Database::open_memory();
    db.adopt_account(ACCOUNT).unwrap();
    db
}

#[test]
fn unset_preference_is_none_and_set_preference_round_trips() {
    let db = database();
    assert!(db
        .signing_preference(ACCOUNT, "you@example.com")
        .unwrap()
        .is_none());
    let stored = db
        .set_signing_preference(ACCOUNT, "you@example.com", true, Some(FINGERPRINT))
        .unwrap();
    assert_eq!(
        stored,
        SigningPreference {
            account_id: ACCOUNT.to_string(),
            address: "you@example.com".to_string(),
            sign_by_default: true,
            certificate_fingerprint: Some(FINGERPRINT.to_string()),
        }
    );
    assert_eq!(
        db.signing_preference(ACCOUNT, "you@example.com")
            .unwrap()
            .as_ref(),
        Some(&stored)
    );
    // Setting again replaces the row instead of duplicating it.
    let replaced = db
        .set_signing_preference(ACCOUNT, "you@example.com", false, None)
        .unwrap();
    assert!(!replaced.sign_by_default);
    assert_eq!(replaced.certificate_fingerprint, None);
    assert_eq!(db.all_signing_preferences().unwrap(), vec![replaced]);
}

#[test]
fn address_and_fingerprint_are_normalized_for_storage() {
    let db = database();
    let stored = db
        .set_signing_preference(
            ACCOUNT,
            "  You@Example.COM ",
            true,
            Some(&FINGERPRINT.to_uppercase()),
        )
        .unwrap();
    assert_eq!(stored.address, "you@example.com");
    assert_eq!(stored.certificate_fingerprint.as_deref(), Some(FINGERPRINT));
    // Lookups agree regardless of capitalization.
    assert_eq!(
        db.signing_preference(ACCOUNT, "YOU@EXAMPLE.COM")
            .unwrap()
            .as_ref(),
        Some(&stored)
    );
    // Preferences are per sending address and per account.
    assert!(db
        .signing_preference(ACCOUNT, "alias@example.com")
        .unwrap()
        .is_none());
    assert!(db
        .signing_preference("other@example.com", "you@example.com")
        .unwrap()
        .is_none());
}

#[test]
fn invalid_addresses_and_fingerprints_are_refused() {
    let db = database();
    for address in ["", "no-at-sign", "a b@example.com", "a@example.com "] {
        // Trailing-space input trims to a valid address; only the
        // genuinely invalid shapes are refused.
        let result = db.set_signing_preference(ACCOUNT, address, true, None);
        if address == "a@example.com " {
            assert!(result.is_ok(), "trimmed address should store");
        } else {
            assert!(result.is_err(), "{address:?} should be refused");
        }
    }
    for fingerprint in ["", "abc", &"g".repeat(64), &FINGERPRINT[..63]] {
        assert!(
            db.set_signing_preference(ACCOUNT, "you@example.com", true, Some(fingerprint))
                .is_err(),
            "{fingerprint:?} should be refused"
        );
    }
    assert!(db
        .set_signing_preference("not-an-account", "you@example.com", true, None)
        .is_err());
}

#[test]
fn preferences_are_purged_with_their_account() {
    let db = database();
    db.set_signing_preference(ACCOUNT, "you@example.com", true, Some(FINGERPRINT))
        .unwrap();
    db.remove_account(ACCOUNT).unwrap();
    assert!(db.all_signing_preferences().unwrap().is_empty());
}

#[test]
fn clearing_a_pin_unpins_only_preferences_that_pinned_it() {
    const OTHER: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    let db = database();
    db.set_signing_preference(ACCOUNT, "you@example.com", true, Some(FINGERPRINT))
        .unwrap();
    db.set_signing_preference(ACCOUNT, "alias@example.com", false, Some(FINGERPRINT))
        .unwrap();
    db.set_signing_preference(ACCOUNT, "work@example.com", true, Some(OTHER))
        .unwrap();
    db.set_signing_preference(ACCOUNT, "plain@example.com", true, None)
        .unwrap();

    // Normalization applies here too: an upper-case fingerprint clears.
    assert_eq!(
        db.clear_signing_certificate_pin(&FINGERPRINT.to_uppercase())
            .unwrap(),
        2
    );
    let all = db.all_signing_preferences().unwrap();
    for preference in &all {
        if preference.address == "work@example.com" {
            assert_eq!(
                preference.certificate_fingerprint.as_deref(),
                Some(OTHER),
                "an unrelated pin stays"
            );
        } else {
            assert_eq!(preference.certificate_fingerprint, None);
        }
    }
    // Clearing again changes nothing, and a malformed fingerprint fails.
    assert_eq!(db.clear_signing_certificate_pin(FINGERPRINT).unwrap(), 0);
    assert!(db
        .clear_signing_certificate_pin("not-a-fingerprint")
        .is_err());
}

#[test]
fn all_preferences_are_returned_in_account_address_order() {
    let db = database();
    db.set_signing_preference(ACCOUNT, "work@example.com", true, None)
        .unwrap();
    db.set_signing_preference(ACCOUNT, "you@example.com", false, Some(FINGERPRINT))
        .unwrap();
    let all = db.all_signing_preferences().unwrap();
    assert_eq!(
        all.iter().map(|p| p.address.as_str()).collect::<Vec<_>>(),
        vec!["work@example.com", "you@example.com"]
    );
}
