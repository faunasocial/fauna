//! Systematic UI-path exploration — tier_1, offline, in-process.
//!
//! The hand-authored tests in this crate (and the e2e suite) each drive ONE
//! specific path and assert ONE specific outcome; three live-user-found bugs
//! (the settings focus-highlight collision, the sidebar return-to-Settings
//! stale sub-page, the Media empty-set dead end) violated no assertion any of
//! them made. This module is the other half of the methodology (convention:
//! `docs/goal/architecture/testing.md` § Cross-app e2e conventions, point 17;
//! design record tracked internally, 2026-08-03):
//! walk many reachable states — exhaustively where the state space is
//! enumerable, randomly (with shrinking) where it is not — and assert GENERAL
//! invariants after every step, instead of one hand-picked final state.
//!
//! The walk drives the same doors a real keystroke or terminal-mouse click
//! drives (`App::handle_key`, `App::click_sidebar`, `App::click_page_element`)
//! — never a private seam — so a bug that lives in the difference between the
//! human path and the agent path (`set_page`'s edge detection was exactly
//! that) is reachable. Everything runs on the offline `authed_app()` fixture:
//! no nest, no IO, deterministic; spawned page ops dial a closed port and
//! their outcomes land in a dropped channel, harmlessly.
//!
//! The invariants here are deliberately few and TRUE BY CONSTRUCTION of the
//! UI model — a checker that cries wolf gets deleted. Each one names the real
//! bug class it catches.

use crate::app::tests::{authed_app, key};
use crate::app::{App, Zone};
use crate::pages::Page;
use crossterm::event::KeyCode;

/// I1 — **at most one painted line ever wears the focus affordance**, and it
/// is exactly the line of the element the focus model says is focused.
///
/// Catches the id-collision class: paint used to compare focus by element ID,
/// and the Settings rail's ~19 deliberately id-less rows all compared equal —
/// a live user's "every menu row is highlighted at once". The count is read
/// through [`crate::ui::focused_line_count`], the exact `element_lines` call
/// the terminal paints through, so the check can never drift from the screen.
fn check_focus_paint(app: &App, ctx: &str) -> Result<(), String> {
    let painted = crate::ui::focused_line_count(app);
    let in_sidebar = app.zone == Zone::Sidebar;
    let expected = usize::from(!in_sidebar && app.focused_index().is_some());
    if painted != expected {
        return Err(format!(
            "{ctx}: {painted} lines paint the focus affordance, expected {expected} \
             (page {:?}, in_sidebar {in_sidebar}, focused_index {:?})",
            app.page,
            app.focused_index(),
        ));
    }
    Ok(())
}

/// I2 — **the focus ring and the element list agree on which element is
/// focused.** [`App::focused`] indexes the focusable-only ring while
/// [`App::focused_index`] is an absolute position in [`App::page_elements`];
/// the two models must resolve to the same element, and that element must be
/// focusable and in bounds.
fn check_focus_model(app: &App, ctx: &str) -> Result<(), String> {
    let Some(i) = app.focused_index() else {
        return Ok(());
    };
    let elements = app.page_elements();
    let Some(absolute) = elements.get(i) else {
        return Err(format!(
            "{ctx}: focused_index {i} out of bounds ({} elements) on {:?}",
            elements.len(),
            app.page
        ));
    };
    if !absolute.focusable() {
        return Err(format!(
            "{ctx}: focused_index {i} lands on a non-focusable {:?} ({:?}) on {:?}",
            absolute.role, absolute.id, app.page
        ));
    }
    let ring = app
        .focused()
        .ok_or_else(|| format!("{ctx}: focused_index is Some({i}) but focused() is None"))?;
    if ring.id != absolute.id || ring.text != absolute.text {
        return Err(format!(
            "{ctx}: ring element ({:?} / {:?}) != absolute element ({:?} / {:?}) at index {i}",
            ring.id, ring.text, absolute.id, absolute.text
        ));
    }
    Ok(())
}

/// I3 — **no input prompts with its own element id.** An unlabelled input's
/// paint falls back to the element id (all a page without labels can offer),
/// which shows a machine string to the human — a live surface really shipped
/// "search-query-field: _" as its prompt (the copy-audit corpus, 2026-08-03).
/// The rule is generic so a NEW page's unlabelled input fails here instead of
/// waiting for the next human report (the dynamic-enforcement half of tui.md
/// § Control vocabulary).
fn check_input_prompts(app: &App, ctx: &str) -> Result<(), String> {
    use crate::element::Role;
    for e in app.page_elements() {
        if matches!(e.role, Role::Input(_) | Role::InputCommit { .. }) && e.label.is_none() {
            return Err(format!(
                "{ctx}: input {:?} has no label — it prompts with its raw element id",
                e.id
            ));
        }
    }
    Ok(())
}

/// I4 — **a back affordance paints as a way out.** Every `*-nav-back` button
/// carries [`crate::element::Element::nav_back`], so it paints `◂ Back` rather
/// than `[ Back ]` (an action) or `Back ▸` (the wrong direction).
///
/// Generic on purpose. The id family is the contract — ui.yaml scopes exactly
/// these two ids as the rail-exit affordance — and the sub-pages carrying them
/// are still multiplying (eight more are queued), so a per-page assertion would
/// be stale the week it was written. This fails the suite on the class instead.
fn check_nav_back(app: &App, ctx: &str) -> Result<(), String> {
    for e in app.page_elements() {
        if e.id.ends_with("-nav-back") && !e.nav_back {
            return Err(format!(
                "{ctx}: {:?} is a back affordance but is not `nav_back` — \
                 it paints as an action, or points forward",
                e.id
            ));
        }
    }
    Ok(())
}

/// I5 — **a one-of-N group either shows which one, or the surface says why
/// not.** Radios form a group (an explicit `group` attr where a page has more
/// than one); a group with no marked member paints N identical `( )` rows and
/// answers nothing, which is precisely the "unknowable" state a live user
/// reported (`apps/tui.md` § Rendering → *Control vocabulary*, rule 1).
///
/// **Two selected is always a bug** — mutually exclusive means one. **Zero**
/// needs a reason on screen, and there are two ways to carry one: the page's
/// `error-message` (the default — the current value genuinely isn't known
/// because the fetch is out or failed), or an explainer declaring
/// `explains-unset` (a first-time choice nobody has made yet — see the contract
/// inside). Either way this is rule 3 — *disabled-with-no-reason is a copy
/// bug* — generalized from disabled controls to state, and the same rule 6
/// (*state legibility is copy's twin*) that the Task-delegation load half was
/// fixed under. Guessing a default instead would paint a value the server may
/// not hold, which is worse than silence.
///
/// Implicit-by-default like [`check_input_prompts`]: a page that declares
/// nothing still gets checked, so the invariant cannot be dodged by omission.
/// Two-plus-group pages opt into `group` and the check follows them.
fn check_radio_groups(app: &App, ctx: &str) -> Result<(), String> {
    use crate::element::Role;
    use std::collections::BTreeMap;

    let attr = |e: &crate::element::Element, k: &str| {
        e.attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone())
    };
    let mut groups: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for e in app.page_elements() {
        let Role::Radio { selected, .. } = &e.role else {
            continue;
        };
        let group = attr(&e, "group").unwrap_or_default();
        let entry = groups.entry(group).or_default();
        entry.0 += 1;
        entry.1 += usize::from(*selected);
    }
    // **The `explains-unset` contract.** Zero-marked has two very different
    // causes, and only one of them is the bug I5 exists to catch:
    //
    //   * A group DISPLAYING a value the app holds — Privacy's inbox mode — is
    //     blank because the value isn't known. That is the caught class: the
    //     page owes the reason, and by default the `error-message` carries it.
    //   * A group ASKING for a first-time choice — the wizard's provider rows —
    //     is blank because the user hasn't chosen yet, which is the whole point
    //     of the screen. Nothing is wrong; what rule 5 wants is the line that
    //     says so ("Choose who hosts your server to continue.").
    //
    // The second kind is excused by the EXPLAINER declaring what it covers:
    // `.attr("explains-unset", <group>)`, matching the group's own `group` attr
    // (`""` for a page's single undeclared group). Deliberately not a boolean
    // opt-out on the rows — an excuse must be a line that is actually ON SCREEN
    // and actually SAYS something, so the check resolves the declaration to a
    // painted element with non-empty text. That keeps the invariant honest in
    // the way it most needed: `dns-status-text` was in exactly this role while
    // returning an EMPTY key in its gating state, painting a blank line beside
    // a dead Continue on all 7 apps (fixed 2026-08-05) — under this contract
    // that regression reds I5 rather than passing as "declared, therefore fine".
    //
    // Declaring on the explainer rather than the rows is also what lets an
    // un-id'd chrome line serve, which rule 5's own exemplars are: ids are
    // ui.yaml's domain and an explainer earns none (`ui/README.md` rule 5).
    let explained = |group: &str| {
        app.page_elements().iter().any(|e| {
            attr(e, "explains-unset").as_deref() == Some(group) && !e.text.trim().is_empty()
        })
    };
    let stated_reason = app.error_line_text().is_some();
    for (group, (total, selected)) in groups {
        let named = if group.is_empty() {
            "the page's undeclared radio group".to_string()
        } else {
            format!("radio group {group:?}")
        };
        if selected > 1 {
            return Err(format!(
                "{ctx}: {named} marks {selected} of {total} options current on {:?} \
                 — mutually exclusive means one",
                app.page
            ));
        }
        if selected == 0 && !stated_reason && !explained(&group) {
            return Err(format!(
                "{ctx}: {named} paints {total} options and marks NONE current on \
                 {:?}, and the surface states no reason — N dead rows that answer \
                 nothing (state legibility is copy's twin)",
                app.page
            ));
        }
    }
    Ok(())
}

/// I6 — **nothing that needs a nest is actuable without one.** No painted
/// affordance whose wire kind is `OnlineOnly` may be enabled while the app has
/// no live connection (W4 (account-data-plane.md § Workstreams) phase 4 — `account-data-plane.md` § The
/// offline-mutation contract, class 3: "UI desensitizes these offline").
///
/// True by construction of the UI model: [`App::page_elements`] runs the gate
/// over every element it returns, so the only way to violate this is to bypass
/// that seam. That is exactly the bug class it catches — a page that builds its
/// own element list somewhere the gate does not reach.
///
/// The whole walk runs on the offline `authed_app()` fixture (module docs), so
/// every state it reaches is a state this invariant genuinely constrains; the
/// online direction is pinned by the unit tests in [`crate::app`].
fn check_offline_gate(app: &App, ctx: &str) -> Result<(), String> {
    for element in app.page_elements() {
        if !element.enabled {
            continue;
        }
        let Some(kind) = element.gesture().and_then(|g| g.wire_kind()) else {
            continue;
        };
        if !fauna_protocol::offline_class::affordance(kind, app.connection_state_word())
            .is_available()
        {
            return Err(format!(
                "{ctx}: {:?} on {:?} is enabled while {} — but it issues {kind}, \
                 which needs a live nest",
                element.id,
                app.page,
                app.connection_state_word(),
            ));
        }
    }
    Ok(())
}

/// I7 — **a declared wire kind is a kind the table knows.** Every kind a
/// painted element's gesture declares must be registered in
/// `fauna_protocol::offline_class`.
///
/// This is I6's silent-failure twin, and the reason it needs its own invariant:
/// [`affordance`](fauna_protocol::offline_class::affordance) reads an
/// unregistered kind as `Available` **on purpose** (its ruling 2 — an older app
/// meeting a future kind must keep its controls live rather than grey out a
/// working button). That forward-compat choice means a *typo* in one of this
/// app's own declarations does not fail: it disables the gate for that
/// affordance and nothing anywhere says so — I6 included, since an ungated
/// element is a passing element. Inside one binary the polarity is the
/// opposite one: tui compiles against this very table, so a kind it declares
/// and the table does not know is a mistake, every time.
///
/// Checked over **every** painted element, enabled or not — a disabled control
/// is exempt from the gate, never from being spelled correctly.
fn check_declared_kinds_registered(app: &App, ctx: &str) -> Result<(), String> {
    for element in app.page_elements() {
        let Some(kind) = element.gesture().and_then(|g| g.wire_kind()) else {
            continue;
        };
        if fauna_protocol::offline_class::offline_class(kind).is_none() {
            return Err(format!(
                "{ctx}: {:?} on {:?} declares the wire kind {kind}, which is not \
                 registered in `fauna_protocol::offline_class` — an unregistered \
                 kind reads as Available, so this affordance is silently ungated",
                element.id, app.page,
            ));
        }
    }
    Ok(())
}

/// I8 — **enabled means possible** (`enabled-means-possible`,
/// `e2e-systematic-ui-walks.md` § Implementation status today, the
/// possibility invariants, layer (a); the rule is `ui/README.md` § Offer only
/// what is possible). Every painted element whose gesture has a shared-Rust
/// possibility predicate is enabled only while that predicate answers
/// *possible*, no element whose predicate answers *absent* is painted at all,
/// and every painted disabled element whose predicate gave a reason has that
/// reason painted on the same surface (its own label, or a line of the page).
///
/// True by construction of the UI model, like I6: [`App::page_elements`]
/// applies each element's answer ([`App::element_possibility`]: the page's
/// declared predicate folded with the offline gate). So the only ways to
/// violate it are a page that builds its elements past the seam, and an
/// app-side condition that disagrees with the predicate. The second includes
/// a page that paints a blocked control without its reason.
pub(crate) fn check_enabled_means_possible(app: &App, ctx: &str) -> Result<(), String> {
    check_possibility_over(app, &app.page_elements(), ctx)
}

