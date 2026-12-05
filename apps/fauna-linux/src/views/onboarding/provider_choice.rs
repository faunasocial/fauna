//! Stage 4d of handle-first onboarding: choose providers
//! (`docs/goal/behavior/onboarding-provisioning.md` § 3d).
//!
//! **A table since the owner's direction of 2026-11-22, linux first:** rows
//! are the providers `provider-row[<provider-id>|manual]`, columns are the
//! goals (domain, DNS, server); under the table a summary of the selection,
//! one line `provider-goal-row[domain|dns|vps]` per goal, lit once the goal
//! is covered; each
//! provider cell is one radio `provider-cell[<provider-id>|manual][<goal>]`,
//! one group per column — absent where the provider lacks the capability,
//! dead until it is connected. The manual row's domain radio is *I bring the
//! domain myself* (what the unticked `dns-buy-domain-checkbox` said), so the
//! box and `provider-goal-select` are gone from this page. Beneath:
//! `dns-no-provider-message`, `provider-choice-status-text` and Back /
//! Continue — and,
//! while a provider row is open, its `provider-dialog` (link, open-in-browser,
//! help, `provider-credentials-form-{field}`, Connect / Disconnect, the
//! registrar note or contact form, a status line, Close), presented as a
//! pop-up over the page (an `adw::Dialog`, scrolling inside itself), never
//! inline: an open dialog adds no height to the page. tui led (`apps/fauna-tui/src/wizard/provider_choice.rs`); this is
//! the same element list in GTK's retained mode.
//!
//! **Every rule is the machine's** (§ 3d *Where logic lives*):
//!
//! | Question | Shared getter |
//! |---|---|
//! | Which goals, covered by whom, at what price? | `goal_rows()` |
//! | What can each provider do, is it connected, why can't it cover a goal? | `provider_rows()` |
//! | Offer the buy box? | `can_offer_buy_domain()` |
//! | Which fields does a dialog show? | `visible_provider_fields(id)` |
//! | Can Connect be pressed, and if not why? | `connect_provider_possibility(id)` |
//! | Registrar note / contact form? | `provider_registrar_notes_key(id)` / `provider_shows_contact_form(id)` |
//! | Why is Continue dead? | `providers_continue_blocked_reason()` |
//!
//! Which dialog is open is the one piece of state this page keeps: it is
//! presentation, like tui's `Wizard::provider_dialog`, and decides nothing
//! about coverage.

use fauna_ui_ids as ids;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use adw::prelude::*;
use gtk::{Button, CheckButton, Label, Orientation};

use crate::i18n::resolve_key as resolve;
use crate::i18n::strings::common;
use crate::i18n::strings::onboarding::dns_config as dns_t;
use crate::i18n::strings::onboarding::provider_choice as t;
use crate::testid::{set_test_attr, set_test_id};
use fauna_onboarding_machine::{
    GoalCover, GoalRow, LocalizedText, OnboardingMachine, ProviderGoal, ProviderRow,
};
use fauna_provisioning::PROVIDERS;

use super::generic_provider_form::{self, CredTarget, HostedAuthHandle};

/// The manual row's key in `provider-row[...]` and `provider-goal-select[dns]`.
/// The shared machine's `MANUAL_ROW_ID`.
const MANUAL: &str = "manual";

fn localized(text: &LocalizedText) -> String {
    text.resolve(crate::i18n::strings::lookup)
}

/// A can-cover reason or the DNS goal's note. `resolve_nested`, not
/// `localized`: its `{provider}` argument is the provider's display-name key.
fn reason_text(text: &LocalizedText) -> String {
    text.resolve_nested(crate::i18n::strings::lookup)
}

/// A provider's display name, or the id for one the registry does not know.
fn provider_name(id: &str) -> String {
    if id == MANUAL {
        return t::MANUAL_PROVIDER.to_string();
    }
    PROVIDERS
        .iter()
        .find(|p| p.id.as_str() == id)
        .map(|p| resolve(p.display_name_key))
        .unwrap_or_else(|| id.to_string())
}

fn goal_key(goal: ProviderGoal) -> &'static str {
    match goal {
        ProviderGoal::Domain => "domain",
        ProviderGoal::Dns => "dns",
        ProviderGoal::Vps => "vps",
    }
}

fn cover_key(cover: &GoalCover) -> String {
    match cover {
        GoalCover::Provider { provider_id } => provider_id.clone(),
        GoalCover::Manual => MANUAL.to_string(),
    }
}

/// The goals in column order, every one the table can ever show.
const GOALS: [ProviderGoal; 3] = [ProviderGoal::Domain, ProviderGoal::Dns, ProviderGoal::Vps];

fn column_title(goal: ProviderGoal) -> &'static str {
    match goal {
        ProviderGoal::Domain => t::COLUMN_DOMAIN,
        ProviderGoal::Dns => t::COLUMN_DNS,
        ProviderGoal::Vps => t::COLUMN_VPS,
    }
}

