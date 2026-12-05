//! The generated placement table (`src/placement.rs`, written by
//! `scripts/ui-ids-generate.py` from ui.yaml): ordered and unique, and the
//! pilot page's rows equal to the hand-written interim rows they replaced
//! (`docs/goal/ui/README.md` § Offer only what is possible → *The presentation
//! answer*), so the generator changed no caller's answer.

use fauna_core::presentation::{PAGE_SURFACE, Placement, Tier, TierByClass};
use fauna_ui_ids::{PLACEMENTS, placement};

/// The rows the interim module held for the pilot page, verbatim.
fn interim_row(id: &'static str, possibility: Option<&'static str>) -> Placement {
    Placement {
        page: "notifications",
        id,
        tier: TierByClass::all(Tier::First),
        surface: PAGE_SURFACE,
        shown_when: None,
        possibility,
    }
}

#[test]
fn rows_are_sorted_and_unique() {
    for pair in PLACEMENTS.windows(2) {
        assert!(
            (pair[0].page, pair[0].id) < (pair[1].page, pair[1].id),
            "{:?}/{:?} then {:?}/{:?}",
            pair[0].page,
            pair[0].id,
            pair[1].page,
            pair[1].id
        );
    }
}

#[test]
fn the_pilot_rows_equal_the_interim_rows() {
    for want in [
        interim_row(fauna_ui_ids::ERROR_MESSAGE, None),
        interim_row(
            fauna_ui_ids::NOTIFICATION_CLEAR,
            Some("fauna_client_notifications::clear_all_possibility"),
        ),
        interim_row(fauna_ui_ids::NOTIFICATION_COUNT_BADGE, None),
        interim_row(
            fauna_ui_ids::NOTIFICATION_MARK_READ,
            Some("fauna_client_notifications::mark_all_read_possibility"),
        ),
        interim_row(fauna_ui_ids::PAGE_HEADING, None),
    ] {
        assert_eq!(
            placement("notifications", want.id),
            Some(&want),
            "{}",
            want.id
        );
    }
    assert!(placement("notifications", "no-such-id").is_none());
}