/// I8's body over a given element list: the walk hands it
/// [`App::page_elements`]; the red-verification hands it the list from
/// before the seam ran.
fn check_possibility_over(
    app: &App,
    elements: &[crate::element::Element],
    ctx: &str,
) -> Result<(), String> {
    let painted = |text: &str| {
        elements
            .iter()
            .any(|e| e.text == text || e.label.as_deref() == Some(text))
    };
    for element in elements {
        if element.possibility.is_none() {
            continue;
        }
        let answer = app.element_possibility(element);
        if !answer.is_shown() {
            return Err(format!(
                "{ctx}: {:?} on {:?} is painted, but its predicate answers absent \
                 — a choice this person can never make here is offered",
                element.id, app.page,
            ));
        }
        if element.enabled && !answer.is_possible() {
            return Err(format!(
                "{ctx}: {:?} on {:?} is enabled, but its predicate answers {answer:?} \
                 — an affordance offered that cannot succeed",
                element.id, app.page,
            ));
        }
        if !element.enabled
            && let Some(reason) = answer.reason()
        {
            let text = reason.resolve(fauna_i18n::strings::lookup);
            if !painted(&text) {
                return Err(format!(
                    "{ctx}: {:?} on {:?} is disabled for {:?}, and that reason \
                     is painted nowhere on the surface",
                    element.id, app.page, reason.key,
                ));
            }
        }
    }
    Ok(())
}

/// I9 — **shown as answered** (`shown-as-answered`,
/// `e2e-systematic-ui-walks.md` § Implementation status today; the design is
/// `ui/README.md` § Offer only what is possible → *The invariant*). Every
/// element with a placement row is painted on its page exactly as often as its
/// container ([`App::container`], `Presentation::container_on`) says: in the
/// primary area when `Primary` (placed `First`, or a page's own disclosure or
/// Settings row); below the `page-overflow-toggle`, and only while the
/// overflow is open, when `Overflow`; on its own page not at all when
/// `SettingsEntry` or not placed (absent, hidden). The toggle is painted exactly when the page
/// has a back-tier element, so a page whose elements are all first-view
/// paints none. On a Settings sub-page every settings-tier row whose surface
/// names it is painted there, as often as its own page declares it. The
/// hidden-governed half is I10's ([`check_hidden_governed`]), not this one:
/// an element its switch hides is skipped here.
///
/// True by construction, like I8: [`App::page_elements`] is the seam's
/// output. So the only way to violate it is a page that paints past the
/// seam.
pub(crate) fn check_shown_as_answered(app: &App, ctx: &str) -> Result<(), String> {
    check_shown_over(
        app,
        fauna_ui_ids::PLACEMENTS,
        &app.page_elements_ungated(),
        &app.page_elements(),
        ctx,
    )
}

/// The pages the placement pass has placed (`ui/README.md` § Placement, cost
/// and explanation, rule 2): their tiers are the
/// pass's decision, so [`check_table_keeps_layout`] no longer holds them to the
/// layout they paint with no table. A page joins this list in the commit that
/// places it, and the check retires when every page is on it.
pub(crate) const PLACED_PAGES: &[Page] = &[Page::Events];

/// I9's companion for every page not yet placed (`ui/README.md` § Offer only
/// what is possible → *What changes for a page, and what does not*: no build
/// re-shapes a page; the placement pass narrows this check page by page,
/// [`PLACED_PAGES`]): on every state the walk reaches, a page not yet placed
/// paints exactly the list it paints with no placement table at all — same
/// elements, same order, same text, enablement, label and attrs. The generated
/// table is ui.yaml's reading of tui's layout for such a page, so any
/// difference is the table or a container re-shaping a page ahead of its pass.
pub(crate) fn check_table_keeps_layout(app: &App, ctx: &str) -> Result<(), String> {
    if PLACED_PAGES.contains(&app.page) {
        return Ok(());
    }
    let shape = |list: &[crate::element::Element]| -> Vec<String> {
        list.iter()
            .map(|e| {
                format!(
                    "{}|{}|{}|{:?}|{:?}",
                    e.id, e.text, e.enabled, e.label, e.attrs
                )
            })
            .collect()
    };
    let with_table = shape(&app.page_elements());
    let without = shape(&app.page_elements_over(&[]));
    if with_table != without {
        let first = with_table
            .iter()
            .zip(&without)
            .position(|(a, b)| a != b)
            .unwrap_or(with_table.len().min(without.len()));
        return Err(format!(
            "{ctx}: the placement table re-shapes {:?} (sub-page {:?}): from element \
             {first} it paints {:?} where the page without a table paints {:?}",
            app.page,
            app.settings.sub,
            with_table.get(first),
            without.get(first),
        ));
    }
    Ok(())
}

/// I9's body: `declared` is the page's own list (before the seam), `painted`
/// what the page paints; the walk hands it the table, the fixtures a table of
/// other tiers.
fn check_shown_over(
    app: &App,
    table: crate::app::PlacementTable,
    declared: &[crate::element::Element],
    painted: &[crate::element::Element],
    ctx: &str,
) -> Result<(), String> {
    use fauna_core::presentation::{Container, find, settings_rows_on};
    if app.showing_launch_surface() {
        return Ok(());
    }
    let page = app.page.view_name();
    let toggle = fauna_ui_ids::PAGE_OVERFLOW_TOGGLE;
    // id → (expected occurrences, what placed them), over the ids with rows.
    let mut expected: std::collections::BTreeMap<&str, (usize, Vec<Option<Container>>)> =
        std::collections::BTreeMap::new();
    let mut back_ids = Vec::new();
    for element in declared {
        let id = element.id.as_str();
        let Some(row) = find(table, page, id) else {
            continue;
        };
        // An element its switch hides is I10's, not this invariant's.
        if crate::app::relevance_of(Some(row), declared)
            == fauna_core::presentation::Relevance::Hidden
        {
            continue;
        }
        let placed = app.container(table, element, declared);
        let entry = expected.entry(id).or_default();
        entry.1.push(placed);
        match placed {
            Some(Container::Primary) => entry.0 += 1,
            Some(Container::Overflow) => {
                back_ids.push(id);
                if app.overflow_open {
                    entry.0 += 1;
                }
            }
            _ => {}
        }
    }
    // The Settings-entry rows this sub-page owes.
    if app.page == crate::pages::Page::Settings
        && let Some(surface) = app.settings.sub.ui_page_key()
    {
        for row in settings_rows_on(table, surface, app.layout_class()) {
            let Some(home) = crate::pages::Page::from_view_name(row.page) else {
                continue;
            };
            let home_declared = app.page_body_elements_of(home);
            for element in home_declared.iter().filter(|e| e.id == row.id) {
                let placed = app
                    .presentation_on(table, row.page, element, &home_declared)
                    .container_on(row.page);
                let entry = expected.entry(row.id).or_default();
                entry.1.push(placed);
                if placed == Some(Container::SettingsEntry) {
                    entry.0 += 1;
                }
            }
        }
    }
    for (id, (want, placed)) in &expected {
        let count = painted.iter().filter(|e| e.id == *id).count();
        if count != *want {
            return Err(format!(
                "{ctx}: {id:?} on {:?} is painted {count} time(s), but its presentation \
                 places it {placed:?} (overflow open: {}) — {want} occurrence(s)",
                app.page, app.overflow_open,
            ));
        }
    }
    let toggles: Vec<usize> = painted
        .iter()
        .enumerate()
        .filter(|(_, e)| e.id == toggle)
        .map(|(i, _)| i)
        .collect();
    let want_toggle = usize::from(!back_ids.is_empty());
    if toggles.len() != want_toggle {
        return Err(format!(
            "{ctx}: {toggle:?} is painted {} time(s) on {:?}, which has {} back-tier \
             element(s) {back_ids:?} — the overflow is painted exactly when it has one",
            toggles.len(),
            app.page,
            back_ids.len(),
        ));
    }
    if let Some(&at) = toggles.first()
        && app.overflow_open
    {
        for id in &back_ids {
            if !painted[at + 1..].iter().any(|e| e.id == *id) {
                return Err(format!(
                    "{ctx}: the open overflow on {:?} does not paint {id:?} below its toggle",
                    app.page,
                ));
            }
        }
    }
    Ok(())
}

/// I10 — **hidden while its switch is off** (`hidden-governed`,
/// `e2e-systematic-ui-walks.md` § Implementation status today; the rule is
/// `ui/README.md` § Offer only what is possible, rule 2, and its reading
/// *The presentation answer*). For every element of the page whose placement
/// row (`fauna_ui_ids::PLACEMENTS`, the generated table — never a hand copy)
/// names in `shown_when` a switch the page itself declares: while the seam
/// answers it hidden it is painted nowhere on the page, and the seam's answer
/// follows the switch — the same element over the page's list with that
/// switch turned on is answered shown, and with it off hidden. The answer is
/// the seam's own ([`App::presentation_on`]); this invariant only flips the
/// switch it is asked about. Kept apart from I9 (`shown-as-answered`), which
/// skips an element its switch hides, so the two never check the same fact.
/// Switches only: a `shown_when` condition waits on a shared-Rust
/// `condition_holds`, which does not exist yet.
pub(crate) fn check_hidden_governed(app: &App, ctx: &str) -> Result<(), String> {
    check_hidden_over(
        app,
        fauna_ui_ids::PLACEMENTS,
        &app.page_elements_ungated(),
        &app.page_elements(),
        ctx,
    )
}

/// The page's `declared` list with the element `switch` turned on or off:
/// `None` when no such switch (a checkbox or a radio) is declared.
fn with_switch(
    declared: &[crate::element::Element],
    switch: &str,
    on: bool,
) -> Option<Vec<crate::element::Element>> {
    use crate::element::Role;
    let mut flipped = declared.to_vec();
    let mut found = false;
    for element in flipped.iter_mut().filter(|e| e.id == switch) {
        match &mut element.role {
            Role::Checkbox { checked, .. } => *checked = on,
            Role::Radio { selected, .. } => *selected = on,
            _ => continue,
        }
        found = true;
    }
    found.then_some(flipped)
}

/// I10's body, over a given table and lists (the walk hands it the
/// generated table, the fixtures one with a governed row).
fn check_hidden_over(
    app: &App,
    table: crate::app::PlacementTable,
    declared: &[crate::element::Element],
    painted: &[crate::element::Element],
    ctx: &str,
) -> Result<(), String> {
    use fauna_core::presentation::{Relevance, find};
    if app.showing_launch_surface() {
        return Ok(());
    }
    let page = app.page.view_name();
    for element in declared {
        let Some(row) = find(table, page, &element.id) else {
            continue;
        };
        let Some(switch) = row.shown_when else {
            continue;
        };
        let (Some(on), Some(off)) = (
            with_switch(declared, switch, true),
            with_switch(declared, switch, false),
        ) else {
            // A condition, or a switch this state does not paint.
            continue;
        };
        let relevance = |list: &[crate::element::Element]| {
            app.presentation_on(table, page, element, list).relevance
        };
        if relevance(&on) != Relevance::Shown || relevance(&off) != Relevance::Hidden {
            return Err(format!(
                "{ctx}: {:?} on {:?} is governed by the switch {switch:?}, but the seam \
                 answers it {:?} with the switch on and {:?} with it off",
                element.id,
                app.page,
                relevance(&on),
                relevance(&off),
            ));
        }
        if relevance(declared) == Relevance::Hidden && painted.iter().any(|e| e.id == element.id) {
            return Err(format!(
                "{ctx}: {:?} on {:?} is painted while its switch {switch:?} is off \
                 — a hidden element offered",
                element.id, app.page,
            ));
        }
    }
    Ok(())
}