/// The goal in full, as the column heading's and the goal cell's tooltip.
fn goal_name(domain: &str, goal: ProviderGoal) -> String {
    match goal {
        ProviderGoal::Domain => t::goal_domain(domain),
        ProviderGoal::Dns => t::goal_dns(domain),
        ProviderGoal::Vps => t::GOAL_VPS.to_string(),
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

/// The un-id'd line beneath a row: the reasons its cells do not already say
/// (`ProviderRow::table_reasons` — a missing capability is the absent radio,
/// never a sentence).
fn reason_line(row: &ProviderRow) -> Option<String> {
    let reasons: Vec<String> = row.table_reasons().iter().map(reason_text).collect();
    (!reasons.is_empty()).then(|| reasons.join(" "))
}

/// A vertical `Group`-role box: AT-SPI on Linux can omit a plain `Generic`
/// box from the tree, which hides every id inside it from the bridge.
fn group_box(spacing: i32) -> gtk::Box {
    gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(spacing)
        .accessible_role(gtk::AccessibleRole::Group)
        .build()
}

fn wrapped_label(css: Option<&str>) -> Label {
    let l = Label::new(None);
    l.set_wrap(true);
    l.set_xalign(0.0);
    l.set_halign(gtk::Align::Start);
    if let Some(css) = css {
        l.add_css_class(css);
    }
    l
}

/// One provider row's widgets, built once — the registry's rows and the
/// manual row are a fixed list.
struct RowWidgets {
    id: String,
    /// *Connect* / *Disconnect*; `None` on the manual row.
    action: Option<Button>,
    /// Reopens a connected registrar's dialog for its contact form or note.
    contact: Option<Button>,
    held: Label,
    reason: Label,
}

/// One radio of the table: the row's provider as the cover of the column's
/// goal.
struct CellWidgets {
    id: String,
    goal: ProviderGoal,
    radio: CheckButton,
}

/// One column's heading and its cell in the goal row.
struct GoalWidgets {
    goal: ProviderGoal,
    heading: Label,
    cell: Label,
}

/// The open dialog's widgets and the field set its form was built from.
struct Dialog {
    id: String,
    /// The pop-up that holds the dialog's content.
    popup: adw::Dialog,
    notes: Label,
    form: gtk::Box,
    field_ids: Vec<String>,
    hosted_auth: Vec<HostedAuthHandle>,
    connect: Button,
    close: Button,
    /// Opened on a provider that was not connected (its *Connect*), as
    /// against reopened on a connected one (*Contact details*): only the
    /// first closes by itself once the connect succeeds (§ 3d *The table*,
    /// point 7).
    opened_unconnected: bool,
    contact_refresh: Rc<dyn Fn()>,
    status: Label,
}

/// The page's repaint, reachable from a press that changes only this page's
/// own state (opening or closing a dialog) — held weakly, so the widgets the
/// repaint captures do not keep themselves alive through their own handlers.
type RepaintCell = Rc<RefCell<Weak<dyn Fn()>>>;

fn repaint(cell: &RepaintCell) {
    if let Some(f) = cell.borrow().upgrade() {
        f();
    }
}

pub fn build(m: Arc<OnboardingMachine>) -> (gtk::Box, Rc<dyn Fn()>) {
    let root = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .build();
    root.set_margin_top(24);
    root.set_margin_bottom(24);
    root.set_margin_start(super::widgets::PAGE_SIDE_MARGIN);
    root.set_margin_end(super::widgets::PAGE_SIDE_MARGIN);

    let title = Label::new(Some(t::TITLE));
    title.add_css_class("title-2");
    title.set_halign(gtk::Align::Start);
    set_test_id(&title, ids::PAGE_HEADING);
    root.append(&title);

    let description = wrapped_label(Some("fauna-muted"));
    description.set_text(t::DESCRIPTION);
    root.append(&description);

    let error_label = wrapped_label(Some("error"));
    set_test_id(&error_label, ids::ERROR_MESSAGE);
    error_label.set_visible(false);
    root.append(&error_label);

    let unset: Weak<dyn Fn()> = Weak::<fn()>::new();
    let repaint_cell: RepaintCell = Rc::new(RefCell::new(unset));
    let open: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    let no_provider = wrapped_label(None);
    set_test_id(&no_provider, ids::DNS_NO_PROVIDER_MESSAGE);
    no_provider.set_visible(false);
    root.append(&no_provider);

    // -- The table: a heading row, the goal row, then one row per provider
    //    and the manual row. Columns are the goals; a cell is one radio, and
    //    a column's radios are one group. Built once; a repaint moves state,
    //    never widgets, so nothing is torn down under the pointer. --
    let grid = gtk::Grid::builder()
        .column_spacing(12)
        .row_spacing(6)
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    set_test_id(&grid, ids::PROVIDER_ROW);
    let mut goal_widgets: Vec<GoalWidgets> = Vec::new();
    for (i, goal) in GOALS.into_iter().enumerate() {
        let col = 2 + i as i32;
        let heading = Label::new(Some(column_title(goal)));
        heading.add_css_class("heading");
        heading.set_halign(gtk::Align::Start);
        grid.attach(&heading, col, 0, 1, 1);
        // The goal's line of the summary under the table (attached there,
        // below): which provider covers it, or that it is still open.
        let cell = wrapped_label(None);
        set_test_id(&cell, &format!("provider-goal-row[{}]", goal_key(goal)));
        goal_widgets.push(GoalWidgets {
            goal,
            heading,
            cell,
        });
    }
    let separator = gtk::Separator::new(Orientation::Horizontal);
    grid.attach(&separator, 0, 2, 2 + GOALS.len() as i32, 1);

    // A repaint sets the radios; that must not read as a press.
    let syncing = Rc::new(Cell::new(false));
    let mut rows: Vec<RowWidgets> = Vec::new();
    let mut cells: Vec<CellWidgets> = Vec::new();
    let mut group: [Option<CheckButton>; 3] = [None, None, None];
    for (r, row) in m.provider_rows().into_iter().enumerate() {
        let line = 3 + 2 * r as i32;
        let id = row.provider_id.clone();
        let name = Label::new(Some(&provider_name(&id)));
        name.set_halign(gtk::Align::Start);
        if id == MANUAL {
            name.set_tooltip_text(Some(t::MANUAL_ROW_HELP));
        }
        grid.attach(&name, 0, line, 1, 1);
        // The row's button: *Connect* opens the provider's dialog, and on a
        // connected provider it is *Disconnect*. Beside it, only while the
        // connected provider's dialog still has something of the person's —
        // the registrar's contact form or note — the button that reopens it.
        // The manual row has nothing to connect.
        let (action, contact) = if id == MANUAL {
            (None, None)
        } else {
            let buttons = gtk::Box::builder()
                .orientation(Orientation::Horizontal)
                .spacing(6)
                .build();
            let action = Button::with_label(t::CONNECT);
            set_test_id(&action, &format!("provider-row[{id}]"));
            {
                let m = m.clone();
                let id = id.clone();
                let open = open.clone();
                let repaint_cell = repaint_cell.clone();
                action.connect_clicked(move |_| {
                    let connected = m
                        .provider_rows()
                        .iter()
                        .any(|r| r.provider_id == id && r.connected);
                    if connected {
                        m.disconnect_provider(id.clone());
                    } else {
                        *open.borrow_mut() = Some(id.clone());
                    }
                    repaint(&repaint_cell);
                });
            }
            buttons.append(&action);
            let contact = Button::with_label(t::CONTACT_DETAILS);
            set_test_id(&contact, &format!("provider-contact-button[{id}]"));
            contact.set_visible(false);
            {
                let id = id.clone();
                let open = open.clone();
                let repaint_cell = repaint_cell.clone();
                contact.connect_clicked(move |_| {
                    *open.borrow_mut() = Some(id.clone());
                    repaint(&repaint_cell);
                });
            }
            buttons.append(&contact);
            grid.attach(&buttons, 1, line, 1, 1);
            (Some(action), Some(contact))
        };
        for (i, goal) in GOALS.into_iter().enumerate() {
            let radio = CheckButton::new();
            radio.set_halign(gtk::Align::Start);
            match &group[i] {
                Some(leader) => radio.set_group(Some(leader)),
                None => group[i] = Some(radio.clone()),
            }
            set_test_id(&radio, &format!("provider-cell[{id}][{}]", goal_key(goal)));
            {
                let m = m.clone();
                let id = id.clone();
                let syncing = syncing.clone();
                let repaint_cell = repaint_cell.clone();
                radio.connect_toggled(move |b| {
                    if syncing.get() || !b.is_active() {
                        return;
                    }
                    // A refusal reaches `error-message` (rule 7); the repaint
                    // puts the radios back to what the machine holds.
                    m.surface(m.pick_provider_cell(id.clone(), goal));
                    repaint(&repaint_cell);
                });
            }
            grid.attach(&radio, 2 + i as i32, line, 1, 1);
            cells.push(CellWidgets {
                id: id.clone(),
                goal,
                radio,
            });
        }
        let under = gtk::Box::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .build();
        let held = wrapped_label(Some("dim-label"));
        held.set_text(t::HELD_CREDENTIAL);
        held.set_visible(false);
        under.append(&held);
        let reason = wrapped_label(Some("dim-label"));
        reason.set_visible(false);
        under.append(&reason);
        grid.attach(&under, 0, line + 1, 2 + GOALS.len() as i32, 1);
        rows.push(RowWidgets {
            id,
            action,
            contact,
            held,
            reason,
        });
    }
    // A table wider than the window scrolls sideways inside its own
    // container, never the page (`ui/README.md` § Floors).
    let table_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&grid)
        .build();
    root.append(&table_scroll);

    // The summary of the selection, under the table and above the status
    // line and Back / Continue: one line per goal.
    let summary = group_box(2);
    set_test_id(&summary, ids::PROVIDER_GOAL_ROW);
    for g in &goal_widgets {
        summary.append(&g.cell);
    }
    root.append(&summary);

    // DNS covered at a provider whose zone the domain does not point at yet
    // (§ 3d, *A zone the domain does not point at*).
    let goal_note = wrapped_label(Some("dim-label"));
    goal_note.set_visible(false);
    root.append(&goal_note);

    // -- Status line, then Back / Continue. --
    let status = wrapped_label(None);
    set_test_id(&status, ids::PROVIDER_CHOICE_STATUS_TEXT);
    root.append(&status);

    let nav = gtk::Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(gtk::Align::End)
        .build();
    nav.set_margin_top(12);
    let back_btn = Button::with_label(common::BACK);
    set_test_id(&back_btn, ids::PROVIDER_CHOICE_BACK_BUTTON);
    {
        let m = m.clone();
        let open = open.clone();
        back_btn.connect_clicked(move |_| {
            *open.borrow_mut() = None;
            m.back();
        });
    }
    nav.append(&back_btn);
    let continue_btn = Button::with_label(common::CONTINUE);
    continue_btn.add_css_class("suggested-action");
    set_test_id(&continue_btn, ids::PROVIDER_CHOICE_CONTINUE_BUTTON);
    {
        let m = m.clone();
        let open = open.clone();
        let error = error_label.clone();
        continue_btn.connect_clicked(move |_| {
            match m.continue_from_providers() {
                // The machine advances the step → the orchestrator swaps page.
                Ok(()) => *open.borrow_mut() = None,
                Err(e) => crate::settings::render_error_label(&error, Some(&format!("{e}"))),
            }
        });
    }
    nav.append(&continue_btn);
    root.append(&nav);

    let dialog: RefCell<Option<Dialog>> = RefCell::new(None);

    let refresh: Rc<dyn Fn()> = Rc::new({
        let m = m.clone();
        let repaint_cell = repaint_cell.clone();
        move || {
            let domain = m.provider_goal_domain();
            let goals = m.goal_rows();
            let columns = m.provider_table_goals();

            if m.should_show_no_provider_message() {
                let tld =
                    fauna_onboarding_machine::handle_tld(m.current_handle()).unwrap_or_default();
                no_provider.set_text(&dns_t::no_provider_carries_tld(&tld));
                no_provider.set_visible(true);
            } else {
                no_provider.set_visible(false);
            }

            // The goal row: a cell lights up once its goal is covered and
            // names the cover. Registration left to the person (the manual
            // row's radio) is a covered goal too: nothing is bought.
            for g in &goal_widgets {
                let shown = columns.contains(&g.goal);
                g.heading.set_visible(shown);
                g.cell.set_visible(shown);
                if !shown {
                    continue;
                }
                let full = goal_name(&domain, g.goal);
                g.heading.set_tooltip_text(Some(&full));
                g.cell.set_tooltip_text(Some(&full));
                let row = goals.iter().find(|r| r.goal == g.goal);
                let cover = row.and_then(|r| r.cover.clone()).or_else(|| {
                    m.provider_cell_selected(MANUAL.into(), g.goal)
                        .then_some(GoalCover::Manual)
                });
                let text = match (&cover, row) {
                    (Some(c), Some(r)) => goal_cell_text(r, c),
                    (Some(c), None) => provider_name(&cover_key(c)),
                    (None, _) => t::GOAL_CELL_OPEN.to_string(),
                };
                g.cell
                    .set_text(&format!("{}: {text}", column_title(g.goal)));
                if cover.is_some() {
                    g.cell.add_css_class("success");
                    g.cell.remove_css_class("dim-label");
                } else {
                    g.cell.remove_css_class("success");
                    g.cell.add_css_class("dim-label");
                }
                set_test_attr(
                    &g.cell,
                    "state",
                    if cover.is_some() { "covered" } else { "open" },
                );
                match &cover {
                    Some(c) => set_test_attr(&g.cell, "provider", &cover_key(c)),
                    None => crate::testid::clear_test_attr(&g.cell, "provider"),
                }
            }
            let note = goals.iter().find_map(|r| r.note.as_ref());
            goal_note.set_text(&note.map(reason_text).unwrap_or_default());
            goal_note.set_visible(note.is_some());

            // Provider rows, in place.
            let provider_rows = m.provider_rows();
            for w in &rows {
                let Some(row) = provider_rows.iter().find(|r| r.provider_id == w.id) else {
                    continue;
                };
                if let Some(action) = &w.action {
                    let label = if row.connecting {
                        t::STATE_CONNECTING
                    } else if row.connected {
                        t::DISCONNECT
                    } else {
                        t::CONNECT
                    };
                    if action.label().as_deref() != Some(label) {
                        action.set_label(label);
                    }
                    action.set_sensitive(!row.connecting);
                    set_test_attr(
                        action,
                        "state",
                        if row.connected {
                            "connected"
                        } else {
                            "available"
                        },
                    );
                }
                if let Some(contact) = &w.contact {
                    contact.set_visible(
                        row.connected
                            && (m.provider_shows_contact_form(w.id.clone())
                                || m.provider_registrar_notes_key(w.id.clone()).is_some()),
                    );
                }
                w.held.set_visible(row.held);
                match reason_line(row) {
                    Some(text) => {
                        w.reason.set_text(&text);
                        w.reason.set_visible(true);
                    }
                    None => w.reason.set_visible(false),
                }
            }

            // The radios: shown where the provider has the capability,
            // selected where it covers the goal, live once it can — each the
            // machine's answer (`provider_cell_*`), none computed here.
            syncing.set(true);
            for c in &cells {
                let shown =
                    columns.contains(&c.goal) && m.provider_cell_shown(c.id.clone(), c.goal);
                let selected = shown && m.provider_cell_selected(c.id.clone(), c.goal);
                if c.radio.is_active() != selected {
                    c.radio.set_active(selected);
                }
                if shown {
                    crate::possible::paint(
                        &c.radio,
                        None,
                        m.provider_cell_possibility(c.id.clone(), c.goal)
                            .resolving_nested_args(crate::i18n::strings::lookup),
                    );
                } else {
                    c.radio.set_visible(false);
                }
            }
            syncing.set(false);

            // A successful Connect closes the pop-up by itself, at once; a
            // failed one keeps it open with the provider's error (§ 3d *The
            // table*, point 7). A dialog reopened on a connected provider
            // stays until the person closes it.
            let connected_now = dialog.borrow().as_ref().is_some_and(|d| {
                d.opened_unconnected
                    && provider_rows
                        .iter()
                        .any(|r| r.provider_id == d.id && r.connected)
            });
            if connected_now {
                *open.borrow_mut() = None;
            }

            // The dialog: built when a row opens, torn down when it closes.
            let want = open.borrow().clone();
            let have = dialog.borrow().as_ref().map(|d| d.id.clone());
            if want != have {
                // Taken out in a statement of its own: closing the pop-up
                // emits `closed`, whose handler may repaint, and no borrow of
                // `dialog` may be alive then.
                let old = dialog.borrow_mut().take();
                if let Some(old) = old {
                    old.popup.force_close();
                }
                if let Some(id) = want.as_deref() {
                    let d = build_dialog(&m, id, &open, &repaint_cell);
                    d.popup.present(Some(&status));
                    *dialog.borrow_mut() = Some(d);
                }
            }
            if let Some(d) = dialog.borrow_mut().as_mut()
                && let Some(row) = provider_rows.iter().find(|r| r.provider_id == d.id)
            {
                refresh_dialog(d, &m, row);
            }

            // Status line and Continue, from the one answer.
            // Nested args: `status_contact_missing`'s `{provider}` is the
            // registrar's display-name key (onboarding-provisioning.md § 3d).
            let answer = m
                .providers_continue_possibility()
                .resolving_nested_args(crate::i18n::strings::lookup);
            status.set_text(&answer.reason().map(localized).unwrap_or_default());
            crate::possible::paint(&continue_btn, None, answer);

            let msg = m.error_message().filter(|msg| !msg.is_empty());
            crate::settings::render_error_label(&error_label, msg.as_deref());
        }
    });
    *repaint_cell.borrow_mut() = Rc::downgrade(&refresh);

    (root, refresh)
}

/// One provider's dialog — the sign-in pop-up, an `adw::Dialog` over the page
/// whose content scrolls inside it, so it never asks for more than the window.
fn build_dialog(
    m: &Arc<OnboardingMachine>,
    id: &str,
    open: &Rc<RefCell<Option<String>>>,
    repaint_cell: &RepaintCell,
) -> Dialog {
    let opened_unconnected = !m
        .provider_rows()
        .iter()
        .any(|r| r.provider_id == id && r.connected);
    let root = group_box(8);
    root.set_margin_start(24);
    root.set_margin_end(24);
    root.set_margin_top(12);
    root.set_margin_bottom(24);

    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .propagate_natural_height(true)
        .child(&root)
        .build();
    // The scrolling part is the provider's own content; the status line and
    // the buttons are a bar pinned under it, so Cancel and Connect are always
    // in sight however tall the form is.
    let foot = group_box(8);
    foot.set_margin_start(24);
    foot.set_margin_end(24);
    foot.set_margin_top(8);
    foot.set_margin_bottom(16);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&scroll));
    toolbar.add_bottom_bar(&foot);
    set_test_id(&toolbar, ids::PROVIDER_DIALOG);
    let popup = adw::Dialog::builder()
        .title(provider_name(id))
        .content_width(440)
        .child(&toolbar)
        .build();
    // Dismissed by Esc or its own close button: the page's `open` follows, as
    // on `provider-dialog-close-button`. A close the page itself made (another
    // row opened, Back, Continue) has already moved `open` on.
    {
        let open = open.clone();
        let repaint_cell = repaint_cell.clone();
        let id = id.to_string();
        popup.connect_closed(move |_| {
            let ours = open.borrow().as_deref() == Some(id.as_str());
            if ours {
                *open.borrow_mut() = None;
                repaint(&repaint_cell);
            }
        });
    }

    let meta = PROVIDERS.iter().find(|p| p.id.as_str() == id);
    if let Some(p) = meta {
        let link = gtk::LinkButton::with_label(p.signup_url, p.signup_url);
        link.set_halign(gtk::Align::Start);
        // A long address is cut in the middle, never the dialog's width.
        if let Some(label) = link.child().and_downcast::<Label>() {
            label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        }
        set_test_id(&link, ids::PROVIDER_DIALOG_LINK);
        root.append(&link);

        let open_browser = Button::with_label(dns_t::OPEN_IN_BROWSER);
        set_test_id(&open_browser, ids::PROVIDER_DIALOG_OPEN_BROWSER_BUTTON);
        let url = p.signup_url.to_string();
        open_browser.connect_clicked(move |_| crate::url_opener::open(&url));
        open_browser.set_halign(gtk::Align::Start);
        root.append(&open_browser);

        let help = wrapped_label(None);
        help.set_text(&resolve(p.help_key));
        set_test_id(&help, ids::PROVIDER_DIALOG_HELP_TEXT);
        root.append(&help);
    }

    let notes = wrapped_label(Some("fauna-muted"));
    set_test_id(&notes, ids::DNS_REGISTRAR_NOTES_TEXT);
    notes.set_visible(false);
    root.append(&notes);

    let form = group_box(8);
    set_test_id(&form, ids::PROVIDER_CREDENTIALS_FORM);
    root.append(&form);

    let connect = Button::with_label(t::CONNECT);
    connect.add_css_class("suggested-action");
    set_test_id(&connect, ids::PROVIDER_CONNECT_BUTTON);
    {
        let m = m.clone();
        let id = id.to_string();
        connect.connect_clicked(move |btn| {
            // Dead while the checks run; the next tick repaints it.
            btn.set_sensitive(false);
            let m = m.clone();
            let id = id.clone();
            // A failed check is the row's own error, painted on the
            // dialog's status line by the next tick.
            crate::async_helper::run_on_tokio(async move { m.connect_provider(id).await }, |_| {});
        });
    }

    // The WHOIS contact form of a registrar that requires one — `dns_config`'s
    // form, its rules unchanged, in its new place (§ 3d).
    let (contact_form, contact_refresh) = super::dns_config::build_contact_form(
        {
            let m = m.clone();
            let id = id.to_string();
            Rc::new(move |c| m.set_provider_contact(id.clone(), c))
        },
        {
            let m = m.clone();
            let id = id.to_string();
            Rc::new(move || m.provider_shows_contact_form(id.clone()))
        },
        {
            let m = m.clone();
            let id = id.to_string();
            Rc::new(move || m.provider_contact(id.clone()))
        },
    );
    root.append(&contact_form);

    let status = wrapped_label(None);
    set_test_id(&status, ids::PROVIDER_DIALOG_STATUS_TEXT);
    foot.append(&status);

    // One row at the foot: Cancel (Close once connected), then Connect. The
    // row's own button disconnects (§ 3d *The table*, point 5).
    let close = Button::with_label(common::CANCEL);
    set_test_id(&close, ids::PROVIDER_DIALOG_CLOSE_BUTTON);
    {
        let open = open.clone();
        let repaint_cell = repaint_cell.clone();
        close.connect_clicked(move |_| {
            *open.borrow_mut() = None;
            repaint(&repaint_cell);
        });
    }
    let buttons = gtk::Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(gtk::Align::End)
        .build();
    buttons.append(&close);
    buttons.append(&connect);
    foot.append(&buttons);

    Dialog {
        id: id.to_string(),
        popup,
        notes,
        form,
        field_ids: Vec::new(),
        hosted_auth: Vec::new(),
        connect,
        close,
        opened_unconnected,
        contact_refresh,
        status,
    }
}

