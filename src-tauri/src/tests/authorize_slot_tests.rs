use super::AuthorizeSlot;

#[tokio::test]
async fn claiming_the_slot_cancels_whatever_it_replaces() {
    let slot = AuthorizeSlot::default();
    let first = slot.claim().await;
    assert!(!first.is_cancelled());
    let second = slot.claim().await;
    assert!(
        first.is_cancelled(),
        "a new claim must cancel the stale one"
    );
    assert!(!second.is_cancelled());
}

#[tokio::test]
async fn releasing_a_superseded_token_does_not_clobber_the_newer_claim() {
    let slot = AuthorizeSlot::default();
    let first = slot.claim().await;
    let second = slot.claim().await;
    // `first` was canceled by `second`'s claim, so its (belated) release
    // must be a no-op rather than clearing `second`'s slot out from
    // under it.
    slot.release(&first).await;
    assert!(!second.is_cancelled());
    slot.release(&second).await;
    // The slot is free again now that its rightful owner released it.
    let third = slot.claim().await;
    assert!(!third.is_cancelled());
}

#[tokio::test]
async fn releasing_the_current_claim_frees_the_slot_for_reuse() {
    let slot = AuthorizeSlot::default();
    let first = slot.claim().await;
    slot.release(&first).await;
    let second = slot.claim().await;
    assert!(
        !second.is_cancelled(),
        "a fresh claim must not start canceled"
    );
}