/// L1–L3 — **the layout invariants, at the class the frame is**
/// (`e2e-systematic-ui-walks.md` § Layout classes; the classes are
/// `ui/README.md` § Navigation model's). The frame is drawn at the app's own
/// size through the real `render`, and read three ways:
///
/// - **L1, nothing scrolls sideways**: no page line is wider than the room the
///   pane laid it out in (a tui pane has no sideways scroller, so a wider line
///   is cut off), and the compact bar fits the terminal;
/// - **L2, no painted text has zero area**: the shared
///   `painted-text-has-area` reading (`fauna_e2e_agent::PaintedTextArea`) over
///   the frame's laid-out text is empty;
/// - **L3, every first-view element is reachable without a scroll**: the
///   element the ring sits on is in the viewport — the ring is how a terminal
///   reaches an element, and the viewport follows it;
/// - **L4, a short terminal pins no header**: under 24 rows the pane keeps no
///   title border or blank `error-message` row above its scrolled band — the
///   header scrolls with the content (`ui/README.md` § Navigation model →
///   *Floors — width and height*);
/// - **L5, a short terminal's composer is a third of it at most**: no text
///   input paints more lines than [`crate::layout::FrameSize::input_line_cap`].
///
/// - **L6, every registered status element is on screen**: each global
///   element of the shell's status header (`connection-status`, the
///   `sync-agent-status` lines, `supervised-indicator`) that the frame
///   registers has its text painted on a row of the terminal — a registered
///   element with no painted area is the e2e reading a line the person cannot
///   see (compact once registered both and painted neither).
///
/// Under the floor the frame is the one too-small line and nothing else.
fn check_layout(app: &App, ctx: &str) -> Result<(), String> {
    let (drawn, screen) = crate::ui::draw_screen_at_frame_size(app);
    let frame = app.frame;
    let ctx = format!(
        "{ctx} at {}x{} ({})",
        frame.columns,
        frame.rows,
        app.layout_class().as_str()
    );
    if frame.too_small() {
        if !drawn.page.elements.is_empty() || !drawn.hits.is_empty() {
            return Err(format!(
                "{ctx}: a frame under the floor painted more than its notice"
            ));
        }
        return Ok(());
    }
    let mut registry = crate::automation::Registry::default();
    crate::ui::register_frame(app, &mut registry, &drawn.page);
    for id in crate::ui::STATUS_HEADER_IDS {
        let Some(text) = registry.text_of(id) else {
            continue;
        };
        // The sidebar's status header wraps a long line onto further rows, so
        // the text may read across the pane's column rather than along one row.
        let pane = if app.uses_bar() {
            usize::from(frame.columns)
        } else {
            crate::ui::SIDEBAR_COLUMNS.into()
        };
        let wrapped = screen
            .iter()
            .map(|row| row.chars().take(pane).collect::<String>())
            .map(|cut| cut.trim().to_string())
            .collect::<Vec<_>>()
            .join(" ");
        if !screen.iter().any(|row| row.contains(text)) && !wrapped.contains(text) {
            return Err(format!(
                "{ctx}: {id:?} is registered as {text:?} but painted on no row of {:?}",
                app.page
            ));
        }
    }
    let wide = crate::ui::lines_wider_than_the_pane(app, &drawn.page);
    if let Some(line) = wide.first() {
        return Err(format!(
            "{ctx}: {} page line(s) wider than the pane on {:?}, first {line:?}",
            wide.len(),
            app.page
        ));
    }
    if app.authenticated() && !app.showing_launch_surface() && app.uses_bar() {
        // The width the bar paints at (its own cells, `ui::bar_text_width`).
        let bar = crate::ui::bar_text_width(app);
        if bar > frame.columns {
            return Err(format!("{ctx}: the compact bar is {bar} columns wide"));
        }
    }
    let mut area = fauna_e2e_agent::PaintedTextArea::default();
    area.observe(drawn.page.laid_out_text());
    let starved = area.json();
    if starved["starved"].as_array().is_some_and(|s| !s.is_empty()) {
        return Err(format!(
            "{ctx}: text painted with no area on {:?}: {starved}",
            app.page
        ));
    }
    if frame.is_short() && drawn.page.pinned_header_rows > 0 {
        return Err(format!(
            "{ctx}: a short terminal pins {} header row(s) above {:?}'s scrolled band",
            drawn.page.pinned_header_rows, app.page
        ));
    }
    if let Some(cap) = frame.input_line_cap() {
        for (index, element) in drawn.page.elements.iter().enumerate() {
            let is_input = matches!(
                element.role,
                crate::element::Role::Input(_) | crate::element::Role::InputCommit { .. }
            );
            let lines = drawn.page.span(index).map_or(0, |span| span.count);
            if is_input && lines > cap {
                return Err(format!(
                    "{ctx}: the input {:?} on {:?} paints {lines} lines, over the short \
                     terminal's third ({cap})",
                    element.id, app.page
                ));
            }
        }
    }
    let focused = (app.zone == Zone::Page)
        .then(|| app.focused_index())
        .flatten();
    if let Some(index) = focused
        && drawn.page.in_view(index) == Some(false)
    {
        return Err(format!(
            "{ctx}: the focused element {:?} on {:?} is out of the viewport",
            drawn.page.elements.get(index).map(|e| &e.id),
            app.page
        ));
    }
    Ok(())
}

fn check_all(app: &App, ctx: &str) -> Result<(), String> {
    check_layout(app, ctx)?;
    check_focus_paint(app, ctx)?;
    check_focus_model(app, ctx)?;
    check_input_prompts(app, ctx)?;
    check_nav_back(app, ctx)?;
    check_radio_groups(app, ctx)?;
    check_offline_gate(app, ctx)?;
    check_declared_kinds_registered(app, ctx)?;
    check_enabled_means_possible(app, ctx)?;
    check_shown_as_answered(app, ctx)?;
    check_hidden_governed(app, ctx)?;
    check_table_keeps_layout(app, ctx)?;
    Ok(())
}

/// Navigate to `target` through the REAL sidebar ring — `focus_next`/`focus_prev`
/// in the sidebar zone, where "selection *is* navigation" — never a direct page
/// write. This is the exact human path the stale-sub-page bug lived in (the
/// ring's page writes used to bypass the nav-edge reset).
fn sidebar_ring_to(app: &mut App, target: Page) {
    // Compact: a destination the bar does not carry is reached the human way —
    // the ring to More, then the hub's row (the gated pages through Settings).
    if app.uses_bar() && !crate::layout::BAR_PAGES.contains(&target) {
        if app.page == target {
            return;
        }
        // The gated pages hang off the Settings root; every other one off the hub.
        if matches!(target, Page::Admin | Page::Family) {
            sidebar_ring_to(app, Page::Settings);
        } else {
            ring_to_bar_row(app, Page::More);
        }
        click_page_id(app, target.tab_id());
        assert_eq!(app.page, target, "the compact hub never reached {target:?}");
        return;
    }
    ring_to_bar_row(app, target);
}

/// Click the page element `id` (the first one wearing it), as a terminal-mouse
/// click does.
fn click_page_id(app: &mut App, id: &str) {
    let index = app
        .page_elements()
        .iter()
        .position(|e| e.id == id)
        .unwrap_or_else(|| panic!("no {id} on {:?}", app.page));
    app.click_page_element(index);
}

/// The index of a page's first element of its own body: past compact's
/// `more-back-button`, which a hub destination leads with.
fn body_start(app: &App) -> usize {
    usize::from(
        app.page_elements()
            .first()
            .is_some_and(|e| e.id == fauna_ui_ids::MORE_BACK_BUTTON),
    )
}

/// The sidebar ring (or the compact bar's) moved to `target`, one of its rows.
fn ring_to_bar_row(app: &mut App, target: Page) {
    app.enter_sidebar_zone();
    for _ in 0..app.sidebar_pages().len() {
        if app.page == target {
            return;
        }
        let rows = app.sidebar_pages();
        let cur = rows.iter().position(|p| *p == app.nav_row()).unwrap_or(0);
        let tgt = rows.iter().position(|p| *p == target).unwrap_or(0);
        if tgt > cur {
            app.focus_next();
        } else if tgt < cur {
            app.focus_prev();
        } else {
            // Compact, on a hub destination: the bar already sits on More, so
            // the way back to the hub is pressing that entry.
            app.click_sidebar(tgt);
        }
    }
    assert_eq!(app.page, target, "sidebar ring never reached {target:?}");
}

/// Walk the page's whole focus ring (one full wrap plus a step) in the page
/// zone, checking every stop.
fn walk_full_ring(app: &mut App, ctx: &str) -> Result<(), String> {
    let focusable = app.page_elements().iter().filter(|e| e.focusable()).count();
    for step in 0..=focusable {
        check_all(app, &format!("{ctx}, ring step {step}/{focusable}"))?;
        app.focus_next();
    }
    Ok(())
}

/// The authed fixture with both gated sidebar rows visible: `am_i_admin` (the
/// `fauna.account.am_i_admin` gate, `docs/goal/ui/README.md` § Auth model) and
/// `has_family`. Offline like [`authed_app`] — the admin/family pages render
/// their empty/default states, which is exactly what the gated-surface sweeps
/// and the corpus dump need to see.
fn admin_app() -> App {
    let mut app = authed_app();
    app.am_i_admin = true;
    app.has_family = true;
    app
}

/// The FRESH account: signed in, connected, every first read resolved, and
/// every collection empty — the first-use state the possibility invariants
/// exist for (`e2e-systematic-ui-walks.md` § the possibility invariants: "the
/// existing one and a FRESH account with every collection empty").
///
/// It differs from [`authed_app`] in two ways that matter to I8. It is
/// CONNECTED, so the offline gate (which blocks every online-only control on
/// the offline fixture) does not mask a page's own predicate. And its list
/// reads have RESOLVED to empty, so a page is in its empty state, not its
/// loading state (`ui/README.md` § List pages: loading is not empty). Only
/// pages that keep an explicit loaded bit are set; every other page's state is
/// already its empty default. Spawned ops dial a closed port and their
/// outcomes land in a dropped channel, as on the offline fixture.
fn fresh_account_app() -> App {
    let mut app = authed_app();
    app.connection = fauna_ws_substrate::supervisor::ConnectionState::Connected;
    app.moderation.reports_loaded = true;
    app.admin.reports_loaded = true;
    app.admin.blocked_loaded = true;
    // A freshly claimed account's calendar read before its first-connect key
    // mint lands: a wait, painted as loading (`ui/events.md` § *No calendar
    // to hold an event*, ruling 5).
    app.events.calendars_read = fauna_client_caldav::CalendarsReadState::Unresolved;
    app.notifications.read = fauna_core::possibility::ReadState::Resolved;
    app
}

/// The fresh account with the gated tabs visible, as [`admin_app`] is for
/// the offline fixture.
pub(crate) fn fresh_admin_app() -> App {
    let mut app = fresh_account_app();
    app.am_i_admin = true;
    app.has_family = true;
    app
}

/// Every page the nav reaches at this class: the sidebar's rows, or in
/// compact the bar's, the hub's and the gated pages inside Settings — the same
/// set at every class but the hub itself, which only compact has.
fn destinations(app: &App) -> Vec<Page> {
    if !app.uses_bar() {
        return app.sidebar_pages();
    }
    let mut pages: Vec<Page> = crate::layout::BAR_PAGES.to_vec();
    pages.extend(
        crate::layout::MORE_PAGES
            .iter()
            .copied()
            .filter(|p| *p != Page::Exit),
    );
    if fauna_client_account::admin_entry_possibility(app.am_i_admin).is_shown() {
        pages.push(Page::Admin);
    }
    if app.has_family {
        pages.push(Page::Family);
    }
    pages
}

/// Sweep-1 body: every visible sidebar page, every focus position.
fn sweep_every_sidebar_page(app: &mut App) {
    for page in destinations(app) {
        sidebar_ring_to(app, page);
        check_all(app, &format!("{page:?} (sidebar preview)")).unwrap();
        app.enter_page_zone();
        walk_full_ring(app, &format!("{page:?}")).unwrap();
        app.enter_sidebar_zone();
    }
}

/// Exhaustive sweep 1 — every sidebar page, every focus position: the focus
/// affordance is unique and the focus models agree. Would have caught the
/// settings-highlight collision on its first visit to Settings.
#[tokio::test]
async fn every_sidebar_page_paints_at_most_one_focused_line_at_every_focus_position() {
    sweep_every_sidebar_page(&mut authed_app());
}

/// Sweep 1 over the GATED sidebar rows too — Admin and Family only join
/// [`App::sidebar_pages`] when their gates pass, so the plain fixture's sweep
/// can never reach them and their surfaces would otherwise carry no invariant
/// coverage at all (the Privacy-page precedent: I5's first run found a live
/// defect exactly where no sweep had ever looked).
#[tokio::test]
async fn every_admin_and_family_page_paints_at_most_one_focused_line_too() {
    sweep_every_sidebar_page(&mut admin_app());
}

/// Exhaustive sweep 2 — drill into every focusable child of the Settings rail
/// (the ~21 sub-pages, through their REAL rail-row gestures), walking each
/// surface's whole ring. The rail rows are deliberately id-less, which is
/// exactly why no per-id e2e query can cover this and an in-process sweep can.
#[tokio::test]
async fn every_settings_sub_surface_paints_at_most_one_focused_line() {
    sweep_every_settings_sub_surface(&mut authed_app());
}

/// Sweep-2 body: every Settings rail child, its whole ring, and the surface
/// Esc pops back to.
fn sweep_every_settings_sub_surface(app: &mut App) {
    let (start, rail_len) = {
        sidebar_ring_to(app, Page::Settings);
        app.enter_page_zone();
        (body_start(app), app.page_elements().len())
    };
    for child in start..rail_len {
        // A fresh Settings entry per child: ring away and back — the nav-edge
        // reset itself restores the rail Root baseline.
        sidebar_ring_to(app, Page::Feed);
        sidebar_ring_to(app, Page::Settings);
        assert_eq!(
            app.settings.sub,
            crate::settings::SubPage::Root,
            "re-entering Settings via the sidebar must land on the rail Root"
        );
        app.enter_page_zone();
        app.click_page_element(child);
        walk_full_ring(app, &format!("Settings child {child}")).unwrap();
        // Esc pops whatever the click opened (sub-page, overlay) — and the
        // popped-back surface must uphold the invariants too.
        app.handle_key(key(KeyCode::Esc));
        walk_full_ring(app, &format!("after Esc from Settings child {child}")).unwrap();
    }
}

/// The Devices page with the T16 custody families PAINTED — the offline
/// `authed_app` fixture can only ever walk them empty, so this drives the
/// page's sanctioned fixture door (`inject_custody_facet_for_corpus`, the
/// wizard corpus seam's twin) with all three families in their distinct
/// states (live + pending owner rows, running + stopped holds, a pending
/// offer) and walks the whole ring under the standard invariant bundle —
/// focus, prompts, radio groups, nav-back, the offline gate over the new
/// gestures' declared kinds, and I7's kind registration.
#[tokio::test]
async fn the_devices_custody_families_uphold_the_invariants_when_painted() {
    let mut app = authed_app();
    sidebar_ring_to(&mut app, Page::Settings);
    app.settings.sub = crate::settings::SubPage::Devices;
    app.settings
        .inject_custody_facet_for_corpus(crate::settings::devices::custody_walk_facet());
    app.enter_page_zone();
    check_all(&app, "Devices with custody families painted").unwrap();
    walk_full_ring(&mut app, "Devices custody families").unwrap();
}

