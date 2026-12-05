//! Stage 4d: choose providers (`onboarding-provisioning.md` § 3d).
//!
//! **A table** (§ 3d *The table*, the fourth round of 2026-11-22; linux led by
//! the owner's word, `apps/fauna-linux/src/views/onboarding/provider_choice.rs`
//! is the reference). ui.yaml `onboarding.provider_choice`, as the table:
//!
//! - one painted row per provider of the registry plus the last, **Manual**:
//!   the provider's name, its one button `provider-row[<provider-id>]`
//!   (*Connect* — opens the dialog — or, connected, *Disconnect*), then one
//!   cell per goal column (*Domain*, *DNS*, *Server*) holding the radio
//!   `provider-cell[<provider-id>|manual][domain|dns|vps]` where the provider
//!   has the capability, and on a connected registrar whose dialog still holds
//!   the contact form or the note, `provider-contact-button[<provider-id>]`;
//!   the Manual row has no button. The un-keyed `provider-row` is the table.
//! - under the table the summary, one line `provider-goal-row[domain|dns|vps]`
//!   per goal (the un-keyed `provider-goal-row` holds them), then
//!   `dns-no-provider-message`, the status line and Back / Continue.
//! - the dialog `provider-dialog` (link, open-in-browser, help,
//!   `provider-credentials-form-{field}`, Connect, the registrar note or
//!   contact form, a status line, Cancel / Close) is a **modal overlay**: while
//!   it is up it replaces the page — the terminal's pop-up, the conversations
//!   overlays' idiom — never inline in the table. A successful Connect closes
//!   it by itself ([`Wizard::open_provider_dialog`]).
//!
//! **Every rule is the machine's** (§ 3d *Where logic lives*):
//!
//! | Question | Shared getter |
//! |---|---|
//! | Which columns? | `provider_table_goals()` |
//! | Does a row have a radio in a column? Is it the column's selection? | `provider_cell_shown` / `provider_cell_selected` |
//! | Can it be pressed, and if not why? | `provider_cell_possibility` |
//! | The press, buy choice included | `pick_provider_cell` ([`Action::PickProviderCell`]) |
//! | Which goals, covered by whom, at what price? | `goal_rows()` |
//! | Is a provider connected; what does its row still say in words? | `provider_rows()`, `ProviderRow::table_reasons` |
//! | Which fields does a dialog show? | `visible_provider_fields(id)` |
//! | Can Connect be pressed, and if not why? | `connect_provider_possibility(id)` |
//! | Registrar note / contact form? | `provider_registrar_notes_key(id)` / `provider_shows_contact_form(id)` |
//! | Why is Continue dead? | `providers_continue_possibility()` |
//!
//! Which dialog is open is the one piece of state this page keeps
//! (`Wizard::provider_dialog`): it is presentation, like the mail page's
//! armed disable dialog, and decides nothing about coverage.

use fauna_i18n::strings::common;
use fauna_i18n::strings::onboarding::dns_config as dns_t;
use fauna_i18n::strings::onboarding::provider_choice as t;
use fauna_onboarding_machine::{FieldTypePlain, GoalCover, GoalRow, ProviderGoal, ProviderRow};
use fauna_provisioning::providers_generated::PROVIDERS;
use fauna_ui_ids as ids;

use super::{Action, ContactField, Element, Field, Wizard, WizardField, key, localized};

/// The manual row's key in `provider-cell[manual][...]` and a goal line's
/// `provider` attr.
pub const MANUAL: &str = "manual";

/// The width of one goal column: the widest heading and a gap.
const GOAL_COLUMN_WIDTH: usize = 8;

pub fn title() -> String {
    t::TITLE.to_string()
}

pub fn description() -> Vec<String> {
    vec![t::DESCRIPTION.to_string()]
}

/// A provider's display name, or the id for one the registry does not know.
pub fn provider_name(id: &str) -> String {
    if id == MANUAL {
        return t::MANUAL_PROVIDER.to_string();
    }
    PROVIDERS
        .iter()
        .find(|p| p.id.as_str() == id)
        .map(|p| key(p.display_name_key))
        .unwrap_or_else(|| id.to_string())
}

fn goal_key(goal: ProviderGoal) -> &'static str {
    match goal {
        ProviderGoal::Domain => "domain",
        ProviderGoal::Dns => "dns",
        ProviderGoal::Vps => "vps",
    }
}

