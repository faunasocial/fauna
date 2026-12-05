use adw::prelude::*;

/// A wizard page's left and right margin. It counts toward the page's minimum
/// width, so it stays small enough that a page fits the 320-unit floor
/// (`docs/goal/ui/README.md` § Floors) with room for its content.
pub const PAGE_SIDE_MARGIN: i32 = 16;

/// Let a label wrap at word boundaries, left-aligned, so its text never sets
/// the page's minimum width (`docs/goal/ui/README.md` § Floors).
pub fn wrap_label(label: &gtk::Label) {
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_xalign(0.0);
}

/// Let a button's label wrap, centred, so a long label never sets the page's
/// minimum width. A no-op for a button whose child is not a plain label.
pub fn wrap_button_label(button: &gtk::Button) {
    if let Some(label) = button.child().and_downcast::<gtk::Label>() {
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        label.set_justify(gtk::Justification::Center);
    }
}

/// Let a check or radio button's label wrap, so a long option never sets the
/// page's minimum width. Call it after `set_label`: GTK keeps the label it
/// made there across later `set_label` calls, so the wrap holds, and the
/// button's own `label()` — what the automation agent reads — is untouched.
pub fn wrap_check_label(check: &gtk::CheckButton) {
    let mut child = check.first_child();
    while let Some(w) = child {
        if let Some(label) = w.downcast_ref::<gtk::Label>() {
            wrap_label(label);
        }
        child = w.next_sibling();
    }
}

/// Primary action button — pill, suggested-action, hexpand. Matches
/// identity_choice's "create-identity-button" / "import-identity-button"
/// visual language.
pub fn primary_button(label: &str, testid: &str) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.add_css_class("pill");
    b.add_css_class("suggested-action");
    b.set_hexpand(true);
    crate::testid::set_test_id(&b, testid);
    b
}

/// Secondary action button — pill, no suggested-action accent. Use for
/// back/cancel-style affordances.
pub fn secondary_button(label: &str, testid: &str) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.add_css_class("pill");
    b.set_hexpand(true);
    crate::testid::set_test_id(&b, testid);
    b
}

/// Build a wizard back button with the standard "setup.back" i18n label
/// and the given testid (e.g. "nest-mode-select-back-button").
pub fn back_button(testid: &str) -> gtk::Button {
    let label = crate::i18n::strings::lookup("setup.back")
        .map(|s| s.to_string())
        .unwrap_or_else(|| "Back".to_string());
    let b = gtk::Button::with_label(&label);
    crate::testid::set_test_id(&b, testid);
    b
}

/// Build a horizontal nav row at the bottom of a wizard page.
/// Back is left-aligned; the primary action(s) are right-aligned. The row
/// itself hexpands so the two ends spread to the page width, with a flexible
/// spacer in between. Mutates the buttons it receives (sets `halign` and
/// resets `hexpand`) so callers should build the buttons first, then call
/// `nav_row` and append the returned row to the page.
///
/// For pages with two primary buttons toggled by state (e.g. server's
/// continue/provision pair), pass both — the spacer keeps `back` on the left
/// while both candidates sit on the right; only one is `set_visible(true)`
/// at any given moment.
pub fn nav_row(back: &gtk::Button, primary: &[&gtk::Button]) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_hexpand(true);
    row.set_margin_top(12);

    back.set_halign(gtk::Align::Start);
    back.set_hexpand(false);
    row.append(back);

    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    row.append(&spacer);

    for btn in primary {
        btn.set_halign(gtk::Align::End);
        btn.set_hexpand(false);
        row.append(*btn);
    }

    row
}

/// The by-continuing terms notice — one sentence with the link beside it,
/// appended above a wizard page's bottom row on `invite_request`,
/// `claim_code` and `nest_provisioning` (always) and `handle_entry` (while the
/// shared `terms_notice_visible` is true; the caller toggles the returned
/// box's visibility). The link opens `fauna_core::TERMS_URL` through the one
/// URL opener; nothing is persisted (`terms-and-content-guidelines.md`
/// § The decisions, item 3).
///
/// ui.yaml IDs: `onboarding-terms-notice` (the sentence), `onboarding-terms-link`.
pub fn terms_notice() -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_halign(gtk::Align::Start);
    row.set_margin_top(8);

    let notice = gtk::Label::new(Some(crate::i18n::strings::onboarding::terms::NOTICE));
    notice.set_wrap(true);
    notice.add_css_class("dim-label");
    crate::testid::set_test_id(&notice, fauna_ui_ids::ONBOARDING_TERMS_NOTICE);
    row.append(&notice);

    row.append(&terms_link_button(fauna_ui_ids::ONBOARDING_TERMS_LINK));
    row
}