/// Exhaustive sweep 3 — the stale-sub-page class: for every Settings rail row,
/// drill in, leave via the REAL sidebar ring, return via the REAL sidebar
/// ring, and require the rail Root — the documented canonical entry state
/// (`set_page`'s nav-edge reset). Red before the `set_page` unification: the
/// ring's direct page writes made the edge check always read false, so a user
/// returning to Settings landed on the stale sub-page "stuck forever".
#[tokio::test]
async fn returning_to_settings_via_the_sidebar_always_lands_on_the_rail_root() {
    let mut app = authed_app();
    sidebar_ring_to(&mut app, Page::Settings);
    app.enter_page_zone();
    let rail_len = app.page_elements().len();
    for child in 0..rail_len {
        sidebar_ring_to(&mut app, Page::Feed);
        sidebar_ring_to(&mut app, Page::Settings);
        app.enter_page_zone();
        app.click_page_element(child);
        // Leave through the ring, return through the ring — the human path.
        sidebar_ring_to(&mut app, Page::Feed);
        sidebar_ring_to(&mut app, Page::Settings);
        assert_eq!(
            app.settings.sub,
            crate::settings::SubPage::Root,
            "sidebar return to Settings after opening child {child} kept a stale sub-page"
        );
        check_all(&app, &format!("Settings re-entry after child {child}")).unwrap();
    }
}

/// Exhaustive sweep 4 — drill into every admin rail row (the tui adaptation of
/// the GUI's admin sidebar-swap; the rows are deliberately id-less like the
/// Settings rail's), walking each sub-page's whole ring. The admin shell is
/// sweep 2's exact structural twin, so it inherits the same blind spot if only
/// hand-authored tests cover it.
#[tokio::test]
async fn every_admin_sub_surface_paints_at_most_one_focused_line() {
    sweep_every_admin_sub_surface(&mut admin_app());
}

/// Sweep-4 body: every admin rail child, its whole ring.
fn sweep_every_admin_sub_surface(app: &mut App) {
    for child in 0..crate::admin::AdminPage::BUILT.len() {
        // A fresh Admin entry per child — the nav-edge reset restores the
        // Dashboard baseline, sweep 2's own re-entry idiom.
        sidebar_ring_to(app, Page::Feed);
        sidebar_ring_to(app, Page::Admin);
        assert_eq!(
            app.admin.sub,
            crate::admin::AdminPage::Dashboard,
            "re-entering Admin via the sidebar must land on the Dashboard"
        );
        app.enter_page_zone();
        app.click_page_element(body_start(app) + child);
        walk_full_ring(app, &format!("Admin child {child}")).unwrap();
    }
}

/// Exhaustive sweep 6 — the possibility invariants on the FRESH account
/// (`e2e-systematic-ui-walks.md` § the possibility invariants, layer (a)):
/// every sidebar page, every Settings and admin sub-surface, every focus
/// position, under the whole invariant bundle, I8 included. The offline
/// fixture runs the same sweeps above. Here the account is connected and
/// every first read has resolved empty, the first-use state where a page
/// offers what nothing can yet succeed at (the zero-calendar Events defect's
/// shape).
#[tokio::test]
async fn a_fresh_account_offers_only_what_is_possible_on_every_page() {
    sweep_every_sidebar_page(&mut fresh_admin_app());
    sweep_every_settings_sub_surface(&mut fresh_account_app());
    sweep_every_admin_sub_surface(&mut fresh_admin_app());
}

/// I8's red-verification, kept as a test: bypass the seam for one gated
/// element and I8 must red. The VPS page's Continue declares the machine's
/// answer and leaves enabling to [`App::page_elements`]; with nothing chosen
/// that answer is blocked. The page's own list, read before the seam ran,
/// has it enabled, and I8 has to say so. The same page through the seam is
/// green, which is the other half: the seam, not the page, disables it.
#[test]
fn enabled_means_possible_reds_on_an_element_that_bypasses_the_seam() {
    let app = wizard_step_to(fauna_onboarding_machine::OnboardingStep::VpsConfig);
    let bypassed = app.wizard.elements();
    let cont = bypassed
        .iter()
        .find(|e| e.id == "vps-config-continue-button")
        .expect("the VPS page paints Continue");
    assert!(
        cont.possibility.as_ref().is_some_and(|p| !p.is_possible()),
        "precondition: nothing is chosen, so the predicate answers blocked"
    );
    let err = check_possibility_over(&app, &bypassed, "bypass")
        .expect_err("I8 must red on a blocked control left enabled");
    assert!(err.contains("vps-config-continue-button"), "{err}");
    check_possibility_over(&app, &app.page_elements(), "through the seam")
        .expect("the seam disables it and the page paints its reason");
}

/// I8 reds on the two other ways a page can break the rule: a control
/// painted while its predicate answers absent, and a blocked control
/// disabled with its reason painted nowhere.
#[test]
fn enabled_means_possible_reds_on_absent_painted_and_on_a_silent_block() {
    use fauna_core::localized::LocalizedText;
    use fauna_core::possibility::Possibility;
    let app = fresh_account_app();
    let button = || {
        crate::element::Element::button(
            "vps-config-continue-button",
            "Continue",
            false,
            crate::wizard::Action::ContinueFromVps,
        )
    };
    let absent = [button().possible(Possibility::Absent)];
    assert!(
        check_possibility_over(&app, &absent, "absent")
            .expect_err("absent must not paint")
            .contains("absent")
    );
    let silent = [button().possible(Possibility::blocked(LocalizedText::key(
        "onboarding.vps_config.status_pick_provider",
    )))];
    assert!(
        check_possibility_over(&app, &silent, "silent")
            .expect_err("a block with no painted reason must red")
            .contains("painted nowhere")
    );
}

/// The Notifications page — the placement table's pilot — on the fresh
/// account: every row of it carries a ui.yaml id and a first-tier row.
fn notifications_app() -> App {
    let mut app = fresh_account_app();
    app.page = Page::Notifications;
    app
}

/// I9's red-verification, kept as a test: bypass the seam for one placed
/// element and I9 must red. `notification-clear` has a placement row; given
/// an answer of *absent*, the seam would drop it, so a list painted past the
/// seam that still carries it is a violation. Through the seam it is green.
#[test]
fn shown_as_answered_reds_on_an_element_that_bypasses_the_seam() {
    use fauna_core::possibility::Possibility;
    let app = notifications_app();
    let mut bypassed = app.page_elements_ungated();
    let clear = bypassed
        .iter_mut()
        .find(|e| e.id == fauna_ui_ids::NOTIFICATION_CLEAR)
        .expect("the Notifications page paints Clear all");
    clear.possibility = Some(Possibility::Absent);
    let err = check_shown_over(
        &app,
        fauna_ui_ids::PLACEMENTS,
        &bypassed,
        &bypassed,
        "bypass",
    )
    .expect_err("I9 must red on a not-placed element painted past the seam");
    assert!(err.contains(fauna_ui_ids::NOTIFICATION_CLEAR), "{err}");
    check_shown_as_answered(&app, "through the seam").expect("the seam paints as answered");
}

/// The fixture table of the container tests: one back-tier and one
/// settings-tier row on the pilot page, the settings-tier one aimed at the
/// `tui-settings` sub-page. Test-only: no real page changes tier.
static CONTAINER_FIXTURE: [fauna_core::presentation::Placement; 2] = [
    fauna_core::presentation::Placement {
        page: "notifications",
        id: fauna_ui_ids::NOTIFICATION_CLEAR,
        tier: fauna_core::presentation::TierByClass::all(fauna_core::presentation::Tier::Back),
        surface: "overflow",
        shown_when: None,
        possibility: None,
    },
    fauna_core::presentation::Placement {
        page: "notifications",
        id: fauna_ui_ids::NOTIFICATION_MARK_READ,
        tier: fauna_core::presentation::TierByClass::all(fauna_core::presentation::Tier::Settings),
        surface: "tui-settings",
        shown_when: None,
        possibility: None,
    },
];

fn ids_of(list: &[crate::element::Element]) -> Vec<String> {
    list.iter().map(|e| e.id.clone()).collect()
}

/// A back-tier and a settings-tier row: both are kept off the first view by
/// the seam, each in its own container, and I9 reds on a list that paints
/// either one there.
#[test]
fn shown_as_answered_keeps_back_and_settings_tiers_off_the_first_view() {
    let app = notifications_app();
    let presented = app.presented_with(&CONTAINER_FIXTURE);
    let first = ids_of(&presented.first);
    assert!(
        !first
            .iter()
            .any(|id| id == fauna_ui_ids::NOTIFICATION_CLEAR),
        "{first:?}"
    );
    assert!(
        !first
            .iter()
            .any(|id| id == fauna_ui_ids::NOTIFICATION_MARK_READ),
        "{first:?}"
    );
    assert_eq!(ids_of(&presented.back), [fauna_ui_ids::NOTIFICATION_CLEAR]);
    assert_eq!(
        ids_of(&presented.settings),
        [fauna_ui_ids::NOTIFICATION_MARK_READ]
    );
    let declared = app.page_elements_ungated();
    check_shown_over(
        &app,
        &CONTAINER_FIXTURE,
        &declared,
        &app.page_elements_over(&CONTAINER_FIXTURE),
        "fixture",
    )
    .expect("the seam paints as answered");
    let err = check_shown_over(
        &app,
        &CONTAINER_FIXTURE,
        &declared,
        &declared,
        "past the seam",
    )
    .expect_err("a back- or settings-tier element on the first view must red");
    assert!(err.contains("time(s)"), "{err}");
}

/// The overflow: one toggle at the end of the page body, closed; opening it
/// paints the back-tier element below the toggle and moves nothing above it;
/// every arrival at the page closes it again. I9 holds in both states and
/// reds on an open overflow missing its element.
#[test]
fn the_overflow_opens_below_its_toggle_and_closes_on_arrival() {
    let mut app = notifications_app();
    let closed = app.page_elements_over(&CONTAINER_FIXTURE);
    let closed_ids = ids_of(&closed);
    assert_eq!(
        closed_ids.last().map(String::as_str),
        Some(fauna_ui_ids::PAGE_OVERFLOW_TOGGLE),
        "the toggle ends the page body: {closed_ids:?}"
    );
    assert!(
        !closed_ids
            .iter()
            .any(|id| id == fauna_ui_ids::NOTIFICATION_CLEAR)
    );
    let toggle = closed.last().unwrap();
    assert!(
        toggle
            .attrs
            .contains(&("state".to_string(), "closed".to_string()))
    );
    let declared = app.page_elements_ungated();
    check_shown_over(&app, &CONTAINER_FIXTURE, &declared, &closed, "closed")
        .expect("closed overflow as answered");

    let crate::element::Role::Button(gesture) = toggle.role.clone() else {
        panic!("the toggle is a button");
    };
    crate::app::gesture_work(&mut app, gesture);
    assert!(app.overflow_open);
    let open = app.page_elements_over(&CONTAINER_FIXTURE);
    let open_ids = ids_of(&open);
    assert_eq!(
        open_ids[..closed_ids.len()],
        closed_ids[..],
        "opening moves nothing above the toggle"
    );
    assert_eq!(
        &open_ids[closed_ids.len()..],
        [fauna_ui_ids::NOTIFICATION_CLEAR]
    );
    assert!(
        open[closed_ids.len() - 1]
            .attrs
            .contains(&("state".to_string(), "open".to_string()))
    );
    check_shown_over(&app, &CONTAINER_FIXTURE, &declared, &open, "open")
        .expect("open overflow as answered");
    check_shown_over(
        &app,
        &CONTAINER_FIXTURE,
        &declared,
        &closed,
        "open, element missing",
    )
    .expect_err("an open overflow that does not paint its element must red");

    app.set_page(Page::Notifications);
    assert!(!app.overflow_open, "a re-arrival closes the overflow");
    app.overflow_open = true;
    app.set_page(Page::Feed);
    assert!(!app.overflow_open, "leaving and arriving closes it too");
}

/// The events page's placement pass (ui.yaml `pages.events.placement`, through
/// the app's own generated table): managing calendars sits behind the page's
/// overflow, the view switcher and New Event stay on the first view, and
/// opening the overflow paints the calendar controls below its toggle.
#[test]
fn events_places_calendar_management_one_step_back() {
    let mut app = fresh_account_app();
    app.set_page(Page::Events);
    let closed = ids_of(&app.page_elements());
    for first in [
        fauna_ui_ids::NEW_EVENT_BTN,
        fauna_ui_ids::CALENDAR_VIEW_AGENDA,
        fauna_ui_ids::EVENTS_PREV_MONTH,
    ] {
        assert!(
            closed.iter().any(|id| id == first),
            "{first} on the first view: {closed:?}"
        );
    }
    assert!(
        !closed.iter().any(|id| id == fauna_ui_ids::NEW_CALENDAR_BTN),
        "new-calendar-btn is one step back: {closed:?}"
    );
    assert_eq!(
        closed.last().map(String::as_str),
        Some(fauna_ui_ids::PAGE_OVERFLOW_TOGGLE),
        "the overflow's toggle ends the page body: {closed:?}"
    );
    app.overflow_open = true;
    let open = ids_of(&app.page_elements());
    let toggle_at = open
        .iter()
        .position(|id| id == fauna_ui_ids::PAGE_OVERFLOW_TOGGLE)
        .expect("the toggle stays");
    assert!(
        open[toggle_at..]
            .iter()
            .any(|id| id == fauna_ui_ids::NEW_CALENDAR_BTN),
        "new-calendar-btn below the open toggle: {open:?}"
    );
    assert!(PLACED_PAGES.contains(&Page::Events));
}