fn column_title(goal: ProviderGoal) -> &'static str {
    match goal {
        ProviderGoal::Domain => t::COLUMN_DOMAIN,
        ProviderGoal::Dns => t::COLUMN_DNS,
        ProviderGoal::Vps => t::COLUMN_VPS,
    }
}

fn cover_key(cover: &GoalCover) -> String {
    match cover {
        GoalCover::Provider { provider_id } => provider_id.clone(),
        GoalCover::Manual => MANUAL.to_string(),
    }
}

/// A covered goal's summary text: the covering provider and, on registration,
/// the registrar's price after it.
fn goal_cell_text(row: &GoalRow, cover: &GoalCover) -> String {
    let mut text = provider_name(&cover_key(cover));
    if let Some(price) = row.price_cents {
        let cur = row.currency.clone().unwrap_or_else(|| "USD".to_string());
        let first = fauna_onboarding_machine::format_price(price, cur.clone());
        let priced = match row.renewal_cents {
            Some(r) => t::goal_price(&first, &fauna_onboarding_machine::format_price(r, cur)),
            None => t::goal_price_first_year(&first),
        };
        text.push_str(" · ");
        text.push_str(&priced);
    }
    text
}

/// A reason or note from the can-cover computation. `resolve_nested`, not
/// `localized`: its `{provider}` argument is the provider's display-name key.
fn reason_text(text: &fauna_core::localized::LocalizedText) -> String {
    text.resolve_nested(fauna_i18n::strings::lookup)
}

/// The un-id'd line beneath a row: the reasons its cells do not already say
/// (`ProviderRow::table_reasons` — a missing capability is the absent radio,
/// never a sentence; § 3d *The table*, point 8).
fn reason_line(row: &ProviderRow) -> Option<String> {
    let reasons: Vec<String> = row.table_reasons().iter().map(reason_text).collect();
    (!reasons.is_empty()).then(|| reasons.join(" "))
}

/// A blank or padding cell of the table: chrome, never focusable or
/// registered, so the grid aligns without adding to what a driver reads.
fn pad(width: usize) -> Element {
    Element::chrome(" ".repeat(width)).inline()
}

/// The text of the button a row carries, by the machine's row.
fn row_button_text(row: &ProviderRow) -> &'static str {
    if row.connecting {
        t::STATE_CONNECTING
    } else if row.connected {
        t::DISCONNECT
    } else {
        t::CONNECT
    }
}

/// The painted width of a button whose text is `text` (`[ text ]`).
fn button_width(text: &str) -> usize {
    text.chars().count() + 4
}