/// Per-tick repaint of the open dialog from the machine.
fn refresh_dialog(d: &mut Dialog, m: &Arc<OnboardingMachine>, row: &ProviderRow) {
    let target = CredTarget::Provider(d.id.clone());

    // The fields: rebuilt only when the set the machine shows changes, so
    // half-typed values survive every other tick.
    let fields = m.visible_provider_fields(d.id.clone());
    let field_ids: Vec<String> = fields.iter().map(|f| f.id.clone()).collect();
    if field_ids != d.field_ids {
        while let Some(child) = d.form.first_child() {
            d.form.remove(&child);
        }
        d.hosted_auth =
            generic_provider_form::populate_creds_into(&d.form, &fields, m.clone(), &target);
        d.field_ids = field_ids;
    }
    generic_provider_form::refresh_hosted_auth_buttons(&d.hosted_auth, m, &target);

    match m.provider_registrar_notes_key(d.id.clone()) {
        Some(key) => {
            d.notes.set_text(&resolve(&key));
            d.notes.set_visible(true);
        }
        None => d.notes.set_visible(false),
    }

    // The shared answer covers the connect in flight and the empty required
    // field; a connected provider shows Disconnect instead.
    if row.connected {
        d.connect.set_visible(false);
    } else {
        crate::possible::paint(
            &d.connect,
            None,
            m.connect_provider_possibility(d.id.clone()),
        );
    }
    let close = if row.connected {
        t::CLOSE
    } else {
        common::CANCEL
    };
    if d.close.label().as_deref() != Some(close) {
        d.close.set_label(close);
    }
    (d.contact_refresh)();

    let status = if row.connecting {
        t::DIALOG_CONNECTING.to_string()
    } else if let Some(e) = &row.error {
        e.clone()
    } else if row.connected {
        t::DIALOG_CONNECTED.to_string()
    } else {
        String::new()
    };
    d.status.set_text(&status);
}