/// The explain component's keyboard journey (`ui/README.md` § Placement, cost
/// and explanation, rule 8): with no explanation `?` does nothing and the
/// footer names no key; with one, the element carries it as its `description`
/// attr, the footer names `?`, `?` opens `explain-text` and `explain-close`
/// right below it with nothing above moving and the focus on the close, Esc
/// closes it with the focus back on the element, F1 opens it, Enter on the
/// close closes it, and leaving the page closes it.
#[test]
fn the_explain_component_opens_and_closes_by_keyboard() {
    let mut app = notifications_app();
    app.enter_page_zone();
    let explained = app.focused().expect("the page has a focusable element");
    let explained_id = explained.id.clone();
    assert!(
        !explained_id.is_empty(),
        "the first focusable element has an id"
    );

    app.handle_key(key(KeyCode::Char('?')));
    assert!(
        app.explain_open.is_none(),
        "no explanation: `?` opens nothing"
    );
    assert!(!crate::ui::nav_key_hints_text(&app).contains("explain"));

    let text = "What this control does, said once.";
    app.test_explanations
        .push((explained_id.clone(), text.to_string()));
    assert_eq!(app.focused().unwrap().explanation(), Some(text));
    assert!(
        app.focused().unwrap().attrs.contains(&(
            crate::element::DESCRIPTION_ATTR.to_string(),
            text.to_string()
        )),
        "the explanation is the element's accessible description"
    );
    assert!(crate::ui::nav_key_hints_text(&app).contains("? explain"));
    let closed = ids_of(&app.page_elements());
    let at = app.focused_index().unwrap();

    app.handle_key(key(KeyCode::Char('?')));
    let open = app.page_elements();
    let open_ids = ids_of(&open);
    assert_eq!(
        open_ids[..=at],
        closed[..=at],
        "nothing above the element moves"
    );
    assert_eq!(
        open_ids[at + 1..at + 3],
        [fauna_ui_ids::EXPLAIN_TEXT, fauna_ui_ids::EXPLAIN_CLOSE]
    );
    assert_eq!(open_ids[at + 3..], closed[at + 1..]);
    assert_eq!(open[at + 1].text, text);
    assert_eq!(app.focused().unwrap().id, fauna_ui_ids::EXPLAIN_CLOSE);

    app.handle_key(key(KeyCode::Esc));
    assert!(app.explain_open.is_none());
    assert_eq!(ids_of(&app.page_elements()), closed);
    assert_eq!(
        app.focused().unwrap().id,
        explained_id,
        "Esc hands the focus back"
    );

    app.handle_key(key(KeyCode::F(1)));
    assert_eq!(app.focused().unwrap().id, fauna_ui_ids::EXPLAIN_CLOSE);
    app.handle_key(key(KeyCode::Enter));
    assert!(
        app.explain_open.is_none(),
        "Enter on explain-close closes it"
    );
    assert_eq!(app.focused().unwrap().id, explained_id);

    app.handle_key(key(KeyCode::Char('?')));
    assert!(app.explain_open.is_some());
    app.set_page(Page::Feed);
    assert!(app.explain_open.is_none(), "leaving the page closes it");
}

/// The Settings entry: a settings-tier row is painted on the Settings
/// sub-page its surface names, after the sub-page's own elements and with
/// its own id, and nowhere else — not on its own page, not on another
/// sub-page. I9 holds on that sub-page and reds when the entry is missing.
#[test]
fn the_settings_entry_paints_the_row_on_its_sub_page_only() {
    let mut app = notifications_app();
    assert!(
        !ids_of(&app.page_elements_over(&CONTAINER_FIXTURE))
            .iter()
            .any(|id| id == fauna_ui_ids::NOTIFICATION_MARK_READ),
        "not painted on its own page"
    );
    app.page = Page::Settings;
    app.settings.sub = crate::settings::SubPage::TuiSettings;
    let own = ids_of(&app.page_elements());
    let painted = app.page_elements_over(&CONTAINER_FIXTURE);
    let ids = ids_of(&painted);
    assert_eq!(
        ids[..own.len()],
        own[..],
        "the sub-page's own elements first"
    );
    assert_eq!(&ids[own.len()..], [fauna_ui_ids::NOTIFICATION_MARK_READ]);
    let declared = app.page_elements_ungated();
    check_shown_over(
        &app,
        &CONTAINER_FIXTURE,
        &declared,
        &painted,
        "tui-settings",
    )
    .expect("the entry is painted as answered");
    let err = check_shown_over(&app, &CONTAINER_FIXTURE, &declared, &declared, "no entry")
        .expect_err("a sub-page missing its entry must red");
    assert!(err.contains(fauna_ui_ids::NOTIFICATION_MARK_READ), "{err}");

    app.settings.sub = crate::settings::SubPage::Root;
    assert!(
        !ids_of(&app.page_elements_over(&CONTAINER_FIXTURE))
            .iter()
            .any(|id| id == fauna_ui_ids::NOTIFICATION_MARK_READ),
        "not painted on a sub-page its surface does not name"
    );
}

/// The fixture table of the hidden-governed tests: the Web sub-page's URL
/// row governed by its subdomain switch. Test-only: no real element declares
/// `shown_when` yet, so without it I10 would hold vacuously.
static GOVERNED_FIXTURE: [fauna_core::presentation::Placement; 1] =
    [fauna_core::presentation::Placement {
        page: "settings",
        id: fauna_ui_ids::WEB_SETTINGS_SUBDOMAIN_URL,
        tier: fauna_core::presentation::TierByClass::all(fauna_core::presentation::Tier::First),
        surface: fauna_core::presentation::PAGE_SURFACE,
        shown_when: Some(fauna_ui_ids::WEB_SETTINGS_SUBDOMAIN_TOGGLE),
        possibility: None,
    }];

/// The Web settings sub-page with its subdomain switch `on`, and a URL row the
/// page paints whatever the switch says.
fn web_settings_app(on: bool) -> App {
    let mut app = fresh_account_app();
    app.page = Page::Settings;
    app.settings.sub = crate::settings::SubPage::Web;
    app.settings.web.view = Some(fauna_client_web::SubdomainView {
        enabled: on,
        url: Some("https://fixture.example.org".to_string()),
        disabled_reason: None,
    });
    app
}

/// I10's non-vacuity fixture: with the switch off the seam hides the
/// governed row, with it on the row appears below the switch, and I10 (and
/// I9 beside it) hold in both states.
#[test]
fn hidden_governed_hides_while_the_switch_is_off_and_shows_when_on() {
    let url = fauna_ui_ids::WEB_SETTINGS_SUBDOMAIN_URL;
    let switch = fauna_ui_ids::WEB_SETTINGS_SUBDOMAIN_TOGGLE;
    for on in [false, true] {
        let app = web_settings_app(on);
        let declared = app.page_elements_ungated();
        assert!(
            declared.iter().any(|e| e.id == url),
            "precondition: the page itself paints the URL row (switch on: {on})"
        );
        let painted = app.page_elements_over(&GOVERNED_FIXTURE);
        let ids = ids_of(&painted);
        let at = ids.iter().position(|id| id == url);
        if on {
            let below = ids
                .iter()
                .position(|id| id == switch)
                .expect("the switch is painted");
            assert!(
                at.is_some_and(|at| at > below),
                "shown below the switch: {ids:?}"
            );
        } else {
            assert!(at.is_none(), "hidden while the switch is off: {ids:?}");
        }
        let ctx = format!("switch on: {on}");
        check_hidden_over(&app, &GOVERNED_FIXTURE, &declared, &painted, &ctx)
            .expect("I10 holds through the seam");
        check_shown_over(&app, &GOVERNED_FIXTURE, &declared, &painted, &ctx)
            .expect("I9 holds beside it");
    }
}

/// I10's red-verification: a page that paints the governed row past the seam
/// while its switch is off is refused.
#[test]
fn hidden_governed_reds_on_an_element_painted_while_its_switch_is_off() {
    let app = web_settings_app(false);
    let declared = app.page_elements_ungated();
    let err = check_hidden_over(
        &app,
        &GOVERNED_FIXTURE,
        &declared,
        &declared,
        "past the seam",
    )
    .expect_err("a hidden element painted must red");
    assert!(
        err.contains(fauna_ui_ids::WEB_SETTINGS_SUBDOMAIN_URL) && err.contains("is painted"),
        "{err}"
    );
}

/// A page whose elements are all first-tier paints no overflow toggle: the
/// pilot page over the real table, and every Settings sub-page with no entry.
#[test]
fn a_first_tier_only_page_paints_no_overflow_toggle() {
    let app = notifications_app();
    let ids = ids_of(&app.page_elements());
    assert!(
        !ids.iter()
            .any(|id| id == fauna_ui_ids::PAGE_OVERFLOW_TOGGLE),
        "{ids:?}"
    );
    check_shown_as_answered(&app, "pilot").expect("I9 over the real table");
}

/// The pilot page's element list is the same through the presentation seam
/// as through the possibility seam alone: placement rows that encode today's
/// layout change nothing.
#[test]
fn the_pilot_page_is_unchanged_by_its_placement_rows() {
    let app = notifications_app();
    let mut before = app.page_elements_ungated();
    app.apply_possibility_seam(&mut before);
    let shape = |list: &[crate::element::Element]| -> Vec<String> {
        list.iter()
            .map(|e| {
                format!(
                    "{}|{}|{}|{:?}|{:?}",
                    e.id, e.text, e.enabled, e.label, e.attrs
                )
            })
            .collect()
    };
    let after = app.page_elements();
    assert_eq!(shape(&before), shape(&after));
    for id in [
        fauna_ui_ids::PAGE_HEADING,
        fauna_ui_ids::NOTIFICATION_COUNT_BADGE,
        fauna_ui_ids::NOTIFICATION_MARK_READ,
        fauna_ui_ids::NOTIFICATION_CLEAR,
    ] {
        assert!(
            fauna_ui_ids::placement("notifications", id).is_some(),
            "{id} has a row"
        );
        assert!(after.iter().any(|e| e.id == id), "{id} is painted");
    }
}

// ---------------------------------------------------------------------------
// The copy-audit corpus dump — a reader, not an invariant.
// ---------------------------------------------------------------------------

/// One element's row in the corpus table: kind, id, enabled, and the texts a
/// human or driver reads off it.
fn element_row(e: &crate::element::Element) -> String {
    use crate::element::Role;
    let kind = match &e.role {
        Role::Label => "label",
        Role::Button(_) => "button",
        Role::Input(_) => "input",
        Role::InputCommit { .. } => "input-commit",
        Role::Checkbox { .. } => "checkbox",
        Role::Radio { .. } => "radio",
        Role::Select { .. } => "select",
    };
    let id = if e.id.is_empty() { "(chrome)" } else { &e.id };
    let mut row = format!("~ {kind:<12} {id:<36} {:?}", e.text);
    if let Some(l) = &e.label {
        row.push_str(&format!(" label={l:?}"));
    }
    if !e.enabled {
        row.push_str(" DISABLED");
    }
    row
}

/// Print one surface: the literal painted rows (what a terminal shows —
/// `ui::painted_page_text` reuses paint's own `element_lines` call), then the
/// element kind/id table (what automation and the focus ring see).
fn dump_surface(app: &App, ctx: &str) {
    println!("\n=== {ctx} [page {:?}] ===", app.page);
    for line in crate::ui::painted_page_text(app) {
        println!("|{line}");
    }
    for e in app.page_elements() {
        println!("{}", element_row(&e));
    }
    if let Some(err) = app.error_line_text() {
        println!("~error       |{err}");
    }
}

/// [`dump_surface`] for the unauthenticated screen (wizard / launch / unlock):
/// same painted rows + element table — `page_elements` routes to the launch
/// surface pre-auth — plus the screen chrome a human also reads there, which
/// the page pane doesn't have: the pane title and the DIM description block
/// (`render_screen` paints both above the elements).
fn dump_screen(app: &App, ctx: &str) {
    println!("\n=== {ctx} [screen title {:?}] ===", app.screen_title());
    for d in app.screen_description() {
        println!("~desc        |{d}");
    }
    for line in crate::ui::painted_page_text(app) {
        println!("|{line}");
    }
    for e in app.page_elements() {
        println!("{}", element_row(&e));
    }
    if let Some(err) = app.screen_error_text() {
        println!("~error       |{err}");
    }
}