/// The terms link button — label `settings.terms_link`, opens
/// `fauna_core::TERMS_URL` in the browser. Shared by the onboarding notice and
/// the Settings About row (`settings-terms-link`).
pub fn terms_link_button(testid: &str) -> gtk::Button {
    let link = gtk::Button::with_label(crate::i18n::strings::settings::TERMS_LINK);
    link.add_css_class("flat");
    link.add_css_class("link");
    wrap_button_label(&link);
    crate::testid::set_test_id(&link, testid);
    link.connect_clicked(|_| crate::url_opener::open(fauna_core::TERMS_URL));
    link
}

/// Build a wizard-page outer container that matches identity_choice:
/// vertical box, halign=Center, 32px top/bottom margin, 48px left/right
/// margin. Returns (outer, content) — outer goes into the GTK Stack;
/// callers append children to content.
pub fn wizard_page() -> (gtk::Box, gtk::Box) {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    outer.set_vexpand(true);
    outer.set_valign(gtk::Align::Center);
    outer.set_halign(gtk::Align::Center);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(32);
    content.set_margin_bottom(32);
    content.set_margin_start(PAGE_SIDE_MARGIN);
    content.set_margin_end(PAGE_SIDE_MARGIN);
    content.set_halign(gtk::Align::Center);

    outer.append(&content);
    (outer, content)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Multiple helpers exercised in a single `#[test]` to amortize the
    /// GTK init cost. Cross-test thread coordination is handled by
    /// `run_on_gtk_thread()` (see testid.rs).
    #[test]
    fn widgets_helpers_have_expected_shape() {
        crate::testid::run_on_gtk_thread(|| {
            let primary = primary_button("Verify", "test-verify");
            assert!(primary.css_classes().contains(&"pill".into()));
            assert!(primary.css_classes().contains(&"suggested-action".into()));
            assert_eq!(primary.widget_name(), "test-verify");
            assert!(primary.hexpands());

            let secondary = secondary_button("Back", "test-back");
            assert!(secondary.css_classes().contains(&"pill".into()));
            assert!(!secondary.css_classes().contains(&"suggested-action".into()));
            assert_eq!(secondary.widget_name(), "test-back");

            // nav_row: back on the left, primary on the right, spacer between.
            // Building bare gtk::Buttons matches Task 5 usage (Task 6 swaps to
            // primary_button / secondary_button).
            let back = gtk::Button::with_label("Back");
            let cont = gtk::Button::with_label("Continue");
            let row = nav_row(&back, &[&cont]);
            assert!(row.hexpands());
            assert_eq!(back.halign(), gtk::Align::Start);
            assert!(!back.hexpands());
            assert_eq!(cont.halign(), gtk::Align::End);
            assert!(!cont.hexpands());
            // Three children: back, spacer, primary.
            let mut child_count = 0;
            let mut child = row.first_child();
            while let Some(w) = child {
                child_count += 1;
                child = w.next_sibling();
            }
            assert_eq!(
                child_count, 3,
                "nav_row must contain back + spacer + 1 primary"
            );

            // Multi-primary case (used by ServerPage's continue + provision pair):
            // both candidates appended on the right, spacer keeps back on the left.
            let back2 = gtk::Button::with_label("Back");
            let p1 = gtk::Button::with_label("Continue");
            let p2 = gtk::Button::with_label("Provision");
            let row2 = nav_row(&back2, &[&p1, &p2]);
            let mut count2 = 0;
            let mut c = row2.first_child();
            while let Some(w) = c {
                count2 += 1;
                c = w.next_sibling();
            }
            assert_eq!(
                count2, 4,
                "nav_row with 2 primaries must contain back + spacer + 2 primaries"
            );
        });
    }
}