#[cfg(test)]
mod tests {
    use super::*;
    use fauna_onboarding_machine::observer::NullObserver;
    use fauna_onboarding_machine::{OnboardingStep, ProviderConnection};

    fn find(root: &gtk::Widget, id: &str) -> Option<gtk::Widget> {
        if root.widget_name() == id {
            return Some(root.clone());
        }
        let mut child = root.first_child();
        while let Some(c) = child {
            if let Some(hit) = find(&c, id) {
                return Some(hit);
            }
            child = c.next_sibling();
        }
        None
    }

    fn attr(w: &gtk::Widget, name: &str) -> Option<String> {
        let prefix = format!("test-attr-{name}-");
        w.css_classes()
            .iter()
            .find_map(|c| c.strip_prefix(&prefix).map(str::to_string))
    }

    fn page() -> (Arc<OnboardingMachine>, gtk::Widget, Rc<dyn Fn()>) {
        let m = OnboardingMachine::new(Arc::new(NullObserver));
        m.set_current_handle("alice@example.com".into());
        m.set_step_for_test(OnboardingStep::ProviderChoice);
        let (root, refresh) = build(m.clone());
        refresh();
        (m, root.upcast(), refresh)
    }

    /// At entry nothing is connected: the goal lines read open, every
    /// registry provider has a row plus the manual row, and the dead Continue
    /// says which goal is still open (rule 5).
    #[test]
    fn at_entry_the_goals_are_open_and_continue_says_why() {
        crate::testid::run_on_gtk_thread(|| {
            let (_m, root, _refresh) = page();
            for g in ["dns", "vps"] {
                let row = find(&root, &format!("provider-goal-row[{g}]")).expect(g);
                assert_eq!(attr(&row, "state").as_deref(), Some("open"));
            }
            let domain = find(&root, "provider-goal-row[domain]").unwrap();
            assert!(
                domain.is_visible(),
                "the registration column is always there"
            );
            assert_eq!(
                attr(&domain, "provider").as_deref(),
                Some("manual"),
                "nothing is bought: the domain is the person's own"
            );
            assert!(find(&root, "provider-row[hetzner]").is_some());
            assert!(find(&root, "provider-cell[manual][dns]").is_some());
            let cont = find(&root, ids::PROVIDER_CHOICE_CONTINUE_BUTTON).unwrap();
            assert!(!cont.is_sensitive());
            let status = find(&root, ids::PROVIDER_CHOICE_STATUS_TEXT)
                .and_then(|w| w.downcast::<Label>().ok())
                .unwrap();
            assert!(!status.text().is_empty(), "a dead Continue owes a reason");
            assert!(
                find(&root, ids::PROVIDER_DIALOG).is_none(),
                "no dialog is open"
            );
        });
    }