/// **Not an assertion — the copy-comprehensibility audit's corpus reader.**
/// Dumps every surface tui can paint: every sidebar page (gated Admin/Family
/// rows included), every Settings child surface (and its post-Esc state),
/// every admin rail sub-page, the folder wizard's steps and the other
/// machine-backed overlays (share form, conflicts, media detail + its three
/// confirms), every onboarding wizard step, and every launch/unlock surface —
/// each as the literal painted rows plus the element kind/id table — so an
/// auditor can read "every string tui shows a human" without hand-visiting
/// each screen.
///
/// Machine-backed overlays open off INJECTED snapshots/state (the offline
/// fixture wires no machines, so the real doors can't open them): sanctioned
/// here because this is a reader, not a walk — convention 17's no-pre-seeding
/// discipline binds the invariant walks above, not the corpus. The injected
/// values come from the machines' own canonical producers, so labels resolve
/// exactly as production resolves them.
/// Ignored by default; run:
///
/// ```text
/// cargo test -p fauna-tui dump_screen_text_corpus -- --ignored --nocapture
/// ```
#[tokio::test]
#[ignore = "corpus dump for the copy audit, not an invariant"]
async fn dump_screen_text_corpus() {
    let mut app = authed_app();

    // Every sidebar page, at its entry state.
    for page in app.sidebar_pages().clone() {
        sidebar_ring_to(&mut app, page);
        app.enter_page_zone();
        dump_surface(&app, &format!("{page:?}"));
        app.enter_sidebar_zone();
    }

    // Every Settings child surface (sweep-2 navigation: fresh entry per child).
    sidebar_ring_to(&mut app, Page::Settings);
    app.enter_page_zone();
    let rail_len = app.page_elements().len();
    for child in 0..rail_len {
        sidebar_ring_to(&mut app, Page::Feed);
        sidebar_ring_to(&mut app, Page::Settings);
        app.enter_page_zone();
        let row = app
            .page_elements()
            .get(child)
            .map(|e| e.text.clone())
            .unwrap_or_default();
        app.click_page_element(child);
        dump_surface(&app, &format!("Settings child {child} ({row})"));
        app.handle_key(key(KeyCode::Esc));
    }

    // ── The folder surfaces the offline fixture can't open through the real
    // doors: navigate to the Folders sub-page (found by its
    // `folder-add-button` rather than a hardcoded rail index — the rail rows
    // are deliberately id-less), then INJECT the devices snapshot per state.
    for child in 0..rail_len {
        sidebar_ring_to(&mut app, Page::Feed);
        sidebar_ring_to(&mut app, Page::Settings);
        app.enter_page_zone();
        app.click_page_element(child);
        if app
            .page_elements()
            .iter()
            .any(|e| e.id == "folder-add-button")
        {
            break;
        }
        app.handle_key(key(KeyCode::Esc));
    }
    dump_folder_overlays(&mut app);

    // ── Media item detail + its three confirms (machine-backed: the detail
    // surface only paints once a machine exists, so wire one against a closed
    // port — the walk fixture's own no-IO idiom).
    dump_media_detail(&mut app);

    // ── The gated sidebar rows: every admin rail sub-page, then Family.
    let mut app = admin_app();
    for child in 0..crate::admin::AdminPage::BUILT.len() {
        sidebar_ring_to(&mut app, Page::Feed);
        sidebar_ring_to(&mut app, Page::Admin);
        app.enter_page_zone();
        let row = app
            .page_elements()
            .get(child)
            .map(|e| e.text.clone())
            .unwrap_or_default();
        app.click_page_element(child);
        dump_surface(&app, &format!("Admin child {child} ({row})"));
    }
    sidebar_ring_to(&mut app, Page::Family);
    app.enter_page_zone();
    dump_surface(&app, "Family");

    // ── The unauthenticated world: every onboarding wizard step, the
    // outcome-keyed "Almost ready" surface, and every launch/unlock surface.
    dump_onboarding_and_launch_surfaces();
}

/// The folder creation wizard's four steps (plus the Review submit phases),
/// the expanded row + share form, and a conflicts row — all painted by
/// injecting `DevicesSnapshot` state on the Folders sub-page the caller has
/// already navigated to.
fn dump_folder_overlays(app: &mut App) {
    use fauna_devices_machine::{ConflictCandidateSummary, ConflictSummary, DevicesSnapshot};
    use fauna_folders_machine::{
        DevicePlacesSnapshot, FolderWizardSnapshot, FolderWizardStep, NameSnapshot, ReviewSnapshot,
        SubmitPhase, WizardDevice,
    };
    use fauna_protocol::folders::PlaceFlags;

    // Two seats at two different flag points, so the corpus carries both a
    // fully-ticked and a partly-ticked device row.
    let seat = |device_id: &str, label: &str, selected: bool, f: PlaceFlags| WizardDevice {
        device_id: device_id.into(),
        label: label.into(),
        selected,
        originates: f.originates,
        accepts: f.accepts,
        applies_deletes: f.applies_deletes,
    };
    let seats = || {
        vec![
            seat("aa11", "field-laptop", true, PlaceFlags::default_place()),
            seat("bb22", "shelf-nas", false, PlaceFlags::archive_place()),
        ]
    };

    let base_wizard = |step: FolderWizardStep| FolderWizardSnapshot {
        step,
        name: NameSnapshot {
            name: "corpus".into(),
            continue_enabled: true,
            audience: "private".into(),
            audience_offered: false,
        },
        device_places: DevicePlacesSnapshot {
            devices: seats(),
            continue_enabled: true,
        },
        review: ReviewSnapshot {
            name: "corpus".into(),
            retention: None,
            enrolled: Vec::new(),
            create_enabled: true,
            phase: SubmitPhase::Idle,
            created: false,
            failed_members: Vec::new(),
            error: None,
            audience: "private".into(),
            declassify_armed: false,
        },
    };
    let with_wizard = |wizard: FolderWizardSnapshot| DevicesSnapshot {
        wizard: Some(wizard),
        ..Default::default()
    };

    // Step 1 in its two states a user actually reads: fresh (empty name,
    // Next gated), and named.
    let mut fresh = base_wizard(FolderWizardStep::Name);
    fresh.name.name = String::new();
    fresh.name.continue_enabled = false;
    app.settings
        .inject_devices_snapshot_for_corpus(with_wizard(fresh));
    dump_surface(app, "folder wizard step 1 Name (empty name)");
    app.settings
        .inject_devices_snapshot_for_corpus(with_wizard(base_wizard(FolderWizardStep::Name)));
    dump_surface(app, "folder wizard step 1 Name (named)");
    app.settings
        .inject_devices_snapshot_for_corpus(with_wizard(base_wizard(FolderWizardStep::Devices)));
    dump_surface(app, "folder wizard step 2 Devices (two devices)");
    for (label, phase, created, failed, error) in [
        ("Idle", SubmitPhase::Idle, false, vec![], None),
        ("Submitting", SubmitPhase::Submitting, false, vec![], None),
        (
            "Failed (set created, one member add failed)",
            SubmitPhase::Failed,
            true,
            vec!["shelf-nas".to_string()],
            // The key + arg the machine's own submit path produces
            // (`fauna-folders-machine::submit_error`, MEMBER_ERROR_KEY).
            Some(fauna_core::localized::LocalizedText::key_arg(
                "devices.wizard.create_member_error",
                "message",
                "nest unreachable".to_string(),
            )),
        ),
    ] {
        let mut w = base_wizard(FolderWizardStep::Review);
        w.review.phase = phase;
        w.review.created = created;
        w.review.failed_members = failed;
        w.review.error = error;
        app.settings
            .inject_devices_snapshot_for_corpus(with_wizard(w));
        dump_surface(app, &format!("folder wizard step 4 Review ({label})"));
    }

    // The list surfaces behind the wizard: rows in each mode, the expanded
    // row's body, its armed share form, and an unresolved conflict.
    let rows_snapshot = DevicesSnapshot::default;
    let mut listed = rows_snapshot();
    listed.conflicts = vec![ConflictSummary {
        id: 1,
        folder: "photos".into(),
        device_id: "aa11".into(),
        path: "cat.jpg".into(),
        conflict_type: "concurrent_edit".into(),
        details: None,
        created_at: 1_700_000_000,
        candidates: vec![ConflictCandidateSummary {
            manifest_hash: "deadbeef".into(),
            device_id: "bb22".into(),
            size_bytes: 1024,
            created_at: 1_700_000_100,
            content_key_version: None,
        }],
        resolved_at: None,
        resolution: None,
        winning_manifest_hash: None,
        has_other_version: false,
        file_info: "1.0 KB, edited on two devices".into(),
    }];
    app.settings.inject_devices_snapshot_for_corpus(listed);
    dump_surface(app, "folders page with an unresolved conflict");

    // Rows in two modes, the expanded row's body, and its armed share form —
    // expansion and arming go through the REAL click doors (they are local UI
    // state); only the row data itself is injected.
    // Struct-update form: `FolderSummary` grows wire-additively, and the corpus
    // fixture must not be a compile break for whoever adds the next field.
    let folder = |id: i64, name: &str| fauna_devices_machine::FolderSummary {
        id,
        name: name.to_string(),
        cached_snapshot_count: 2,
        cached_total_bytes: 4096,
        cached_last_snapshot_at: Some(1_700_000_000),
        ..Default::default()
    };
    let mut with_rows = rows_snapshot();
    with_rows.folders = vec![folder(1, "photos"), folder(2, "site")];
    app.settings.inject_devices_snapshot_for_corpus(with_rows);
    dump_surface(app, "folders page with rows (two folders, collapsed)");
    if let Some(i) = app
        .page_elements()
        .iter()
        .position(|e| e.id == "folder-row")
    {
        app.click_page_element(i);
        dump_surface(app, "folder row expanded (sync)");
        if let Some(i) = app
            .page_elements()
            .iter()
            .position(|e| e.id == "folder-share-button")
        {
            app.click_page_element(i);
            dump_surface(app, "folder share form armed");
        }
    }
}

/// The media detail sub-page and its three armed confirms, painted by wiring a
/// no-IO machine (closed port) and injecting `DetailState` directly.
fn dump_media_detail(app: &mut App) {
    use crate::media::DetailState;
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    app.media = crate::media::init(
        fauna_client::NestClient::new(
            "http://127.0.0.1:1".to_string(),
            fauna_core::identity::ActorKeypair::generate(),
        ),
        [7u8; 32],
        std::sync::Arc::new(fauna_client_folders::MemoryFolderKeyStore::default()),
        &tx,
        &[],
        &[],
        &[],
        crate::settings::follows_door(Default::default()),
    );
    sidebar_ring_to(app, Page::Media);
    app.enter_page_zone();
    dump_surface(app, "Media (machine wired, no items)");

    let detail = |versions| DetailState {
        folder: "photos".into(),
        path: "cat.jpg".into(),
        name: "cat.jpg".into(),
        set_value: "photos".into(),
        versions,
        show_pruned: false,
        arming: None,
        external_arming: false,
        delete_arming: false,
        followed_scope_value: None,
    };
    app.media.detail = Some(detail(None));
    dump_surface(app, "media item detail (versions loading)");
    let version = || fauna_media_machine::FileVersionSummary {
        version_num: 1,
        manifest_hash: "deadbeef".into(),
        size_bytes: 2048,
        created_at: 1_700_000_000_000,
        content_key_version: None,
        author_display: "field-laptop".into(),
        pruned: false,
        purge_after: None,
        folder_id: None,
        thumbnail_hash: None,
        deposited_by: None,
    };
    app.media.detail = Some(detail(Some(vec![version()])));
    dump_surface(app, "media item detail (one version)");
    for (label, arm) in [
        ("restore confirm armed", 0),
        ("external-open confirm armed", 1),
        ("delete confirm armed", 2),
    ] {
        let mut d = detail(Some(vec![version()]));
        match arm {
            0 => d.arming = Some(0),
            1 => d.external_arming = true,
            _ => d.delete_arming = true,
        }
        app.media.detail = Some(d);
        dump_surface(app, &format!("media item detail ({label})"));
    }
}

/// The wizard twin of [`sidebar_ring_to`]: put the app on one onboarding step,
/// with the launch surface owning the screen exactly as it does signed out.
///
/// **Why a driver and not another per-invariant loop.** The five invariants are
/// already surface-agnostic — every one of them reads the app through
/// [`crate::app::App::page_elements`], [`crate::app::App::focused_index`] and
/// [`crate::app::App::error_line_text`], and *all three of those already route
/// to the wizard* when [`crate::app::App::showing_launch_surface`] holds
/// (`app.rs`'s launch-surface arm returns `self.wizard.elements()`, and
/// `error_line_text` returns `self.wizard.error_text()`). So the wizard was
/// never blind for lack of a *checker* — it was blind for lack of a *visit*:
/// the sweeps above all start from `authed_app()`/`admin_app()`, which are
/// signed in, so no walk had ever put the app on a launch surface at all.
///
/// That makes the fix a fixture, not a fourth copy of the rule: one driver
/// hands the wizard to the *existing* [`check_all`], and every invariant — the
/// three that were still blind (I1, I4, I5), plus any invariant added later —
/// covers the fifteen onboarding screens for free, with no per-surface
/// branching anywhere in the checkers. The bolt-on `every_wizard_input_carries
/// _a_label` this replaced could only ever be I3.
fn wizard_step_to(step: fauna_onboarding_machine::OnboardingStep) -> App {
    let app = crate::app::tests::test_app();
    // Signed out, so the launch surface owns the screen and `launch` starts at
    // `Wizard` — the real state a first-run user is in, not an injected one.
    assert!(
        app.showing_launch_surface(),
        "the signed-out fixture must hand the screen to a launch surface"
    );
    app.wizard.machine.set_step_for_test(step);
    app
}

/// Exhaustive sweep 5 — **every onboarding wizard step, every focus position,
/// the whole invariant battery.** The unauthenticated twin of sweep 1.
///
/// The fifteen onboarding screens are the most-seen surface in the product and
/// had never been walked by any invariant. The cost of that was proven the
/// moment the first one was pointed at them: applying I3's rule to the wizard
/// found **six** inputs prompting the user with their raw element id — the very
/// first field of onboarding shipped painting `handle-input: _` — across
/// `handle-input`, `paste-secret-field`, `recovery-entry-phrase-field`,
/// `recovery-entry-account-field`, `invite-code-input` and `claim-code-input`
/// (found and fixed 2026-08-05).
///
/// This walks the ring the way sweep 1 does, so I1's focus-affordance
/// uniqueness, I2's two-focus-model agreement, I4's `*-nav-back` direction and
/// I5's one-of-N marking now all cover the wizard too.
/// Failures are collected across all fifteen steps and reported together: this
/// is a *class* sweep, and stopping at the first red turns closing the class
/// into fifteen rounds of whack-a-mole.
#[tokio::test]
async fn every_wizard_step_upholds_every_invariant_at_every_focus_position() {
    let mut failures = Vec::new();
    for step in ALL_WIZARD_STEPS {
        let mut app = wizard_step_to(step);
        if let Err(e) = walk_full_ring(&mut app, &format!("wizard {step:?}")) {
            failures.push(e);
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} wizard steps break an invariant:\n  - {}",
        failures.len(),
        ALL_WIZARD_STEPS.len(),
        failures.join("\n  - ")
    );
}