pub fn elements(w: &Wizard) -> Vec<Element> {
    // The pop-up is modal (point 6): while it is up it is the whole page.
    if let Some(id) = w.open_provider_dialog()
        && let Some(row) = w
            .machine
            .provider_rows()
            .into_iter()
            .find(|r| r.provider_id == id)
    {
        return dialog(w, &row);
    }

    let m = &w.machine;
    let mut out = Vec::new();
    let columns = m.provider_table_goals();
    let rows = m.provider_rows();

    // Column widths, so the radios line up under their headings.
    let name_width = rows
        .iter()
        .map(|r| provider_name(&r.provider_id).chars().count())
        .max()
        .unwrap_or(0)
        + 2;
    let button_col = [t::CONNECT, t::DISCONNECT, t::STATE_CONNECTING]
        .iter()
        .map(|s| button_width(s))
        .max()
        .unwrap_or(0)
        + 2;

    // The table: no text in its top-left corner, the goal headings over
    // their columns (point 4).
    out.push(Element::label(ids::PROVIDER_ROW, ""));
    let within_table = |e: Element| e.within(ids::PROVIDER_ROW, 0);
    out.push(within_table(
        Element::chrome(" ".repeat(name_width + button_col)).starts_row(),
    ));
    for goal in &columns {
        out.push(within_table(
            Element::chrome(format!("{:<GOAL_COLUMN_WIDTH$}", column_title(*goal))).inline(),
        ));
    }

    for row in &rows {
        let id = row.provider_id.clone();
        let manual = id == MANUAL;
        let name = provider_name(&id);
        out.push(within_table(
            Element::chrome(format!("{name:<name_width$}")).starts_row(),
        ));
        // The row's one button (point 5): Connect opens the dialog, and on a
        // connected provider it disconnects. The Manual row has none.
        if manual {
            out.push(within_table(pad(button_col)));
        } else {
            let text = row_button_text(row);
            let action = if row.connected {
                Action::DisconnectProvider(id.clone())
            } else {
                Action::OpenProviderDialog(id.clone())
            };
            out.push(within_table(
                Element::button(format!("provider-row[{id}]"), text, !row.connecting, action)
                    .attr(
                        "state",
                        if row.connected {
                            "connected"
                        } else {
                            "available"
                        },
                    )
                    .inline(),
            ));
            out.push(within_table(pad(
                button_col.saturating_sub(button_width(text))
            )));
        }
        // One radio per cell, each column one group (point 2): shown,
        // selected and pressable are the machine's answers, never this page's.
        for goal in &columns {
            let goal = *goal;
            if !m.provider_cell_shown(id.clone(), goal) {
                out.push(within_table(pad(GOAL_COLUMN_WIDTH)));
                continue;
            }
            let selected = m.provider_cell_selected(id.clone(), goal);
            out.push(within_table(
                Element::radio_gesture(
                    format!("provider-cell[{id}][{}]", goal_key(goal)),
                    "",
                    selected,
                    crate::element::Gesture::Wizard(Action::PickProviderCell(id.clone(), goal)),
                )
                .attr("checked", if selected { "true" } else { "false" })
                .labelled(format!("{name} — {}", column_title(goal)))
                .possible(
                    m.provider_cell_possibility(id.clone(), goal)
                        .resolving_nested_args(fauna_i18n::strings::lookup),
                )
                .inline(),
            ));
            // "( )" is three columns wide.
            out.push(within_table(pad(GOAL_COLUMN_WIDTH.saturating_sub(3))));
        }
        // *Contact details*, only while a connected registrar's dialog still
        // holds something of the person's — the contact form or the note.
        if !manual
            && row.connected
            && (m.provider_shows_contact_form(id.clone())
                || m.provider_registrar_notes_key(id.clone()).is_some())
        {
            out.push(within_table(
                Element::button(
                    format!("provider-contact-button[{id}]"),
                    t::CONTACT_DETAILS,
                    true,
                    Action::OpenProviderDialog(id.clone()),
                )
                .inline(),
            ));
        }
        if row.held {
            out.push(within_table(Element::chrome(t::HELD_CREDENTIAL)));
        }
        if let Some(reason) = reason_line(row) {
            out.push(within_table(Element::chrome(reason)));
        }
    }

    // The summary under the table (point 4): one line per goal, lit when
    // covered, the Domain line covered by Manual when the person brings the
    // domain.
    let goals = m.goal_rows();
    out.push(Element::label(ids::PROVIDER_GOAL_ROW, ""));
    for goal in &columns {
        let goal = *goal;
        let row = goals.iter().find(|r| r.goal == goal);
        let cover = row.and_then(|r| r.cover.clone()).or_else(|| {
            m.provider_cell_selected(MANUAL.into(), goal)
                .then_some(GoalCover::Manual)
        });
        let text = match (&cover, row) {
            (Some(c), Some(r)) => goal_cell_text(r, c),
            (Some(c), None) => provider_name(&cover_key(c)),
            (None, _) => t::GOAL_CELL_OPEN.to_string(),
        };
        let mut el = Element::label(
            format!("provider-goal-row[{}]", goal_key(goal)),
            format!("{}: {text}", column_title(goal)),
        )
        .attr("state", if cover.is_some() { "covered" } else { "open" })
        .within(ids::PROVIDER_GOAL_ROW, 0);
        if let Some(c) = &cover {
            el = el.attr("provider", cover_key(c));
        }
        out.push(el);
    }
    // DNS covered at a provider whose zone the domain does not point at yet
    // (§ 3d, *A zone the domain does not point at*).
    if let Some(note) = goals.iter().find_map(|r| r.note.as_ref()) {
        out.push(Element::chrome(reason_text(note)).within(ids::PROVIDER_GOAL_ROW, 0));
    }

    if m.should_show_no_provider_message() {
        let tld = fauna_onboarding_machine::handle_tld(m.current_handle()).unwrap_or_default();
        out.push(Element::label(
            ids::DNS_NO_PROVIDER_MESSAGE,
            dns_t::no_provider_carries_tld(&tld),
        ));
    }

    // Nested args: `status_contact_missing`'s `{provider}` is the registrar's
    // display-name key, so the status line and the seam's reason name it.
    let answer = m
        .providers_continue_possibility()
        .resolving_nested_args(fauna_i18n::strings::lookup);
    out.push(
        Element::label(
            ids::PROVIDER_CHOICE_STATUS_TEXT,
            answer.reason().map(localized).unwrap_or_default(),
        )
        .attr("explains-unset", ""),
    );
    out.push(Element::button(
        ids::PROVIDER_CHOICE_BACK_BUTTON,
        common::BACK,
        true,
        Action::Back,
    ));
    // Enabled is the seam's to decide (`ui/README.md` § Offer only what is
    // possible, rule 6): the button declares the machine's answer.
    out.push(
        Element::button(
            ids::PROVIDER_CHOICE_CONTINUE_BUTTON,
            common::CONTINUE,
            true,
            Action::ContinueFromProviders,
        )
        .possible(answer),
    );
    out
}