    /// One connected provider that runs DNS for the domain and rents servers
    /// covers both goals, and Continue goes live.
    #[test]
    fn one_provider_covering_both_goals_makes_continue_live() {
        crate::testid::run_on_gtk_thread(|| {
            let (m, root, refresh) = page();
            m.set_provider_connection_for_test(
                "hetzner".into(),
                ProviderConnection {
                    connected: true,
                    server_checked: true,
                    zones: vec![fauna_provisioning::dns::DnsZone {
                        id: "z1".into(),
                        name: "example.com".into(),
                        nameservers: vec![],
                    }],
                    ..Default::default()
                },
            );
            refresh();
            for g in ["dns", "vps"] {
                let row = find(&root, &format!("provider-goal-row[{g}]")).expect(g);
                assert_eq!(attr(&row, "provider").as_deref(), Some("hetzner"), "{g}");
            }
            let hetzner = find(&root, "provider-row[hetzner]").unwrap();
            assert_eq!(attr(&hetzner, "state").as_deref(), Some("connected"));
            assert!(
                find(&root, ids::PROVIDER_CHOICE_CONTINUE_BUTTON)
                    .unwrap()
                    .is_sensitive()
            );
        });
    }

    /// A refused goal pick is never silent (rule 7): its reason is on the
    /// page's `error-message` at the next paint. Registration is no goal
    /// while no domain is bought, so picking a provider for it is refused.
    #[test]
    fn a_refused_goal_pick_reads_its_reason_from_error_message() {
        crate::testid::run_on_gtk_thread(|| {
            let (m, root, refresh) = page();
            m.surface(m.pick_provider_cell("hetzner".into(), ProviderGoal::Domain));
            refresh();
            let reason = m.error_message().expect("the refusal is on the error line");
            assert!(!reason.is_empty());
            let label = find(&root, ids::ERROR_MESSAGE)
                .and_then(|w| w.downcast::<Label>().ok())
                .expect("error-message");
            assert!(label.is_visible(), "the refusal is painted");
            assert_eq!(label.text().as_str(), reason);
        });
    }