/// I8 over the signed-out FORMS, each at a blank, a malformed and a complete
/// draft (`ui/README.md` § Offer only what is possible, rule 4's form case):
/// the onboarding wizard's import, restore, lock, handle, invite-code and
/// claim forms, the credential-store unlock in both modes, and the
/// identity-stolen entry. At every draft the whole ring passes the invariant
/// bundle — so a submit enabled while its draft predicate answers blocked, or
/// disabled with the reason painted nowhere, reds — and the submit is enabled
/// exactly when the draft is complete.
#[tokio::test]
async fn every_signed_out_form_paints_its_submit_from_its_draft() {
    use crate::element::Field;
    use crate::launch::LaunchSurface;
    use crate::locked::LockedField;
    use crate::unlock::UnlockField;
    use crate::wizard::WizardField as W;
    use fauna_onboarding_machine::OnboardingStep as S;

    // A placeholder the loop swaps for a 64-hex key built at run time: the
    // literal in a shipped file reads as a key to the publish secret scan.
    const KEY: &str = "<a 64-hex identity secret>";
    type Draft = &'static [(Field, &'static str)];
    type Reach = Box<dyn Fn() -> App>;
    type Case = (&'static str, Reach, &'static str, Vec<(Draft, bool)>);
    // (what the surface is, how to reach it, the submit, drafts: (fields, enabled?))
    let wizard = |step| -> Reach { Box::new(move || wizard_step_to(step)) };
    let launch = |surface: fn() -> LaunchSurface| -> Reach {
        Box::new(move || {
            let mut app = crate::app::tests::test_app();
            app.launch = surface();
            app
        })
    };
    let cases: Vec<Case> = vec![
        (
            "identity_import",
            wizard(S::IdentityImport),
            "import-submit-button",
            vec![
                (&[], false),
                (&[(Field::Wizard(W::ImportSecret), "not a key")], false),
                (&[(Field::Wizard(W::ImportSecret), KEY)], true),
            ],
        ),
        (
            "recovery_entry",
            wizard(S::RecoveryEntry),
            "recovery-entry-submit-button",
            vec![
                (&[], false),
                (&[(Field::Wizard(W::RecoveryPhrase), KEY)], false),
                (
                    &[
                        (Field::Wizard(W::RecoveryPhrase), KEY),
                        (Field::Wizard(W::RecoveryAccount), "alice"),
                    ],
                    false,
                ),
                (
                    &[
                        (Field::Wizard(W::RecoveryPhrase), KEY),
                        (Field::Wizard(W::RecoveryAccount), "alice@example.com"),
                    ],
                    true,
                ),
            ],
        ),
        (
            "emergency_lockout_entry",
            wizard(S::EmergencyLockoutEntry),
            "sessions-lockout-button",
            vec![
                (&[], false),
                (
                    &[
                        (Field::Wizard(W::LockoutSecret), KEY),
                        (Field::Wizard(W::LockoutAccount), "alice@example.com"),
                    ],
                    false,
                ),
                (
                    &[
                        (Field::Wizard(W::LockoutSecret), KEY),
                        (Field::Wizard(W::LockoutAccount), "alice@example.com"),
                        (Field::Wizard(W::LockoutConfirm), "LOCK"),
                    ],
                    true,
                ),
            ],
        ),
        (
            "handle_entry",
            wizard(S::HandleEntry),
            "handle-check-button",
            vec![
                (&[], false),
                (&[(Field::Wizard(W::Handle), "alice@example.com")], true),
            ],
        ),
        (
            "invite_request",
            wizard(S::InviteRequest),
            "invite-code-check-button",
            vec![
                (&[], false),
                (&[(Field::Wizard(W::InviteCode), "CODE")], true),
            ],
        ),
        (
            "claim_code",
            wizard(S::ClaimCode),
            "claim-code-submit-button",
            vec![
                (&[], false),
                (&[(Field::Wizard(W::ClaimCode), "CODE")], true),
            ],
        ),
        (
            "unlock",
            launch(|| LaunchSurface::Unlock),
            "unlock-submit-button",
            vec![
                (&[], false),
                (&[(Field::Unlock(UnlockField::Passphrase), "hunter2")], true),
            ],
        ),
        (
            "create passphrase",
            launch(|| LaunchSurface::CreatePassphrase),
            "unlock-submit-button",
            vec![
                (&[], false),
                (
                    &[(Field::Unlock(UnlockField::Passphrase), "hunter2")],
                    false,
                ),
                (
                    &[
                        (Field::Unlock(UnlockField::Passphrase), "hunter2"),
                        (Field::Unlock(UnlockField::Confirm), "hunter2"),
                    ],
                    true,
                ),
            ],
        ),
        (
            "identity_stolen_entry",
            launch(|| LaunchSurface::IdentityStolenEntry {
                locked_until_secs: 1_800_000_000,
            }),
            "identity-stolen-button",
            vec![
                (&[], false),
                (&[(Field::Locked(LockedField::Phrase), KEY)], false),
                (
                    &[
                        (Field::Locked(LockedField::Phrase), KEY),
                        (Field::Locked(LockedField::Confirm), "SUCCEED"),
                    ],
                    true,
                ),
            ],
        ),
    ];

    let mut failures = Vec::new();
    for (name, reach, submit, drafts) in &cases {
        for (i, (fields, enabled)) in drafts.iter().enumerate() {
            let mut app = reach();
            for (field, value) in fields.iter() {
                // These buffers are local: no pending write follows.
                let value = if *value == KEY {
                    "01".repeat(32)
                } else {
                    (*value).to_string()
                };
                let _ = app.set_field(field.clone(), value);
            }
            let ctx = format!("{name} draft {i}");
            let painted = app
                .page_elements()
                .into_iter()
                .find(|e| e.id == *submit)
                .unwrap_or_else(|| panic!("{ctx}: {submit} is painted"));
            if painted.possibility.is_none() {
                failures.push(format!("{ctx}: {submit} declares no draft predicate"));
            }
            if painted.enabled != *enabled {
                failures.push(format!(
                    "{ctx}: {submit} enabled={}, want {enabled}",
                    painted.enabled
                ));
            }
            if let Err(e) = walk_full_ring(&mut app, &ctx) {
                failures.push(e);
            }
        }
    }
    assert!(
        failures.is_empty(),
        "signed-out forms break the draft rule:\n  - {}",
        failures.join("\n  - ")
    );
}

/// The wizard's inputs specifically — a named guard on the class sweep 5's I3
/// leg covers, kept because it also pins that the wizard still *renders* inputs
/// at all. A step list that silently stopped rendering would leave sweep 5
/// walking empty rings and passing vacuously.
#[test]
fn the_wizard_still_exposes_the_inputs_the_invariant_sweep_checks() {
    use crate::element::Role;

    let checked: usize = ALL_WIZARD_STEPS
        .iter()
        .map(|step| {
            wizard_step_to(*step)
                .page_elements()
                .iter()
                .filter(|e| matches!(e.role, Role::Input(_) | Role::InputCommit { .. }))
                .count()
        })
        .sum();
    assert!(
        checked >= 5,
        "expected the wizard to expose several inputs; saw {checked} — did the \
         step list stop rendering?"
    );
}

/// Every step the wizard's own exhaustive match renders (`Done` has no page —
/// the "Almost ready" outcome surface or the authed shell owns it). Shared by
/// the corpus dump and the wizard invariant above so the two cannot drift.
const ALL_WIZARD_STEPS: [fauna_onboarding_machine::OnboardingStep; 16] = {
    use fauna_onboarding_machine::OnboardingStep as S;
    [
        S::IdentityChoice,
        S::IdentityCreated,
        S::IdentityImport,
        S::RecoveryKit,
        S::RecoveryEntry,
        S::EmergencyLockoutEntry,
        S::HandleEntry,
        S::InviteRequest,
        S::ClaimCode,
        S::NatModeChoice,
        S::DnsConfig,
        S::VpsConfig,
        S::NestProvisioning,
        S::DnsPostInstructions,
        S::NestRecovery,
        S::RecoverSelfhostedInstructions,
    ]
};

fn dump_onboarding_and_launch_surfaces() {
    use crate::app::tests::test_app;
    use crate::launch::LaunchSurface;
    use fauna_onboarding_machine::{DnsRecordPlain, OnboardingStep, WizardOutcome};

    let app = test_app();
    // Every step the wizard's own exhaustive match renders (`Done` has no page
    // — the "Almost ready" outcome surface or the authed shell owns it).
    for step in [
        OnboardingStep::IdentityChoice,
        OnboardingStep::IdentityCreated,
        OnboardingStep::IdentityImport,
        OnboardingStep::RecoveryKit,
        OnboardingStep::RecoveryEntry,
        OnboardingStep::EmergencyLockoutEntry,
        OnboardingStep::HandleEntry,
        OnboardingStep::InviteRequest,
        OnboardingStep::ClaimCode,
        OnboardingStep::NatModeChoice,
        OnboardingStep::ProviderChoice,
        OnboardingStep::DnsConfig,
        OnboardingStep::VpsConfig,
        OnboardingStep::NestProvisioning,
        OnboardingStep::DnsPostInstructions,
        OnboardingStep::NestRecovery,
        OnboardingStep::RecoverSelfhostedInstructions,
    ] {
        app.wizard.machine.set_step_for_test(step);
        dump_screen(&app, &format!("onboarding {step:?}"));
    }
    app.wizard
        .machine
        .set_wizard_outcome_for_test(WizardOutcome::AwaitingManualDns {
            nest_url: "https://nest.example".into(),
            dns_records: vec![DnsRecordPlain {
                record_type: "A".into(),
                name: "@".into(),
                value: "203.0.113.7".into(),
                ttl: 300,
                priority: None,
            }],
            claim_code: "CLAIM-1234".into(),
        });
    dump_screen(&app, "onboarding Almost ready (AwaitingManualDns)");

    // The launch flow's own surfaces, each arm with representative data.
    let mut app = test_app();
    for (label, surface) in [
        ("launch Launching", LaunchSurface::Launching),
        (
            "launch TransientRetry (no recover boxes)",
            LaunchSurface::TransientRetry {
                error: "connection timed out".into(),
                recover_boxes: Vec::new(),
            },
        ),
        (
            "launch TransientRetry (one recover box)",
            LaunchSurface::TransientRetry {
                error: "connection timed out".into(),
                recover_boxes: vec!["nest.example".into()],
            },
        ),
        (
            "launch NeedsUpdate",
            LaunchSurface::NeedsUpdate {
                error: "this app is older than the nest allows".into(),
            },
        ),
        (
            "launch AccountLocked",
            LaunchSurface::AccountLocked {
                locked_until_secs: 1_800_000_000,
            },
        ),
        (
            "launch IdentityStolenEntry",
            LaunchSurface::IdentityStolenEntry {
                locked_until_secs: 1_800_000_000,
            },
        ),
        (
            "launch IdentityChanged",
            LaunchSurface::IdentityChanged {
                error: "the nest's identity changed".into(),
            },
        ),
        (
            "launch IdentityForked",
            LaunchSurface::IdentityForked {
                warning: "the nest's identity history has split".into(),
            },
        ),
        // The unreadable account index — all three states, because they paint
        // different elements: the version verdict offers nothing, and the
        // malformed one reveals its confirm only after the first press.
        (
            "launch AccountIndexUnreadable (a newer build wrote it)",
            LaunchSurface::AccountIndexUnreadable {
                refusal: fauna_launch_machine::AccountIndexRefusal::NewerBuild {
                    index_v: 2,
                    index_min: 2,
                    bin_v: 1,
                },
                confirming: false,
                error: None,
            },
        ),
        (
            "launch AccountIndexUnreadable (malformed)",
            LaunchSurface::AccountIndexUnreadable {
                refusal: fauna_launch_machine::AccountIndexRefusal::Malformed,
                confirming: false,
                error: None,
            },
        ),
        (
            "launch AccountIndexUnreadable (malformed, confirming)",
            LaunchSurface::AccountIndexUnreadable {
                refusal: fauna_launch_machine::AccountIndexRefusal::Malformed,
                confirming: true,
                error: None,
            },
        ),
        (
            "launch AccountIndexUnreadable (malformed, confirm refused — another window)",
            LaunchSurface::AccountIndexUnreadable {
                refusal: fauna_launch_machine::AccountIndexRefusal::Malformed,
                confirming: true,
                error: Some(
                    fauna_i18n::strings::onboarding::launch::INDEX_MALFORMED_RESET_BLOCKED_OTHER_WINDOW
                        .into(),
                ),
            },
        ),
        (
            "launch InstanceChooser",
            LaunchSurface::InstanceChooser {
                served_label: "alice@nest.example".into(),
                served_actor: "aa00".into(),
                choices: vec![("aa11".into(), "bob@nest.example".into())],
                error: None,
            },
        ),
        (
            "launch InstanceChooser (pick lost the race)",
            LaunchSurface::InstanceChooser {
                served_label: "alice@nest.example".into(),
                served_actor: "aa00".into(),
                choices: vec![("aa11".into(), "bob@nest.example".into())],
                error: Some("that account is now served by another instance".into()),
            },
        ),
        ("unlock Unlock", LaunchSurface::Unlock),
        ("unlock CreatePassphrase", LaunchSurface::CreatePassphrase),
    ] {
        app.launch = surface;
        dump_screen(&app, label);
    }
}