/// The label for one contact field — the page-scoped key set `dns_config`'s
/// form already uses (§ 3d: the form's rules unchanged, only its place).
fn contact_label(f: ContactField) -> &'static str {
    use fauna_i18n::strings::onboarding::dns_config::contact_fields as c;
    match f {
        ContactField::FirstName => c::FIRST_NAME,
        ContactField::LastName => c::LAST_NAME,
        ContactField::Email => c::EMAIL,
        ContactField::Phone => c::PHONE,
        ContactField::Address1 => c::ADDRESS1,
        ContactField::City => c::CITY,
        ContactField::State => c::STATE,
        ContactField::PostalCode => c::POSTAL_CODE,
        ContactField::Country => c::COUNTRY,
    }
}

/// One provider's dialog — the sign-in pop-up, a modal overlay that replaces
/// the page while it is up (§ 3d *The table*, point 6).
fn dialog(w: &Wizard, row: &ProviderRow) -> Vec<Element> {
    let m = &w.machine;
    let id = row.provider_id.clone();
    let within = |e: Element| e.within(ids::PROVIDER_DIALOG, 0);
    let mut out = vec![Element::label(ids::PROVIDER_DIALOG, provider_name(&id))];
    let Some(p) = PROVIDERS.iter().find(|p| p.id.as_str() == id) else {
        return out;
    };
    out.push(within(Element::label(
        ids::PROVIDER_DIALOG_LINK,
        p.signup_url,
    )));
    out.push(within(Element::button(
        ids::PROVIDER_DIALOG_OPEN_BROWSER_BUTTON,
        dns_t::OPEN_IN_BROWSER,
        true,
        Action::OpenSignupUrl(p.signup_url.to_string()),
    )));
    out.push(within(Element::label(
        ids::PROVIDER_DIALOG_HELP_TEXT,
        key(p.help_key),
    )));
    if let Some(notes) = m.provider_registrar_notes_key(id.clone()) {
        out.push(within(Element::label(
            ids::DNS_REGISTRAR_NOTES_TEXT,
            key(&notes),
        )));
    }

    out.push(within(Element::label(ids::PROVIDER_CREDENTIALS_FORM, "")));
    for f in m.visible_provider_fields(id.clone()) {
        let element_id = format!("provider-credentials-form-{}", f.id);
        if f.field_type == FieldTypePlain::HostedAuth {
            out.push(
                Element::button(
                    element_id,
                    m.provider_hosted_auth_button_text(id.clone(), f.id.clone()),
                    true,
                    Action::ProviderHostedAuth(id.clone(), f.id.clone()),
                )
                .possible(m.provider_hosted_auth_possibility(id.clone(), f.id.clone()))
                .labelled(key(&f.label_key))
                .within(ids::PROVIDER_CREDENTIALS_FORM, 0),
            );
            continue;
        }
        let field = WizardField::ProviderCred(id.clone(), f.id.clone());
        out.push(
            Element::input(element_id, w.field(field.clone()), Field::Wizard(field))
                .labelled(key(&f.label_key))
                .within(ids::PROVIDER_CREDENTIALS_FORM, 0),
        );
    }

    // The WHOIS contact form of a registrar that requires one.
    if m.provider_shows_contact_form(id.clone()) {
        out.push(within(Element::label(
            ids::DNS_CONTACT_FORM,
            dns_t::CONTACT_FORM_HEADING,
        )));
        for f in ContactField::ALL {
            let field = WizardField::ProviderContact(f);
            out.push(
                Element::input(f.id(), w.field(field.clone()), Field::Wizard(field))
                    .labelled(contact_label(f))
                    .within(ids::DNS_CONTACT_FORM, 0),
            );
        }
    }

    let status = if row.connecting {
        t::DIALOG_CONNECTING.to_string()
    } else if let Some(e) = &row.error {
        e.clone()
    } else if row.connected {
        t::DIALOG_CONNECTED.to_string()
    } else {
        String::new()
    };
    out.push(within(Element::label(
        ids::PROVIDER_DIALOG_STATUS_TEXT,
        status,
    )));
    // The status line, then *Cancel* and *Connect* on one row under the form
    // (point 6). Reopened on a connected provider, *Cancel* reads *Close* and
    // there is nothing to connect; the row's own button disconnects (point 5).
    let close = if row.connected {
        t::CLOSE
    } else {
        common::CANCEL
    };
    out.push(within(
        Element::button(
            ids::PROVIDER_DIALOG_CLOSE_BUTTON,
            close,
            true,
            Action::CloseProviderDialog,
        )
        .starts_row(),
    ));
    if !row.connected {
        out.push(within(pad(2)));
        out.push(within(
            Element::button(
                ids::PROVIDER_CONNECT_BUTTON,
                t::CONNECT,
                true,
                Action::ConnectProvider(id.clone()),
            )
            .possible(m.connect_provider_possibility(id.clone()))
            .inline(),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use fauna_onboarding_machine::{OnboardingStep, ProviderConnection};

    use crate::element::{Element, Role};

    fn find<'a>(els: &'a [Element], id: &str) -> Option<&'a Element> {
        els.iter().find(|e| e.id == id)
    }

    fn has_attr(e: &Element, k: &str, v: &str) -> bool {
        e.attrs.iter().any(|(a, b)| a == k && b == v)
    }

    fn page(app: &crate::app::App) -> Vec<Element> {
        app.page_elements()
    }

    fn on_page(app: &crate::app::App) {
        app.wizard
            .machine
            .set_current_handle("alice@example.com".into());
        app.wizard
            .machine
            .set_step_for_test(OnboardingStep::ProviderChoice);
    }

    fn hetzner_connected() -> ProviderConnection {
        ProviderConnection {
            connected: true,
            server_checked: true,
            zones: vec![fauna_provisioning::dns::DnsZone {
                id: "z1".into(),
                name: "example.com".into(),
                nameservers: vec![],
            }],
            ..Default::default()
        }
    }

    /// At entry nothing is connected: the summary lines read open, every
    /// registry provider has its Connect button, the Manual row has cells and
    /// no button, and the dead Continue says which goal is still open (rule
    /// 5). The list's own controls are not on the table.
    #[test]
    fn at_entry_the_goals_are_open_and_continue_says_why() {
        let app = crate::app::tests::test_app();
        on_page(&app);
        let els = page(&app);
        for g in ["dns", "vps"] {
            let row = find(&els, &format!("provider-goal-row[{g}]")).expect(g);
            assert!(has_attr(row, "state", "open"));
        }
        assert!(
            find(&els, "provider-goal-row[domain]").is_some(),
            "the Domain line is always on the summary"
        );
        let hetzner = find(&els, "provider-row[hetzner]").expect("the row's button");
        assert_eq!(
            hetzner.text,
            fauna_i18n::strings::onboarding::provider_choice::CONNECT
        );
        assert!(has_attr(hetzner, "state", "available"));
        assert!(
            find(&els, "provider-row[manual]").is_none(),
            "Manual has no button"
        );
        assert!(find(&els, "provider-cell[manual][dns]").is_some());
        assert!(
            find(&els, "provider-cell[manual][vps]").is_none(),
            "Manual rents no server"
        );
        for gone in ["dns-buy-domain-checkbox", "provider-goal-select[dns]"] {
            assert!(find(&els, gone).is_none(), "{gone} is not on the table");
        }
        let cont = find(&els, "provider-choice-continue-button").unwrap();
        assert!(!cont.enabled);
        let status = find(&els, "provider-choice-status-text").unwrap();
        assert!(!status.text.is_empty(), "a dead Continue owes a reason");
        assert!(find(&els, "provider-dialog").is_none(), "no dialog is open");
    }

    /// A cell is a radio: dead until its provider is connected, then the
    /// column's selection where the provider covers the goal; the row's
    /// button reads Disconnect and disconnects.
    #[test]
    fn a_cell_is_a_radio_dead_until_connected_and_selected_where_it_covers() {
        let app = crate::app::tests::test_app();
        on_page(&app);
        let els = page(&app);
        let dns = find(&els, "provider-cell[hetzner][dns]").expect("hetzner runs DNS");
        assert!(matches!(dns.role, Role::Radio { .. }));
        assert!(!dns.enabled, "dead until connected");
        assert!(has_attr(dns, "checked", "false"));

        app.wizard
            .machine
            .set_provider_connection_for_test("hetzner".into(), hetzner_connected());
        let els = page(&app);
        for g in ["dns", "vps"] {
            let cell = find(&els, &format!("provider-cell[hetzner][{g}]")).expect(g);
            assert!(has_attr(cell, "checked", "true"), "{g} selected");
            let line = find(&els, &format!("provider-goal-row[{g}]")).expect(g);
            assert!(
                has_attr(line, "provider", "hetzner"),
                "{g} is covered by hetzner"
            );
        }
        let hetzner = find(&els, "provider-row[hetzner]").unwrap();
        assert!(has_attr(hetzner, "state", "connected"));
        assert_eq!(
            hetzner.text,
            fauna_i18n::strings::onboarding::provider_choice::DISCONNECT
        );
        assert!(
            matches!(
                hetzner.gesture(),
                Some(crate::element::Gesture::Wizard(
                    super::Action::DisconnectProvider(_)
                ))
            ),
            "a connected row's button disconnects"
        );
        assert!(
            find(&els, "provider-choice-continue-button")
                .unwrap()
                .enabled
        );
    }

    /// The row's Connect opens the dialog as a modal overlay — the table is
    /// not painted under it — with Connect dead until the required fields are
    /// typed and Cancel beside it; Cancel shuts it.
    #[test]
    fn a_row_opens_its_dialog_as_an_overlay_and_cancel_shuts_it() {
        let mut app = crate::app::tests::test_app();
        on_page(&app);
        let _ = app
            .wizard
            .prepare(&super::Action::OpenProviderDialog("hetzner".into()));
        let els = page(&app);
        assert!(find(&els, "provider-dialog").is_some());
        assert!(
            find(&els, "provider-row[hetzner]").is_none(),
            "the overlay is the page"
        );
        let connect = find(&els, "provider-connect-button").expect("connect");
        assert!(!connect.enabled, "nothing typed yet");
        assert!(find(&els, "provider-disconnect-button").is_none());
        assert_eq!(
            find(&els, "provider-dialog-close-button").unwrap().text,
            fauna_i18n::strings::common::CANCEL
        );
        assert!(
            els.iter()
                .any(|e| e.id.starts_with("provider-credentials-form-")),
            "the dialog shows the provider's fields"
        );
        let _ = app.wizard.prepare(&super::Action::CloseProviderDialog);
        let els = page(&app);
        assert!(find(&els, "provider-dialog").is_none());
        assert!(find(&els, "provider-row[hetzner]").is_some());
    }

    /// A successful Connect closes the pop-up by itself (point 7), and a
    /// later Disconnect does not bring it back; a dialog reopened on a
    /// connected provider stays until closed, reading Close.
    #[test]
    fn a_successful_connect_closes_the_popup_a_reopened_one_stays() {
        let mut app = crate::app::tests::test_app();
        on_page(&app);
        let _ = app
            .wizard
            .prepare(&super::Action::OpenProviderDialog("hetzner".into()));
        assert!(find(&page(&app), "provider-dialog").is_some());
        app.wizard
            .machine
            .set_provider_connection_for_test("hetzner".into(), hetzner_connected());
        assert!(
            find(&page(&app), "provider-dialog").is_none(),
            "a successful Connect closes the pop-up"
        );
        let _ = app
            .wizard
            .prepare(&super::Action::DisconnectProvider("hetzner".into()));
        app.wizard.machine.disconnect_provider("hetzner".into());
        assert!(
            find(&page(&app), "provider-dialog").is_none(),
            "never reopens"
        );

        app.wizard
            .machine
            .set_provider_connection_for_test("hetzner".into(), hetzner_connected());
        let _ = app
            .wizard
            .prepare(&super::Action::OpenProviderDialog("hetzner".into()));
        let els = page(&app);
        assert!(
            find(&els, "provider-dialog").is_some(),
            "reopened, it stays"
        );
        assert!(find(&els, "provider-connect-button").is_none());
        assert_eq!(
            find(&els, "provider-dialog-close-button").unwrap().text,
            fauna_i18n::strings::onboarding::provider_choice::CLOSE
        );
    }
}