    /// Every provider's dialog fits the floor width (`ui/README.md` § Floors:
    /// a dialog never asks for more than the window), and its buttons are a
    /// bar outside the scrolling content, so they are in sight on the tallest
    /// form.
    #[test]
    fn every_dialog_fits_the_floor_and_pins_its_buttons() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let (_m, root, refresh) = page();
            let window = adw::Window::builder()
                .default_width(600)
                .default_height(550)
                .content(&root)
                .build();
            window.present();
            let top: gtk::Widget = window.clone().upcast();
            let floor = crate::layout_class::floor_px().0;
            let mut wide = Vec::new();
            for p in PROVIDERS.iter() {
                let id = p.id.as_str();
                find(&root, &format!("provider-row[{id}]"))
                    .and_then(|w| w.downcast::<Button>().ok())
                    .unwrap_or_else(|| panic!("{id}"))
                    .emit_clicked();
                refresh();
                let dialog = find(&top, ids::PROVIDER_DIALOG).unwrap_or_else(|| panic!("{id}"));
                let (min, _, _, _) = dialog.measure(gtk::Orientation::Horizontal, -1);
                if min > floor {
                    wide.push(format!("{id}: {min}px"));
                }
                let connect = find(&top, ids::PROVIDER_CONNECT_BUTTON).expect("connect");
                assert!(
                    connect
                        .ancestor(gtk::ScrolledWindow::static_type())
                        .is_none(),
                    "{id}: Connect scrolls with the form"
                );
                find(&top, ids::PROVIDER_DIALOG_CLOSE_BUTTON)
                    .and_then(|w| w.downcast::<Button>().ok())
                    .unwrap()
                    .emit_clicked();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while find(&top, ids::PROVIDER_DIALOG).is_some()
                    && std::time::Instant::now() < deadline
                {
                    glib::MainContext::default().iteration(false);
                }
            }
            assert!(
                wide.is_empty(),
                "dialogs wider than the {floor}px floor: {wide:?}"
            );
            window.destroy();
        });
    }

    /// The table's radios: one per provider and goal, absent where the
    /// provider lacks the capability (the manual row rents no server), dead
    /// until the provider is connected, and selected where it covers the
    /// goal; a press on the manual row's DNS radio moves the column's
    /// selection, and the goal row follows.
    #[test]
    fn a_cell_is_a_radio_dead_until_connected_and_selected_where_it_covers() {
        crate::testid::run_on_gtk_thread(|| {
            let (m, root, refresh) = page();
            let radio = |root: &gtk::Widget, id: &str| {
                find(root, id)
                    .and_then(|w| w.downcast::<CheckButton>().ok())
                    .unwrap_or_else(|| panic!("{id}"))
            };
            let dns = radio(&root, "provider-cell[hetzner][dns]");
            assert!(dns.is_visible() && !dns.is_sensitive(), "not connected yet");
            assert!(!radio(&root, "provider-cell[manual][vps]").is_visible());
            assert!(!radio(&root, "provider-cell[hetzner][domain]").is_visible());

            m.set_provider_connection_for_test(
                "hetzner".into(),
                ProviderConnection {
                    connected: true,
                    server_checked: true,
                    zones: vec![fauna_provisioning::dns::DnsZone {
                        id: "z1".into(),
                        name: "example.com".into(),
                        nameservers: vec![],
                    }],
                    ..Default::default()
                },
            );
            refresh();
            assert!(dns.is_sensitive() && dns.is_active());
            assert!(radio(&root, "provider-cell[hetzner][vps]").is_active());

            let manual = radio(&root, "provider-cell[manual][dns]");
            assert!(manual.is_sensitive() && !manual.is_active());
            manual.set_active(true);
            assert!(!dns.is_active(), "one radio per column");
            let goal = find(&root, "provider-goal-row[dns]").unwrap();
            assert_eq!(attr(&goal, "provider").as_deref(), Some("manual"));
            assert_eq!(attr(&goal, "state").as_deref(), Some("covered"));
        });
    }

    /// Pressing a provider row opens its dialog as a pop-up over the page —
    /// inside the window, not as a child of the page, so it adds no height to
    /// it — with Connect dead until the required fields are typed; Close
    /// shuts it.
    #[test]
    fn a_row_opens_its_dialog_as_a_popup_and_close_shuts_it() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let (_m, root, _refresh) = page();
            let window = adw::Window::builder()
                .default_width(600)
                .default_height(550)
                .content(&root)
                .build();
            window.present();
            let top: gtk::Widget = window.clone().upcast();
            find(&root, "provider-row[hetzner]")
                .and_then(|w| w.downcast::<Button>().ok())
                .unwrap()
                .emit_clicked();
            assert!(
                find(&root, ids::PROVIDER_DIALOG).is_none(),
                "the dialog is not painted inside the page"
            );
            assert!(find(&top, ids::PROVIDER_DIALOG).is_some());
            let connect = find(&top, ids::PROVIDER_CONNECT_BUTTON).expect("connect");
            assert!(!connect.is_sensitive(), "nothing typed yet");
            assert!(
                find(&top, "provider-credentials-form-api-token").is_some(),
                "the dialog shows the provider's fields"
            );
            find(&top, ids::PROVIDER_DIALOG_CLOSE_BUTTON)
                .and_then(|w| w.downcast::<Button>().ok())
                .unwrap()
                .emit_clicked();
            // The pop-up leaves the window once its close has run.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while find(&top, ids::PROVIDER_DIALOG).is_some() && std::time::Instant::now() < deadline
            {
                glib::MainContext::default().iteration(false);
            }
            assert!(find(&top, ids::PROVIDER_DIALOG).is_none());
            window.destroy();
        });
    }

    /// A failed Connect keeps the pop-up open with the provider's error; a
    /// successful one closes it by itself, at once, and the row's button then
    /// reads connected (§ 3d *The table*, point 7).
    #[test]
    fn a_successful_connect_closes_the_popup_a_failed_one_keeps_it() {
        crate::testid::run_on_gtk_thread(|| {
            let _ = adw::init();
            let (m, root, refresh) = page();
            let window = adw::Window::builder()
                .default_width(600)
                .default_height(550)
                .content(&root)
                .build();
            window.present();
            let top: gtk::Widget = window.clone().upcast();
            find(&root, "provider-row[hetzner]")
                .and_then(|w| w.downcast::<Button>().ok())
                .unwrap()
                .emit_clicked();
            assert!(find(&top, ids::PROVIDER_DIALOG).is_some());

            m.set_provider_connection_for_test(
                "hetzner".into(),
                ProviderConnection {
                    error: Some("401 Unauthorized".into()),
                    ..Default::default()
                },
            );
            refresh();
            assert!(
                find(&top, ids::PROVIDER_DIALOG).is_some(),
                "a failed connect stays open"
            );
            let status = find(&top, ids::PROVIDER_DIALOG_STATUS_TEXT)
                .and_then(|w| w.downcast::<Label>().ok())
                .unwrap();
            assert_eq!(status.text().as_str(), "401 Unauthorized");

            m.set_provider_connection_for_test(
                "hetzner".into(),
                ProviderConnection {
                    connected: true,
                    server_checked: true,
                    ..Default::default()
                },
            );
            refresh();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while find(&top, ids::PROVIDER_DIALOG).is_some() && std::time::Instant::now() < deadline
            {
                glib::MainContext::default().iteration(false);
            }
            assert!(
                find(&top, ids::PROVIDER_DIALOG).is_none(),
                "a successful connect closes the pop-up"
            );
            let row = find(&root, "provider-row[hetzner]").unwrap();
            assert_eq!(attr(&row, "state").as_deref(), Some("connected"));
            window.destroy();
        });
    }
}