// ---------------------------------------------------------------------------
// Random walks — the frontier past the enumerable sweeps above. proptest
// shrinks a failing sequence to a minimal reproduction; failures persist in
// `proptest-regressions/` (commit that file if one ever appears).
// ---------------------------------------------------------------------------

/// One externally-drivable input, exactly as a human hand could produce it.
#[derive(Debug, Clone)]
enum Step {
    /// `Down` — ring forward (sidebar: next page; page zone: next focusable).
    FocusNext,
    /// `Up` — ring backward.
    FocusPrev,
    /// `Left` — hand the keyboard to the sidebar.
    ZoneSidebar,
    /// `Right` — step into the page pane.
    ZonePage,
    /// `Enter` — actuate whatever the ring sits on.
    Actuate,
    /// `Esc` — pop the innermost overlay / sub-page.
    Back,
    /// A terminal-mouse click on sidebar row N (out of range = no-op by design).
    ClickSidebar(usize),
    /// A terminal-mouse click on page element N (out of range / a label = no-op).
    ClickPage(usize),
}

fn apply_step(app: &mut App, step: &Step) {
    match step {
        Step::FocusNext => app.handle_key(key(KeyCode::Down)),
        Step::FocusPrev => app.handle_key(key(KeyCode::Up)),
        Step::ZoneSidebar => app.handle_key(key(KeyCode::Left)),
        Step::ZonePage => app.handle_key(key(KeyCode::Right)),
        Step::Actuate => app.handle_key(key(KeyCode::Enter)),
        Step::Back => app.handle_key(key(KeyCode::Esc)),
        Step::ClickSidebar(i) => app.click_sidebar(*i),
        Step::ClickPage(i) => app.click_page_element(*i),
    }
}

fn step_strategy() -> impl proptest::strategy::Strategy<Value = Step> {
    use proptest::prelude::*;
    prop_oneof![
        Just(Step::FocusNext),
        Just(Step::FocusPrev),
        Just(Step::ZoneSidebar),
        Just(Step::ZonePage),
        Just(Step::Actuate),
        Just(Step::Back),
        (0usize..24).prop_map(Step::ClickSidebar),
        (0usize..48).prop_map(Step::ClickPage),
    ]
}

fn run_walk_from(mut app: App, steps: &[Step]) -> Result<(), String> {
    for (i, step) in steps.iter().enumerate() {
        apply_step(&mut app, step);
        check_all(&app, &format!("after step {i} {step:?} of {steps:?}"))?;
    }
    Ok(())
}

/// Run `steps` on a current-thread runtime (the walk actuates real gestures,
/// whose spawn half needs a runtime; spawned ops dial a closed port and report
/// into a dropped channel) and assert the invariants held at every state.
fn assert_walk_holds(app: App, steps: &[Step]) -> Result<(), proptest::test_runner::TestCaseError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("current-thread runtime");
    let outcome = rt.block_on(async { run_walk_from(app, steps) });
    proptest::prop_assert!(outcome.is_ok(), "{}", outcome.unwrap_err());
    Ok(())
}

/// The frames the layout walk runs at (`e2e-systematic-ui-walks.md` § Layout
/// classes): the narrowest terminal of each class at an ordinary height, then
/// two *short* ones — compact at the floor itself, and medium one row under
/// the short line. Every size is read off `fauna_core::presentation::layout`.
fn layout_frames() -> Vec<crate::layout::FrameSize> {
    use crate::layout::FrameSize;
    use fauna_core::presentation::{LayoutClass, layout};
    let mut frames: Vec<FrameSize> = [
        LayoutClass::Compact,
        LayoutClass::Medium,
        LayoutClass::Expanded,
        LayoutClass::Large,
    ]
    .into_iter()
    .map(|class| FrameSize::narrowest_of(class, layout::SHORT_UNDER_ROWS + 6))
    .collect();
    frames.push(FrameSize::new(layout::FLOOR_COLUMNS, layout::FLOOR_ROWS));
    frames.push(FrameSize::new(
        layout::MEDIUM_MIN_COLUMNS,
        layout::SHORT_UNDER_ROWS - 1,
    ));
    frames
}

/// The walk at every layout class and two short frames — every page the nav
/// reaches, every Settings and admin sub-surface, every focus position, under
/// the whole invariant bundle (the layout invariants L1–L3 included). The
/// proof of the layout-class ruling for tui: no sample page stands in for it.
#[tokio::test]
async fn every_surface_upholds_the_invariants_at_every_layout_class() {
    for frame in layout_frames() {
        let mut app = admin_app();
        app.set_frame(frame);
        sweep_every_sidebar_page(&mut app);
        sweep_every_settings_sub_surface(&mut app);
        sweep_every_admin_sub_surface(&mut app);
    }
}

/// The same walk for a SUPERVISED account whose guardian handle is long: the
/// 24-column sidebar wraps the supervised line (L6 reads it across rows) and
/// the header grows rather than cutting it off, at every layout class.
#[tokio::test]
async fn a_supervised_account_with_a_long_guardian_handle_paints_its_whole_line() {
    for frame in layout_frames() {
        let mut app = admin_app();
        app.family.supervised_by = Some("a-long-guardian-handle".into());
        app.set_frame(frame);
        sweep_every_sidebar_page(&mut app);
        sweep_every_settings_sub_surface(&mut app);
    }
}

/// The short rule's composer, with a draft long enough to test it: the feed's
/// `compose-text-field` holding forty lines, focused, at every layout class
/// short and not — one line when empty, at most a third of a short terminal
/// (L5), the header scrolled away beneath it (L4) and the focus still in view
/// (L3). Every input paints through the same cap, so the feed's composer
/// stands for the conversation reply and the mail composer too.
#[tokio::test]
async fn a_long_draft_keeps_the_composer_within_a_third_of_a_short_terminal() {
    use crate::layout::FrameSize;
    use fauna_core::presentation::{LayoutClass, layout};
    let draft = (1..=40)
        .map(|n| format!("line {n} of a long draft"))
        .collect::<Vec<_>>()
        .join("\n");
    for class in [
        LayoutClass::Compact,
        LayoutClass::Medium,
        LayoutClass::Expanded,
        LayoutClass::Large,
    ] {
        for rows in [layout::SHORT_UNDER_ROWS - 6, layout::SHORT_UNDER_ROWS + 16] {
            let mut app = authed_app();
            // A feed with posts, so the page is taller than a short terminal
            // and the header has somewhere to scroll to (the offline fixture
            // has no snapshot, and the composer paints over one).
            let manager = std::sync::Arc::new(fauna_feed::FeedManager::new(
                crate::app::tests::test_session().client,
                [7u8; 32],
            ));
            manager.set_feed_snapshot_for_test(fauna_feed::test_support::feed_snapshot_with_posts(
                (0..6)
                    .map(|n| fauna_feed::test_support::TestPostSpec {
                        post_id: format!("{n:02x}").repeat(32),
                        author: "bb".repeat(32),
                        body: format!("post {n}"),
                        ..Default::default()
                    })
                    .collect(),
            ));
            app.feed = crate::feed::FeedState {
                manager: Some(manager),
                ..Default::default()
            };
            let frame = FrameSize::narrowest_of(class, rows);
            app.set_frame(frame);
            sidebar_ring_to(&mut app, Page::Feed);
            app.enter_page_zone();
            let index = app
                .page_elements()
                .iter()
                .position(|e| e.id == fauna_ui_ids::COMPOSE_TEXT_FIELD)
                .expect("the feed paints its composer");
            let field = match &app.page_elements()[index].role {
                crate::element::Role::Input(field) => field.clone(),
                other => panic!("compose-text-field is {other:?}"),
            };
            let ctx = format!("the empty composer at {class:?} x {rows}");
            assert!(app.focus_page_element(index), "{ctx}: focusable");
            let drawn = crate::ui::draw_at_frame_size(&app);
            assert_eq!(
                drawn.page.span(index).map(|s| s.count),
                Some(1),
                "{ctx}: one line"
            );
            let _ = app.set_field(field, draft.clone());
            assert_eq!(app.page_elements()[index].text, draft, "the draft took");
            let ctx = format!("the long draft at {class:?} x {rows}");
            check_all(&app, &ctx).unwrap();
            let drawn = crate::ui::draw_at_frame_size(&app);
            let lines = drawn.page.span(index).map_or(0, |s| s.count);
            match frame.input_line_cap() {
                Some(cap) => assert_eq!(lines, cap, "{ctx}: the composer fills its third"),
                None => assert!(lines >= 40, "{ctx}: a tall terminal shows the whole draft"),
            }
        }
    }
}

/// The selection survives every threshold (`ui/README.md` § Navigation model →
/// *Page shape per class*): a Settings sub-page opened in compact is still the
/// page after widening through every class and narrowing back, and only the
/// way back changes — compact's `more-back-button` — while the invariants hold
/// at each size.
#[tokio::test]
async fn the_selection_survives_every_threshold() {
    use crate::layout::FrameSize;
    use fauna_core::presentation::LayoutClass;
    let mut app = authed_app();
    app.set_frame(FrameSize::narrowest_of(LayoutClass::Compact, 30));
    sidebar_ring_to(&mut app, Page::Settings);
    app.enter_page_zone();
    click_page_id(&mut app, fauna_ui_ids::ACCOUNT_SETTINGS_LINK);
    let sub = app.settings.sub;
    assert_ne!(
        sub,
        crate::settings::SubPage::Root,
        "the Account row opened a sub-page"
    );
    for class in [
        LayoutClass::Medium,
        LayoutClass::Expanded,
        LayoutClass::Large,
        LayoutClass::Expanded,
        LayoutClass::Medium,
        LayoutClass::Compact,
    ] {
        app.set_frame(FrameSize::narrowest_of(class, 30));
        assert_eq!(app.layout_class(), class);
        assert_eq!(app.page, Page::Settings, "at {class:?}");
        assert_eq!(app.settings.sub, sub, "at {class:?}");
        let back = app
            .page_elements()
            .iter()
            .any(|e| e.id == fauna_ui_ids::MORE_BACK_BUTTON);
        assert_eq!(
            back,
            class == LayoutClass::Compact,
            "more-back-button at {class:?}"
        );
        check_all(&app, &format!("the kept selection at {class:?}")).unwrap();
    }
}

/// Compact's hub, by the human path: `more-tab` opens the list with
/// `more-view` and a row per destination the bar lacks; a row opens its page
/// with `more-back-button`, which returns to the hub; widening on the hub
/// itself lands on Feed, since the hub is compact's alone.
#[tokio::test]
async fn the_more_hub_opens_its_destinations_and_takes_them_back() {
    use crate::layout::FrameSize;
    use fauna_core::presentation::LayoutClass;
    let mut app = admin_app();
    app.set_frame(FrameSize::narrowest_of(LayoutClass::Compact, 30));
    assert_eq!(
        ids_of(&app.sidebar_elements()),
        ["conversations-tab", "feed-tab", "contacts-tab", "more-tab"]
    );
    ring_to_bar_row(&mut app, Page::More);
    let hub = ids_of(&app.page_elements());
    assert_eq!(hub[0], fauna_ui_ids::MORE_VIEW);
    for page in crate::layout::MORE_PAGES {
        assert!(
            hub.iter().any(|id| id == page.tab_id()),
            "{page:?} not in the hub"
        );
    }
    assert!(!hub.iter().any(|id| id == "admin-tab" || id == "family-tab"));
    app.enter_page_zone();
    click_page_id(&mut app, Page::Profile.tab_id());
    assert_eq!(app.page, Page::Profile);
    assert_eq!(
        app.sidebar_index(),
        Some(3),
        "a hub destination highlights More"
    );
    click_page_id(&mut app, fauna_ui_ids::MORE_BACK_BUTTON);
    assert_eq!(app.page, Page::More);
    // The gated entries sit on the Settings root in compact.
    sidebar_ring_to(&mut app, Page::Settings);
    let settings = ids_of(&app.page_elements());
    assert!(settings.iter().any(|id| id == "admin-tab"));
    assert!(settings.iter().any(|id| id == "family-tab"));
    sidebar_ring_to(&mut app, Page::Admin);
    assert_eq!(app.page, Page::Admin);
    // Widening on the hub itself.
    ring_to_bar_row(&mut app, Page::More);
    app.set_frame(FrameSize::narrowest_of(LayoutClass::Medium, 30));
    assert_eq!(app.page, Page::Feed);
    assert!(!app.sidebar_pages().contains(&Page::More));
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig {
        cases: 64,
        ..Default::default()
    })]

    /// Random multi-step walks over the whole drivable input surface uphold
    /// the global paint/focus invariants at every intermediate state.
    #[test]
    fn random_walks_uphold_the_global_focus_invariants(
        steps in proptest::collection::vec(step_strategy(), 1..40)
    ) {
        assert_walk_holds(authed_app(), &steps)?;
    }

    /// The same walks with the gated Admin/Family rows visible — the extra
    /// sidebar rows shift every ring index, and the admin shell's 13-row rail
    /// is otherwise unreachable by any random walk.
    #[test]
    fn random_walks_uphold_the_invariants_with_the_gated_rows_visible(
        steps in proptest::collection::vec(step_strategy(), 1..40)
    ) {
        assert_walk_holds(admin_app(), &steps)?;
    }
}
