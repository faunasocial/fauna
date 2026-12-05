//! Systematic UI-path exploration — tier_1, offline, in-process (linux leg).
//!
//! The convention-17 twin of `apps/fauna-tui/src/walk.rs`
//! (`docs/goal/architecture/e2e-conventions.md` point 17). Every hand-authored
//! test drives ONE path and asserts ONE hand-picked outcome, so a defect on a
//! surface nobody wrote a test for violates no assertion any test makes. This
//! module walks the surfaces instead, asserting GENERAL invariants on each.
//!
//! **What makes the walk faithful.** It builds the REAL `build_main_window`
//! over an offline client (a closed port — the tui walk's own idiom), presents
//! it on the private Xvfb display `run_on_gtk_thread` owns, and moves between
//! surfaces through the REAL doors: `select_row` on the main sidebar (what a
//! click emits) and `row-activated` on a shell's nav rail. It reads the surface
//! through `automation::find::is_showing` — the exact predicate the in-process
//! agent's `find`/`count` walk through — so a surface this walk calls reachable
//! is one the driver really resolves, and the two cannot drift.
//!
//! **Why the rail sweeps matter specifically here.** Both shell rails build
//! their rows as bare icon+label `ListBoxRow`s with no test id at all
//! (`views/nav_rail.rs`), exactly as tui's Settings rail does — so no per-id
//! e2e query can reach them, and an in-process sweep is the only thing that
//! can walk every sub-page a human can click to.

use crate::testid::run_on_gtk_thread;
use adw::prelude::*;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// The offline fixture
// ---------------------------------------------------------------------------

/// The real main window over a client whose nest is a closed port. Nothing
/// here dials and nothing waits.
fn offline_window() -> (adw::Application, crate::app::MainWindowResult) {
    let (app, result, rx) = build_offline_window();
    // The receiver must outlive the window: every `UiSender::send` onto a
    // dropped receiver is an error the producers would then log.
    std::mem::forget(rx);
    (app, result)
}

/// Same fixture as [`offline_window`], but keeps the UI channel's receiver
/// instead of forgetting it — for a test that needs to observe which
/// background fetches a real navigation edge actually triggered
/// (`returning_to_admin_refreshes_membership_tier_names`).
fn offline_window_with_channel() -> (
    adw::Application,
    crate::app::MainWindowResult,
    mpsc::Receiver<crate::app::UiMessage>,
) {
    build_offline_window()
}

fn build_offline_window() -> (
    adw::Application,
    crate::app::MainWindowResult,
    mpsc::Receiver<crate::app::UiMessage>,
) {
    let app = adw::Application::builder()
        .application_id("fan.fauna.linux.walk")
        .build();
    let (tx, rx) = crate::client::ui_channel();
    let machine = fauna_launch_machine::LaunchMachine::new(
        std::sync::Arc::new(fauna_launch_machine::NullObserver),
        std::sync::Arc::new(fauna_launch_machine::InMemoryPersistence::new()),
    );
    let client = Rc::new(crate::client::FaunaClient::new(
        "http://127.0.0.1:1".to_string(),
        "11".repeat(32),
        tx,
        machine,
    ));
    // What the app's startup installs before its first window (I10).
    crate::read_text::install();
    let result = crate::app::build_main_window(&app, &client, None);
    // GTK's `is_visible()` is ancestor-aware up to the toplevel, so an unshown
    // window reports every descendant hidden and every sweep below would pass
    // vacuously. Presenting it on the private display is what makes the walk
    // see what a user sees — and `assert_the_fixture_is_not_vacuous` pins it.
    result.window.set_visible(true);
    (app, result, rx)
}

// ---------------------------------------------------------------------------
// Reading the surface the way the driver reads it
// ---------------------------------------------------------------------------

/// A GObject type name — `GtkBox`, `AdwActionRow`. GTK answers `widget_name()`
/// with the type name when nothing set one; test ids are kebab-case by ui.yaml
/// convention, so the two vocabularies separate without a hard-coded list.
fn looks_like_a_gtype(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && !name.contains('-')
}

/// Every test id under `root` that the DRIVER can currently see, in the
/// driver's own document order.
fn showing_ids(root: &impl IsA<gtk::Widget>) -> Vec<String> {
    fn walk(w: &gtk::Widget, out: &mut Vec<String>) {
        let name = w.widget_name();
        if !name.is_empty() && !looks_like_a_gtype(&name) {
            out.push(name.to_string());
        }
        let mut c = w.first_child();
        while let Some(child) = c {
            if crate::automation::find::is_showing(&child) {
                walk(&child, out);
            }
            c = child.next_sibling();
        }
    }
    let mut out = Vec::new();
    walk(root.upcast_ref(), &mut out);
    out
}

// ---------------------------------------------------------------------------
// The invariants — few, and true by construction of the ID contract
// ---------------------------------------------------------------------------

/// The ids ui.yaml declares `indexed: true` — the ONLY ids a surface may show
/// more than once (list rows, stat cards, per-kind checkboxes).
///
/// Read from ui.yaml itself rather than restated here, because a hand-copied
/// list is a second authority that drifts the week it is written — ui.yaml is
/// the one owner of element IDs and their scope. The parse is
/// deliberately shallow — a registry entry is a 2-space-indented `id:` line and
/// its `indexed: true` sits under it — and it fails LOUD rather than quiet: if
/// the format ever changes, the set comes back short and [`I1`] starts flagging
/// legitimate indexed ids, which is a red, not a silent pass.
///
/// [`I1`]: check_no_duplicate_non_indexed_ids
fn indexed_ids() -> std::collections::BTreeSet<String> {
    const UI_YAML: &str = include_str!("../../../tests/e2e-unified/ui.yaml");
    let mut out = std::collections::BTreeSet::new();
    let mut current: Option<&str> = None;
    for line in UI_YAML.lines() {
        if let Some(rest) = line.strip_prefix("  ")
            && !rest.starts_with(' ')
            && let Some(id) = rest.strip_suffix(':')
            && !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            current = Some(id);
        } else if line.trim() == "indexed: true"
            && let Some(id) = current
        {
            out.insert(id.to_string());
        }
    }
    assert!(
        out.len() > 20,
        "the ui.yaml indexed-id scan found only {} ids — the registry format changed and this \
         parse no longer sees it; fix the parse rather than the invariant",
        out.len()
    );
    out
}

/// **I1 — a non-indexed id never resolves to more than one showing widget.**
///
/// `automation::find` returns the FIRST showing match (preferring a mapped one),
/// so a second widget wearing the same id makes every `get_text`/`click`/
/// `get_attr` on it a coin flip decided by tree order — the test reads a widget
/// its author never meant, and reports the wrong thing about the product rather
/// than failing. ui.yaml's `indexed: true` ids are the declared exception: they
/// are addressed positionally (`folder-row[2]`) precisely because they repeat.
///
/// True by construction of the ID contract, which is why it can be asserted on
/// every surface rather than page by page.
fn check_no_duplicate_non_indexed_ids(
    ids: &[String],
    indexed: &std::collections::BTreeSet<String>,
    ctx: &str,
) -> Result<(), String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for id in ids {
        *counts.entry(id.as_str()).or_default() += 1;
    }
    let offenders: Vec<String> = counts
        .iter()
        .filter(|(id, n)| **n > 1 && !indexed.contains(**id))
        .map(|(id, n)| format!("{id} ×{n}"))
        .collect();
    if offenders.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{ctx}: {} id(s) show more than once and are NOT `indexed: true` in ui.yaml, so \
         `find` resolves them by tree order: {}",
        offenders.len(),
        offenders.join(", ")
    ))
}

/// **I2 — every surface a user can reach shows a heading.**
///
/// ui.yaml's `global.elements` requires `page-heading` on every authenticated
/// page (ui.yaml § global — "MUST be present on every authenticated page in all
/// 7 apps"), and the smoke tests read it to know a page loaded. The admin
/// shell's sub-pages are the uniform cross-app exception: they carry their own
/// scoped `*-heading` id instead (`admin-dashboard-heading` — the same shape on
/// tui, android, apple and linux alike), so the invariant is "a heading shows",
/// not "this exact id shows". Two Settings sub-pages carry a THIRD shape —
/// ui.yaml's own page-landmark id in place of a `-heading`-suffixed one
/// (`muted-words`, `settings-logs`; windows and tui use the identical id for
/// the same purpose) — allowed here for the same reason. A surface showing
/// NONE of the three is one the user cannot name — the class this catches.
fn check_surface_has_a_heading(ids: &[String], ctx: &str) -> Result<(), String> {
    const PAGE_LANDMARK_HEADINGS: [&str; 2] = ["muted-words", "settings-logs"];
    if ids.iter().any(|id| {
        id == "page-heading"
            || id.ends_with("-heading")
            || PAGE_LANDMARK_HEADINGS.contains(&id.as_str())
    }) {
        return Ok(());
    }
    Err(format!(
        "{ctx}: shows no heading — neither the global `page-heading`, a page-scoped \
         `*-heading`, nor a ui.yaml page-landmark id — so nothing on screen says which page \
         this is ({} showing ids)",
        ids.len()
    ))
}

/// **I6 — no affordance whose wire kind is `OnlineOnly` is enabled while there
/// is no nest.** The twin of tui's I6 (`apps/fauna-tui/src/walk.rs`), asserting
/// the same charter sentence over the same shared rule
/// (`account-data-plane.md` § The offline-mutation contract, class 3).
///
/// The fixture's client dials a closed port and never connects, so the gate's
/// state is the app's own start state, `"disconnected"` — which is what makes
/// this assertable on every surface rather than only on one the test drove
/// offline by hand.
///
/// It reads the app's live declaration registry rather than the widget tree,
/// because a declaration whose widget has been dropped is exactly the case a
/// tree walk cannot distinguish from "correctly gated".
fn check_online_only_affordances_are_disabled(ctx: &str) -> Result<(), String> {
    let state = crate::offline_gate::connection_state();
    // The invariant is only a claim while the link is down. Every job on this
    // process's one GTK thread shares the gate's `thread_local!` state, so a
    // sibling test that left it `"connected"` would turn this into a silent
    // pass on every surface — the vacuity that must red, not slip through.
    if fauna_protocol::offline_class::affordance("fauna.admin.factory_reset", state).is_available()
    {
        return Err(format!(
            "{ctx}: the gate's state is {state:?}, which gates nothing — this invariant \
             would pass vacuously. The offline fixture must leave it offline."
        ));
    }
    for (id, kind, enabled) in crate::offline_gate::declarations() {
        let verdict = fauna_protocol::offline_class::affordance(kind, state);
        if !verdict.is_available() && enabled {
            return Err(format!(
                "{ctx}: `{id}` issues {kind}, which is OnlineOnly, and the link is \
                 {state} — but the control is still enabled"
            ));
        }
    }
    Ok(())
}

/// **I7 — a declared wire kind is one the classification table knows.**
///
/// Exists because [`fauna_protocol::offline_class::affordance`] reads an
/// unregistered kind as *available* by design (its ruling 2, so a typo can
/// never become a dead button in a user's hands) — which means a misspelled
/// declaration silently ungates its control and I6 cannot see it. tui states
/// the identical reason for its own I7.
fn check_declared_kinds_are_registered(ctx: &str) -> Result<(), String> {
    for (id, kind, _) in crate::offline_gate::declarations() {
        if fauna_protocol::offline_class::offline_class(kind).is_none() {
            return Err(format!(
                "{ctx}: `{id}` declares {kind}, which no registered kind matches — the \
                 gate reads an unknown kind as available, so this control is ungated"
            ));
        }
    }
    Ok(())
}

/// **I8 — a tooltip never merely restates the widget's own test id.**
///
/// A test id is an internal kebab-case token; a tooltip is user-visible prose.
/// A widget wearing its own id as its tooltip costs twice, and both costs were
/// measured:
///
/// * **The user sees it.** Hovering a post card popped up a tooltip reading
///   `post-card` — internal vocabulary painted into the product.
/// * **It blocks on the X server, at build time, once per widget.**
///   `gtk_widget_set_tooltip_text` triggers a tooltip query, which asks the
///   display for the pointer — `XIQueryPointer` → `_XReply` → `poll`. A stall
///   stack caught the feed's per-post render sitting in exactly that. So the
///   cost lands on a *render loop*, once per card, and is invisible at the call
///   site because setting a tooltip reads as free.
///
/// [`crate::testid::set_test_id`] used to make this stamp on every tagged
/// widget and no longer does. This invariant is what stops it coming back one
/// hand-written call site at a time — the shape [`set_test_id`]'s own guard
/// cannot see, because that guard only knows the widgets it tags itself.
///
/// It is safe as a *class* assertion because the two vocabularies never
/// legitimately collide: real tooltips are sentences ("Like", "Export a
/// calendar as .ics file"), ids are kebab tokens.
///
/// [`set_test_id`]: crate::testid::set_test_id
fn check_no_tooltip_restates_a_test_id(
    root: &impl IsA<gtk::Widget>,
    ctx: &str,
) -> Result<(), String> {
    fn walk(w: &gtk::Widget, out: &mut BTreeMap<String, usize>) {
        let name = w.widget_name();
        if !name.is_empty()
            && !looks_like_a_gtype(&name)
            && w.tooltip_text()
                .is_some_and(|tip| tip.as_str() == name.as_str())
        {
            *out.entry(name.to_string()).or_default() += 1;
        }
        let mut c = w.first_child();
        while let Some(child) = c {
            if crate::automation::find::is_showing(&child) {
                walk(&child, out);
            }
            c = child.next_sibling();
        }
    }
    let mut offenders: BTreeMap<String, usize> = BTreeMap::new();
    walk(root.upcast_ref(), &mut offenders);
    if offenders.is_empty() {
        return Ok(());
    }
    let total: usize = offenders.values().sum();
    let named: Vec<String> = offenders
        .iter()
        .map(|(id, n)| {
            if *n == 1 {
                id.clone()
            } else {
                format!("{id} ×{n}")
            }
        })
        .collect();
    Err(format!(
        "{ctx}: {total} widget(s) carry their own test id as their tooltip, so the user sees \
         internal vocabulary and the build pays an X round trip per widget: {}",
        named.join(", ")
    ))
}

/// I8 detects the shape it exists for — a widget wearing its own test id as
/// its tooltip — and does not flag a real one.
///
/// The sweeps below apply I8 to the app's actual surfaces; this pins the
/// *detector* against a synthetic positive and a negative control, so a later
/// refactor that quietly stops looking (a walk that no longer descends, a
/// comparison that never matches) reds here rather than going silently green
/// over every page.
#[test]
fn the_tooltip_invariant_catches_a_widget_wearing_its_own_id() {
    run_on_gtk_thread(|| {
        let offender = gtk::Button::new();
        offender.set_widget_name("post-card");
        offender.set_tooltip_text(Some("post-card"));
        let err = check_no_tooltip_restates_a_test_id(&offender, "synthetic")
            .expect_err("a widget whose tooltip is its own test id must be flagged");
        assert!(
            err.contains("post-card"),
            "the failure must name the offending id; got: {err}"
        );

        // Negative control: a real, user-facing tooltip on the same id is fine.
        // Without this, an invariant that flagged every tooltip would pass the
        // positive case above and still be wrong.
        let ok = gtk::Button::new();
        ok.set_widget_name("feed-like-button");
        ok.set_tooltip_text(Some("Like"));
        check_no_tooltip_restates_a_test_id(&ok, "synthetic")
            .expect("a real tooltip must not be flagged");

        // And a widget with no tooltip at all — the shape every tagged widget
        // has had since `set_test_id` stopped stamping one.
        let bare = gtk::Button::new();
        bare.set_widget_name("feed-like-button");
        check_no_tooltip_restates_a_test_id(&bare, "synthetic")
            .expect("an untooltipped widget must not be flagged");
    });
}

/// **I9 — enabled means possible** (`enabled-means-possible`; the rule is
/// `ui/README.md` § Offer only what is possible, rule 6). The substance of
/// tui's I8 (`apps/fauna-tui/src/walk.rs`), under linux's next free number:
/// linux's I8 is the tooltip invariant above.
///
/// Every widget painted through the possibility seam (`possible.rs`) is
/// sensitive only while its answer is *possible*, is not shown while its
/// answer is *absent*, and, while insensitive with a *blocked* answer, carries
/// that reason within eyeshot: on its reason line, shown, or as its tooltip.
/// True by construction for a page that leaves both halves to
/// [`crate::possible::paint`]; the ways to break it are a later write past the
/// seam (a `set_sensitive(true)` on a control the answer blocks) and a reason
/// line hidden or rewritten by the page.
///
/// It reads the seam's registry rather than the widget tree, like I6, so it
/// covers every painted widget, including one on a surface the sweep's doors
/// do not reach (the onboarding wizard).
fn check_enabled_means_possible(ctx: &str) -> Result<(), String> {
    check_possibility_over(&crate::possible::declarations(), ctx)
}

/// I9's body over a given list: the walk hands it the live registry, the
/// red-verification a filtered slice of it after a write past the seam.
fn check_possibility_over(painted: &[crate::possible::Painted], ctx: &str) -> Result<(), String> {
    for p in painted {
        let id = p.widget.widget_name();
        if p.widget.is_visible() && !p.answer.is_shown() {
            return Err(format!(
                "{ctx}: `{id}` is shown, but its predicate answers absent — a choice \
                 this person can never make here is offered"
            ));
        }
        if p.widget.is_sensitive() && !p.answer.is_possible() {
            return Err(format!(
                "{ctx}: `{id}` is enabled, but its predicate answers {:?} — an \
                 affordance offered that cannot succeed",
                p.answer
            ));
        }
        if !p.widget.is_sensitive()
            && let Some(reason) = p.answer.reason()
        {
            let text = reason.resolve(crate::i18n::strings::lookup);
            let on_line = p
                .reason_line
                .as_ref()
                .is_some_and(|line| line.is_visible() && line.text() == text);
            let on_tooltip = p.widget.tooltip_text().as_deref() == Some(text.as_str());
            if !on_line && !on_tooltip {
                return Err(format!(
                    "{ctx}: `{id}` is disabled for {:?}, and that reason is painted \
                     nowhere beside it",
                    reason.key
                ));
            }
        }
    }
    Ok(())
}

/// I9's red-verification, kept as a test: the VPS page's Continue is painted
/// from the machine's answer, which with nothing chosen is blocked. Through
/// the seam I9 is green; enable the button past the seam and I9 must red;
/// hide its reason line and I9 must red again.
#[test]
fn enabled_means_possible_reds_on_a_widget_that_bypasses_the_seam() {
    run_on_gtk_thread(|| {
        use fauna_onboarding_machine::OnboardingMachine;
        use fauna_onboarding_machine::observer::NullObserver;
        let m = OnboardingMachine::new(std::sync::Arc::new(NullObserver));
        let (root, refresh) = crate::views::onboarding::vps_config::build(m.clone());
        refresh();
        let mine = || -> Vec<crate::possible::Painted> {
            crate::possible::declarations()
                .into_iter()
                .filter(|p| p.widget.is_ancestor(&root))
                .collect()
        };
        let cont = mine();
        assert_eq!(
            cont.len(),
            1,
            "the VPS page paints Continue through the seam"
        );
        assert_eq!(cont[0].widget.widget_name(), "vps-config-continue-button");
        assert!(
            !cont[0].answer.is_possible(),
            "precondition: nothing is chosen, so the predicate answers blocked"
        );
        check_possibility_over(&cont, "through the seam")
            .expect("the seam disables it and paints its reason");

        cont[0].widget.set_sensitive(true);
        let err = check_possibility_over(&mine(), "bypass")
            .expect_err("I9 must red on a blocked control left enabled");
        assert!(
            err.contains("vps-config-continue-button") && err.contains("enabled"),
            "{err}"
        );

        cont[0].widget.set_sensitive(false);
        if let Some(line) = &cont[0].reason_line {
            line.set_visible(false);
        }
        let err = check_possibility_over(&mine(), "silent")
            .expect_err("I9 must red on a block whose reason is painted nowhere");
        assert!(err.contains("painted nowhere"), "{err}");

        refresh();
        check_possibility_over(&mine(), "repainted").expect("a refresh restores the seam");
    });
}

/// **I11 — shown as answered** (`shown-as-answered`; owned by
/// `docs/goal/architecture/e2e-systematic-ui-walks.md`, the answer and its
/// containers by `ui/README.md` § Offer only what is possible → *The
/// presentation answer*). The substance of tui's I9, under linux's next free
/// number (linux's I9 is `enabled-means-possible`, I10 read-only text).
///
/// Every element placed through the presentation seam (`presentation.rs`) is
/// where its answer places it: in the primary area only when placed `First`;
/// below its page's overflow toggle only when placed `Back`; in a
/// Settings-entry container showing its surface (or held off-screen while
/// that sub-page is not showing) when placed `Settings`, and never on its own
/// page; and not visible anywhere when not placed. A page's toggle is painted
/// exactly when the page has a back-tier element, and its overflow is open
/// only while its toggle is. True by construction for a page that leaves the
/// tier to [`crate::presentation::PageContainers::place`]; the ways to break
/// it are a widget moved past the seam and an app-side condition that places
/// one itself. An element hidden by its governing switch or condition is the
/// hidden-governed invariant's, not this one's.
fn check_shown_as_answered(ctx: &str) -> Result<(), String> {
    check_presentation_over(&crate::presentation::placed(), ctx)?;
    for (toggle, overflow) in crate::presentation::overflows() {
        let backs = crate::presentation::placed()
            .into_iter()
            .filter(|p| p.location == crate::presentation::Location::Overflow)
            .filter(|p| p.widget.is_ancestor(&overflow))
            .count();
        if toggle.is_visible() != (backs > 0) {
            return Err(format!(
                "{ctx}: a page's `page-overflow-toggle` is {} while it holds {backs} \
                 one-step-back element(s)",
                if toggle.is_visible() {
                    "painted"
                } else {
                    "hidden"
                }
            ));
        }
        if overflow.is_visible() && !toggle.is_active() {
            return Err(format!(
                "{ctx}: a page's overflow is open while its toggle is closed"
            ));
        }
    }
    Ok(())
}

/// I11's body over a given list.
fn check_presentation_over(
    placed: &[crate::presentation::Placed],
    ctx: &str,
) -> Result<(), String> {
    use crate::presentation::Location;
    use fauna_core::presentation::Container;
    for p in placed {
        let what = format!("{ctx}: `{}` on `{}`", p.id, p.page);
        match (p.answer.container_on(p.page), &p.location) {
            (None, _) => {
                if p.widget.is_visible() && p.location != Location::Unparented {
                    return Err(format!(
                        "{what} is painted, but its answer places it nowhere"
                    ));
                }
            }
            (Some(Container::Primary), Location::Primary) => {}
            (Some(Container::Overflow), Location::Overflow) => {}
            (Some(Container::SettingsEntry), Location::Unparented) => {}
            (Some(Container::SettingsEntry), Location::SettingsEntry(surface))
                if surface.as_deref() == Some(p.answer.surface.as_str()) => {}
            (Some(container), location) => {
                return Err(format!(
                    "{what} belongs in {container:?} (tier {:?}, surface `{}`) but is painted in {location:?}",
                    p.answer.tier, p.answer.surface
                ));
            }
        }
    }
    Ok(())
}

/// The placement rows I11's fixtures stand on: one of each tier.
static PRESENTATION_FIXTURE: &[fauna_core::presentation::Placement] = &[
    fauna_core::presentation::Placement {
        page: "walk-fixture",
        id: "walk-fixture-back",
        tier: fauna_core::presentation::TierByClass::all(fauna_core::presentation::Tier::Back),
        surface: fauna_core::presentation::PAGE_SURFACE,
        shown_when: None,
        possibility: None,
    },
    fauna_core::presentation::Placement {
        page: "walk-fixture",
        id: "walk-fixture-first",
        tier: fauna_core::presentation::TierByClass::all(fauna_core::presentation::Tier::First),
        surface: fauna_core::presentation::PAGE_SURFACE,
        shown_when: None,
        possibility: None,
    },
    fauna_core::presentation::Placement {
        page: "walk-fixture",
        id: "walk-fixture-settings",
        tier: fauna_core::presentation::TierByClass::all(fauna_core::presentation::Tier::Settings),
        surface: "walk-fixture-sub-page",
        shown_when: None,
        possibility: None,
    },
];

/// I11's red-verification, kept as a test: over fixture rows of the three
/// tiers the seam places each where its answer says and I11 is green, the
/// overflow open or closed and the settings row's sub-page showing or not;
/// move the back-tier element into the primary area past the seam and I11
/// must red; paint the settings-tier element on its own page and it must red
/// again; hide the toggle while it holds an element and it must red.
#[test]
fn shown_as_answered_reds_on_an_element_moved_past_the_seam() {
    run_on_gtk_thread(|| {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let containers =
            crate::presentation::PageContainers::over("walk-fixture", PRESENTATION_FIXTURE);
        let first = gtk::Button::with_label("first");
        let back = gtk::Button::with_label("back");
        let settings = gtk::Button::with_label("settings");
        containers.place("walk-fixture-first", &first, |w| body.append(w));
        containers.place("walk-fixture-back", &back, |w| body.append(w));
        containers.place("walk-fixture-settings", &settings, |w| body.append(w));
        containers.attach_to(&body);
        let entry = crate::presentation::SettingsEntry::new();
        let mine = || -> Vec<crate::presentation::Placed> {
            crate::presentation::placed()
                .into_iter()
                .filter(|p| p.page == "walk-fixture")
                .collect()
        };
        assert_eq!(mine().len(), 3);
        check_shown_as_answered("closed").expect("the seam places each by its tier");
        containers.toggle().set_active(true);
        check_shown_as_answered("open").expect("open overflow");
        entry.show_for(Some("walk-fixture-sub-page"));
        assert!(settings.is_ancestor(entry.widget()));
        check_shown_as_answered("sub-page").expect("the entry holds its row");
        entry.show_for(None);

        body.remove(containers.overflow());
        containers.overflow().remove(&back);
        body.append(&back);
        body.append(containers.overflow());
        let err = check_presentation_over(&mine(), "bypass")
            .expect_err("I11 must red on a back element in the primary area");
        assert!(
            err.contains("walk-fixture-back") && err.contains("Back"),
            "{err}"
        );
        body.remove(&back);
        containers.overflow().append(&back);

        body.append(&settings);
        let err = check_presentation_over(&mine(), "on its page")
            .expect_err("I11 must red on a settings element painted on its own page");
        assert!(err.contains("walk-fixture-settings"), "{err}");
        body.remove(&settings);

        containers.toggle().set_visible(false);
        let err = check_shown_as_answered("no toggle")
            .expect_err("I11 must red on a hidden toggle over a back element");
        assert!(err.contains("page-overflow-toggle"), "{err}");
        containers.toggle().set_visible(true);
        check_shown_as_answered("restored").expect("restored");
    });
}

/// The pilot page: Notifications' rows are every one first-tier, so its
/// elements sit in its header bar exactly as before, no overflow toggle is
/// painted, and I11 holds over it.
#[test]
fn the_notifications_page_paints_as_before_through_the_seam() {
    run_on_gtk_thread(|| {
        let (root, _handles) = crate::views::notifications::build_notifications_view();
        let on_page: Vec<crate::presentation::Placed> = crate::presentation::placed()
            .into_iter()
            .filter(|p| p.widget.is_ancestor(&root))
            .collect();
        let mut ids: Vec<&str> = on_page.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        assert_eq!(
            ids,
            [
                fauna_ui_ids::NOTIFICATION_CLEAR,
                fauna_ui_ids::NOTIFICATION_COUNT_BADGE,
                fauna_ui_ids::NOTIFICATION_MARK_READ,
                fauna_ui_ids::PAGE_HEADING,
            ]
        );
        // The first view: the header bar, and under it the row of page-wide
        // actions that wraps at the narrowest class.
        let header = root.first_child().expect("the header bar");
        let actions = header.next_sibling().expect("the action row");
        assert!(
            actions.is::<gtk::FlowBox>(),
            "the action row follows the header"
        );
        for p in &on_page {
            assert_eq!(
                p.location,
                crate::presentation::Location::Primary,
                "{}",
                p.id
            );
            assert!(
                p.widget.is_ancestor(&header) || p.widget.is_ancestor(&actions),
                "{} left the first view",
                p.id
            );
        }
        // `find_in` prunes hidden subtrees, and a first-tier-only page's
        // toggle is hidden: walk the body's own children instead.
        let toggle = std::iter::successors(root.first_child(), |c| c.next_sibling())
            .find(|c| c.widget_name() == fauna_ui_ids::PAGE_OVERFLOW_TOGGLE)
            .expect("the overflow toggle is seated at the end of the page body");
        assert!(
            !toggle.is_visible(),
            "a first-tier-only page paints no toggle"
        );
        check_presentation_over(&on_page, "notifications").expect("I11 holds");
    });
}

/// The onboarding credential pages paint Verify through the seam: with a
/// provider picked and its required fields empty, the shared answer
/// (`verify_dns_possibility` / `verify_vps_possibility`) is blocked, the
/// button is painted from it, and I9 holds over the page.
#[test]
fn the_credential_verify_buttons_are_painted_from_their_shared_answers() {
    run_on_gtk_thread(|| {
        use fauna_onboarding_machine::OnboardingMachine;
        use fauna_onboarding_machine::observer::NullObserver;
        type Build = fn(std::sync::Arc<OnboardingMachine>) -> (gtk::Box, std::rc::Rc<dyn Fn()>);
        type Case = (&'static str, Build, fn(&OnboardingMachine), &'static str);
        let pages: [Case; 2] = [
            (
                "dns_config",
                crate::views::onboarding::dns_config::build,
                |m| m.select_dns_provider("cloudflare".into()),
                "dns-verify-button",
            ),
            (
                "vps_config",
                crate::views::onboarding::vps_config::build,
                |m| m.select_vps_provider("hetzner".into()),
                "vps-verify-button",
            ),
        ];
        for (page, build, pick, verify_id) in pages {
            let m = OnboardingMachine::new(std::sync::Arc::new(NullObserver));
            pick(&m);
            let (root, refresh) = build(m.clone());
            refresh();
            let painted: Vec<_> = crate::possible::declarations()
                .into_iter()
                .filter(|p| p.widget.is_ancestor(&root))
                .collect();
            let verify = painted
                .iter()
                .find(|p| p.widget.widget_name() == verify_id)
                .unwrap_or_else(|| panic!("{page}: `{verify_id}` is painted through the seam"));
            assert!(
                verify.widget.is_visible() && !verify.answer.is_possible(),
                "{page}: required fields empty, so Verify is shown and blocked"
            );
            check_possibility_over(&painted, page).expect("I9 holds over the page");
        }
    });
}

/// The signed-out wizard forms paint their submit from their shared draft
/// answer (`ui/README.md` § Offer only what is possible, rule 4's form case),
/// the twin of tui's `every_signed_out_form_paints_its_submit_from_its_draft`:
/// for each form a blank, a malformed (where the form has one) and a complete
/// draft, typed into the page's own fields, leave the submit disabled,
/// disabled and live, and I9 holds over the page at every step.
#[test]
fn every_signed_out_form_paints_its_submit_from_its_draft() {
    run_on_gtk_thread(|| {
        use crate::views::onboarding as ob;
        use fauna_onboarding_machine::OnboardingMachine;
        use fauna_onboarding_machine::observer::NullObserver;
        use fauna_ui_ids as ids;
        type Build = Box<dyn Fn(std::sync::Arc<OnboardingMachine>) -> (gtk::Box, Rc<dyn Fn()>)>;
        type Draft = &'static [(&'static str, &'static str)];
        // A placeholder swapped for a 64-hex key at run time: the literal in
        // a shipped file reads as a key to the publish secret scan.
        const KEY: &str = "<a 64-hex identity secret>";
        type Case = (&'static str, Build, &'static str, Vec<(Draft, bool)>);
        let cases: Vec<Case> = vec![
            (
                "identity_import",
                Box::new(|m| ob::identity_import::build(m, false)),
                ids::IMPORT_SUBMIT_BUTTON,
                vec![
                    (&[], false),
                    (&[(ids::PASTE_SECRET_FIELD, "not a key")], false),
                    (&[(ids::PASTE_SECRET_FIELD, KEY)], true),
                ],
            ),
            (
                "recovery_entry",
                Box::new(|m| ob::recovery_entry::build(m, false)),
                ids::RECOVERY_ENTRY_SUBMIT_BUTTON,
                vec![
                    (&[], false),
                    (
                        &[
                            (ids::RECOVERY_ENTRY_PHRASE_FIELD, KEY),
                            (ids::RECOVERY_ENTRY_ACCOUNT_FIELD, "alice"),
                        ],
                        false,
                    ),
                    (
                        &[
                            (ids::RECOVERY_ENTRY_PHRASE_FIELD, KEY),
                            (ids::RECOVERY_ENTRY_ACCOUNT_FIELD, "alice@example.com"),
                        ],
                        true,
                    ),
                ],
            ),
            (
                "emergency_lockout_entry",
                Box::new(ob::emergency_lockout_entry::build),
                ids::SESSIONS_LOCKOUT_BUTTON,
                vec![
                    (&[], false),
                    (
                        &[
                            (ids::PASTE_SECRET_FIELD, KEY),
                            (ids::RECOVERY_ENTRY_ACCOUNT_FIELD, "alice@example.com"),
                            (ids::SESSIONS_LOCKOUT_CONFIRM_FIELD, "lock"),
                        ],
                        false,
                    ),
                    (
                        &[
                            (ids::PASTE_SECRET_FIELD, KEY),
                            (ids::RECOVERY_ENTRY_ACCOUNT_FIELD, "alice@example.com"),
                            (ids::SESSIONS_LOCKOUT_CONFIRM_FIELD, "LOCK"),
                        ],
                        true,
                    ),
                ],
            ),
            (
                "handle_entry",
                Box::new(ob::handle_entry::build),
                ids::HANDLE_CHECK_BUTTON,
                vec![
                    (&[], false),
                    (&[(ids::HANDLE_INPUT, "   ")], false),
                    (&[(ids::HANDLE_INPUT, "alice@example.com")], true),
                ],
            ),
            (
                "invite_request",
                Box::new(|m| ob::invite_request::build(m, false)),
                ids::INVITE_CODE_CHECK_BUTTON,
                vec![
                    (&[], false),
                    (&[(ids::INVITE_CODE_INPUT, "   ")], false),
                    (&[(ids::INVITE_CODE_INPUT, "CODE")], true),
                ],
            ),
            (
                "claim_code",
                Box::new(ob::claim_code::build),
                ids::CLAIM_CODE_SUBMIT_BUTTON,
                vec![
                    (&[], false),
                    (&[(ids::CLAIM_CODE_INPUT, "   ")], false),
                    (&[(ids::CLAIM_CODE_INPUT, "CODE")], true),
                ],
            ),
        ];

        let mut failures = Vec::new();
        for (name, build, submit, drafts) in &cases {
            for (i, (fields, enabled)) in drafts.iter().enumerate() {
                let ctx = format!("{name} draft {i}");
                let m = OnboardingMachine::new(std::sync::Arc::new(NullObserver));
                let (root, refresh) = build(m.clone());
                refresh();
                for (id, value) in fields.iter() {
                    let value = if *value == KEY {
                        "01".repeat(32)
                    } else {
                        (*value).to_string()
                    };
                    crate::testid::find_by_test_id(&root, id)
                        .and_then(|w| w.dynamic_cast::<gtk::Editable>().ok())
                        .unwrap_or_else(|| panic!("{ctx}: `{id}` is an editable field"))
                        .set_text(&value);
                }
                let painted: Vec<_> = crate::possible::declarations()
                    .into_iter()
                    .filter(|p| p.widget.is_ancestor(&root))
                    .collect();
                let Some(p) = painted.iter().find(|p| p.widget.widget_name() == *submit) else {
                    failures.push(format!("{ctx}: `{submit}` is not painted through the seam"));
                    continue;
                };
                if p.widget.is_sensitive() != *enabled || p.answer.is_possible() != *enabled {
                    failures.push(format!(
                        "{ctx}: `{submit}` sensitive={} answer={:?}, want enabled={enabled}",
                        p.widget.is_sensitive(),
                        p.answer
                    ));
                }
                if let Err(e) = check_possibility_over(&painted, &ctx) {
                    failures.push(e);
                }
            }
        }
        assert!(
            failures.is_empty(),
            "signed-out forms break the draft rule:\n  - {}",
            failures.join("\n  - ")
        );
    });
}

/// The onboarding wizard's gates paint from the machine's answers
/// (`ui/README.md` § Offer only what is possible, rule 6), the linux twin of
/// tui's wizard paint: for each button a machine state the gate blocks and
/// one it allows, the button is painted through the seam, its sensitivity is
/// the machine's answer, and I9 holds over the page. The manual provider row
/// covers DNS only and that pick is always possible, so it has no blocked
/// state to pin; the other seven have both.
#[test]
fn the_wizard_gates_are_painted_from_the_machines_answers() {
    run_on_gtk_thread(|| {
        use crate::views::onboarding as ob;
        use fauna_core::possibility::Possibility;
        use fauna_onboarding_machine::observer::NullObserver;
        use fauna_onboarding_machine::snapshots::{
            HandleCheckOutcome, HandleCheckSnapshot, InviteRequestSnapshot, NatModeSnapshot,
            OobCodeState,
        };
        use fauna_onboarding_machine::state::ProviderConnection;
        use fauna_onboarding_machine::{GoalCover, OnboardingMachine, ProviderGoal};
        use fauna_provisioning::dns::DnsZone;
        use fauna_provisioning::registrar::RegistrarAvailability;
        use fauna_provisioning::vps::{ServerTypeInfo, VpsLocation};
        use fauna_ui_ids as ids;
        use std::sync::Arc;

        type Build = fn(Arc<OnboardingMachine>) -> (gtk::Box, Rc<dyn Fn()>);
        type Setup = fn(&OnboardingMachine);
        type Gate = fn(&OnboardingMachine) -> Possibility;

        /// A handle whose domain is bought, the price-agreement path.
        const BUY_HANDLE: &str = "alice@fresh.test";
        fn provider(server: bool, registrar: bool) -> ProviderConnection {
            let mut creds = std::collections::HashMap::new();
            creds.insert(
                "api-token".to_string(),
                fauna_core::secret::SecretString::from("t".to_string()),
            );
            ProviderConnection {
                creds,
                connected: true,
                server_checked: server,
                locations: if server {
                    vec![VpsLocation {
                        id: "fsn1".into(),
                        name: "Falkenstein".into(),
                        city: "Falkenstein".into(),
                        country: "DE".into(),
                    }]
                } else {
                    vec![]
                },
                server_types: if server {
                    vec![ServerTypeInfo {
                        id: "cx23".into(),
                        vcpu: 2,
                        mem_gb: 4.0,
                        disk_gb: 40,
                        price_monthly_cents: 500,
                        currency: "EUR".into(),
                    }]
                } else {
                    vec![]
                },
                listed_for_location: server.then(|| "fsn1".to_string()),
                availability: registrar.then_some(RegistrarAvailability::Buyable {
                    price_cents: 1200,
                    currency: Some("EUR".into()),
                    renewal_cents: Some(1500),
                }),
                ..Default::default()
            }
        }
        /// Buying the handle's domain, DNS kept by hand: the other goals open.
        fn buying(m: &OnboardingMachine) {
            m.begin_create_identity();
            m.set_current_handle(BUY_HANDLE.into());
            m.select_goal_cover(ProviderGoal::Dns, GoalCover::Manual)
                .expect("the manual row covers DNS");
            m.set_handle_check_outcome_for_test(HandleCheckOutcome::DomainAvailable {
                buyable_via_provider: true,
                price: None,
            });
            m.toggle_buy_domain(true);
        }
        /// ... with a registrar and a server provider connected: covered.
        fn covered(m: &OnboardingMachine) {
            buying(m);
            m.set_provider_connection_for_test("porkbun".into(), provider(false, true));
            m.set_provider_connection_for_test("digitalocean".into(), provider(true, false));
        }
        /// ... and continued to the setting-up page, the price unagreed.
        fn entered_unagreed(m: &OnboardingMachine) {
            covered(m);
            m.continue_from_providers()
                .expect("every goal covered, Continue is possible");
        }
        /// A provider that rents servers too: the page keeps "same provider
        /// for the server" ticked, which drops a DNS-only pick.
        fn dns_picked(m: &OnboardingMachine) {
            m.set_current_handle("alice@example.com".into());
            m.select_dns_provider("hetzner".into());
        }

        type Case = (
            &'static str,
            Build,
            &'static str,
            Gate,
            Option<Setup>,
            Setup,
        );
        let cases: Vec<Case> = vec![
            (
                "provider_choice continue",
                ob::provider_choice::build,
                ids::PROVIDER_CHOICE_CONTINUE_BUTTON,
                |m| {
                    m.providers_continue_possibility()
                        .resolving_nested_args(crate::i18n::strings::lookup)
                },
                Some(buying),
                covered,
            ),
            (
                "provider_choice manual DNS cell",
                ob::provider_choice::build,
                "provider-cell[manual][dns]",
                |m| m.provider_cell_possibility("manual".into(), ProviderGoal::Dns),
                None,
                buying,
            ),
            (
                "nest_provisioning start",
                ob::nest_provisioning::build,
                ids::PROVISIONING_START_BUTTON,
                |m| m.provisioning_start_possibility(),
                Some(entered_unagreed),
                |m| {
                    entered_unagreed(m);
                    m.confirm_price();
                },
            ),
            (
                "dns_config continue",
                ob::dns_config::build,
                ids::DNS_CONFIG_CONTINUE_BUTTON,
                |m| m.dns_continue_possibility(),
                Some(dns_picked),
                |m| {
                    dns_picked(m);
                    m.set_dns_state_for_test(|d| {
                        d.verified = true;
                        d.current_zones = vec![DnsZone {
                            id: "zone-1".into(),
                            name: "example.com".into(),
                            nameservers: Vec::new(),
                        }];
                    });
                },
            ),
            (
                "handle_entry continue",
                ob::handle_entry::build,
                ids::HANDLE_ENTRY_CONTINUE_BUTTON,
                |m| m.handle_continue_possibility(),
                Some(|_| {}),
                |m| {
                    m.set_handle_check_snapshot_for_test(HandleCheckSnapshot {
                        continue_enabled: true,
                        ..HandleCheckSnapshot::idle()
                    })
                },
            ),
            (
                "invite_request continue",
                |m| ob::invite_request::build(m, false),
                ids::INVITE_REQUEST_CONTINUE_BUTTON,
                |m| m.invite_continue_possibility(),
                Some(|_| {}),
                |m| {
                    m.set_invite_request_snapshot_for_test(InviteRequestSnapshot {
                        out_of_band_code_state: OobCodeState::Valid {
                            invite_id: "inv-1".into(),
                            supervised_by: None,
                        },
                        ..InviteRequestSnapshot::idle()
                    })
                },
            ),
            (
                "invite_request submit",
                |m| ob::invite_request::build(m, false),
                ids::INVITE_REQUEST_SUBMIT_BUTTON,
                |m| m.invite_submit_possibility(),
                Some(|m| m.set_loading_for_test(true)),
                |_| {},
            ),
            (
                "nat_mode_choice confirm",
                ob::nat_mode_choice::build,
                ids::NAT_MODE_CONFIRM_BUTTON,
                |m| m.nat_mode_submit_possibility(),
                Some(|m| {
                    m.set_nat_mode_snapshot_for_test(NatModeSnapshot {
                        submit_enabled: false,
                        ..NatModeSnapshot::idle()
                    })
                }),
                |_| {},
            ),
        ];

        let mut failures = Vec::new();
        for (name, build, id, gate, blocked, possible) in &cases {
            let states = [(false, *blocked), (true, Some(*possible))];
            for (want, setup) in states {
                let Some(setup) = setup else { continue };
                let ctx = format!("{name} ({})", if want { "possible" } else { "blocked" });
                let m = OnboardingMachine::new(Arc::new(NullObserver));
                setup(&m);
                let answer = gate(&m);
                if answer.is_possible() != want {
                    failures.push(format!("{ctx}: fixture gives {answer:?}"));
                    continue;
                }
                let (root, refresh) = build(m.clone());
                refresh();
                let painted: Vec<_> = crate::possible::declarations()
                    .into_iter()
                    .filter(|p| p.widget.is_ancestor(&root))
                    .collect();
                let Some(p) = painted.iter().find(|p| p.widget.widget_name() == *id) else {
                    failures.push(format!("{ctx}: `{id}` is not painted through the seam"));
                    continue;
                };
                if p.answer != answer || p.widget.is_sensitive() != want {
                    failures.push(format!(
                        "{ctx}: `{id}` sensitive={} painted {:?}, the machine answers {answer:?}",
                        p.widget.is_sensitive(),
                        p.answer
                    ));
                }
                if let Err(e) = check_possibility_over(&painted, &ctx) {
                    failures.push(e);
                }
            }
        }
        assert!(
            failures.is_empty(),
            "wizard gates not painted from the machine:\n  - {}",
            failures.join("\n  - ")
        );
    });
}

/// I10 — read-only text is selectable (`docs/goal/ui/README.md` § Text the
/// person reads can be copied). Two halves: every showing label the rule
/// calls read-only text IS selectable (nothing switched it back off after it
/// mapped), and every showing label wearing a message, error or status id is
/// read-only text — so a status line never ends up classed as a control's
/// caption.
fn check_read_text_is_selectable(root: &impl IsA<gtk::Widget>, ctx: &str) -> Result<(), String> {
    fn is_message_id(id: &str) -> bool {
        id == "error-message"
            || id.ends_with("-error")
            || id.ends_with("-message")
            || id.ends_with("-status")
    }
    fn walk(w: &gtk::Widget, bad: &mut Vec<String>) {
        if let Some(label) = w.downcast_ref::<gtk::Label>() {
            let id = label.widget_name();
            let read = crate::read_text::is_read_text(label);
            if read && !label.is_selectable() {
                bad.push(format!(
                    "{id:?} ({:?}) is text but not selectable",
                    label.text()
                ));
            } else if !read && is_message_id(&id) {
                bad.push(format!(
                    "{id:?} is a message line classed as a control's caption"
                ));
            }
        }
        let mut c = w.first_child();
        while let Some(child) = c {
            if crate::automation::find::is_showing(&child) {
                walk(&child, bad);
            }
            c = child.next_sibling();
        }
    }
    let mut bad = Vec::new();
    walk(root.upcast_ref(), &mut bad);
    if bad.is_empty() {
        Ok(())
    } else {
        Err(format!("{ctx}: I10 read-only text: {}", bad.join("; ")))
    }
}

/// Every invariant over one surface.
fn check_all(
    root: &impl IsA<gtk::Widget>,
    ids: &[String],
    indexed: &std::collections::BTreeSet<String>,
    ctx: &str,
) -> Result<(), String> {
    check_no_duplicate_non_indexed_ids(ids, indexed, ctx)?;
    check_surface_has_a_heading(ids, ctx)?;
    check_online_only_affordances_are_disabled(ctx)?;
    check_declared_kinds_are_registered(ctx)?;
    check_no_tooltip_restates_a_test_id(root, ctx)?;
    check_enabled_means_possible(ctx)?;
    check_read_text_is_selectable(root, ctx)?;
    check_shown_as_answered(ctx)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// The real doors
// ---------------------------------------------------------------------------

/// Every sidebar row the window builds, gated rows included. Not a hand-written
/// page table: the rows come from the app's own `SidebarItem` list, so a new
/// page joins these sweeps by existing.
fn all_sidebar_items() -> Vec<crate::views::sidebar::SidebarItem> {
    use crate::views::sidebar::SidebarItem as S;
    let mut items = S::ALL.to_vec();
    items.push(S::Admin);
    items.push(S::Family);
    items
}

/// Select main-sidebar row `index` the way a click does — `select_row` is what
/// a pointer press ends in, and it emits the `row-selected` the nav is wired to.
fn click_sidebar_row(result: &crate::app::MainWindowResult, index: usize) {
    let list = &result.widgets.sidebar_list_box;
    let row = list
        .row_at_index(index as i32)
        .unwrap_or_else(|| panic!("main sidebar has no row at index {index}"));
    list.select_row(Some(&row));
}

/// The nav rail belonging to a shell, found by its own nav-back button — the
/// rail rows carry no test id (`views/nav_rail.rs` builds bare icon+label
/// rows), so the button is the only anchor, exactly as tui's id-less rail rows
/// force a structural reach.
fn rail_list_for(window: &adw::ApplicationWindow, nav_back_id: &str) -> gtk::ListBox {
    let nav_back = crate::automation::find::find_in(window.upcast_ref(), nav_back_id)
        .unwrap_or_else(|| panic!("{nav_back_id} is not showing — is its shell open?"));
    let rail = nav_back
        .parent()
        .unwrap_or_else(|| panic!("{nav_back_id} has no parent rail"));
    let mut child = rail.first_child();
    while let Some(c) = child {
        if let Ok(list) = c.clone().downcast::<gtk::ListBox>() {
            return list;
        }
        child = c.next_sibling();
    }
    panic!("the rail holding {nav_back_id} has no ListBox of rows");
}

/// Activate rail row `index` the way a click does: `row-activated` is the
/// signal `nav_rail.rs` wires the sub-stack switch to, and it is what a pointer
/// press emits. `select_row` deliberately does NOT switch (the rail syncs its
/// selection FROM the sub-stack), so driving selection instead of activation
/// would walk a surface no user can reach.
fn click_rail_row(rail: &gtk::ListBox, index: usize) {
    let row = rail
        .row_at_index(index as i32)
        .unwrap_or_else(|| panic!("rail has no row at index {index}"));
    rail.emit_by_name::<()>("row-activated", &[&row]);
}

fn rail_row_count(rail: &gtk::ListBox) -> usize {
    let mut n = 0;
    while rail.row_at_index(n as i32).is_some() {
        n += 1;
    }
    n
}

/// The sub-stack a shell's rail drives, found from the shell's own content —
/// the `gtk::Stack` holding its sub-pages.
fn sub_stack_of(shell: &gtk::Widget) -> gtk::Stack {
    fn find(w: &gtk::Widget) -> Option<gtk::Stack> {
        if let Ok(s) = w.clone().downcast::<gtk::Stack>() {
            return Some(s);
        }
        let mut c = w.first_child();
        while let Some(child) = c {
            if let Some(found) = find(&child) {
                return Some(found);
            }
            c = child.next_sibling();
        }
        None
    }
    find(shell).expect("the shell has no sub-stack")
}

// ---------------------------------------------------------------------------
// Sweep 1 — every sidebar page
// ---------------------------------------------------------------------------

/// Exhaustive sweep 1 — **every page the main sidebar can reach**, entered
/// through the real row selection: the nav lands where the row says, and the
/// page it lands on upholds every invariant.
///
/// The gated Admin and Family rows are revealed first through their own
/// production doors (`show_admin_sidebar_row` / `show_family_sidebar_row`), so
/// the two surfaces no ungated walk can reach carry coverage too — tui's own
/// `admin_app()` lesson, where the first sweep pointed at a gated page found a
/// live defect on it.
#[test]
fn every_sidebar_page_upholds_the_invariants() {
    run_on_gtk_thread(|| {
        let indexed = indexed_ids();
        let (_app, result) = offline_window();
        crate::views::sidebar::show_admin_sidebar_row(&result.widgets.sidebar_list_box);
        crate::views::sidebar::show_family_sidebar_row(&result.widgets.sidebar_list_box);

        let mut failures = Vec::new();
        for (i, item) in all_sidebar_items().iter().enumerate() {
            click_sidebar_row(&result, i);
            let want = item.stack_name();
            assert_eq!(
                result.stack.visible_child_name().as_deref(),
                Some(want),
                "selecting the {want:?} sidebar row left the content stack on another page"
            );
            let page = result
                .stack
                .child_by_name(want)
                .unwrap_or_else(|| panic!("no stack child named {want:?}"));
            let ids = showing_ids(&page);
            assert!(
                !ids.is_empty(),
                "the {want:?} page shows no test ids at all — an empty surface, or one whose \
                 whole subtree is hidden"
            );
            if let Err(e) = check_all(&page, &ids, &indexed, &format!("page {want:?}")) {
                failures.push(e);
            }
        }
        // Collected rather than fail-fast: this is a CLASS sweep, and stopping
        // at the first red turns closing the class into N rounds of whack-a-mole.
        assert!(
            failures.is_empty(),
            "{} of 13 sidebar pages break an invariant:\n  - {}",
            failures.len(),
            failures.join("\n  - ")
        );
    });
}

// ---------------------------------------------------------------------------
// Sweep 2 — every shell sub-page, through the id-less rails
// ---------------------------------------------------------------------------

/// Walk every rail row of the shell reached by `tab_index`, checking the
/// invariants on each sub-surface. Returns the sub-page names visited.
fn sweep_shell_rail(
    result: &crate::app::MainWindowResult,
    indexed: &std::collections::BTreeSet<String>,
    tab_index: usize,
    stack_name: &str,
    nav_back_id: &str,
    failures: &mut Vec<String>,
    headless: &mut Vec<String>,
) -> Vec<String> {
    click_sidebar_row(result, tab_index);
    let shell = result
        .stack
        .child_by_name(stack_name)
        .unwrap_or_else(|| panic!("no {stack_name:?} stack child"));
    let rail = rail_list_for(&result.window, nav_back_id);
    let sub_stack = sub_stack_of(&shell);
    let rows = rail_row_count(&rail);
    assert!(
        rows > 1,
        "the {stack_name} rail exposes {rows} row(s) — the sweep would cover nothing"
    );
    let mut visited = Vec::new();
    for row in 0..rows {
        click_rail_row(&rail, row);
        let sub = sub_stack
            .visible_child_name()
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("<row {row}>"));
        let surface = sub_stack
            .visible_child()
            .unwrap_or_else(|| panic!("{stack_name} rail row {row} shows no sub-page"));
        let ids = showing_ids(&surface);
        let ctx = format!("{stack_name} sub-page {sub:?}");
        if let Err(e) = check_no_duplicate_non_indexed_ids(&ids, indexed, &ctx) {
            failures.push(e);
        }
        if let Err(e) = check_surface_has_a_heading(&ids, &ctx) {
            failures.push(e);
            headless.push(sub.clone());
        }
        // The offline invariants read a GLOBAL registry, so today they check the
        // same set on every surface. They are asserted here anyway because that
        // stops being true the moment a lazily-built page declares: the sweep
        // that walks to it is then the only one that can see its declarations.
        if let Err(e) = check_online_only_affordances_are_disabled(&ctx) {
            failures.push(e);
        }
        if let Err(e) = check_no_tooltip_restates_a_test_id(&surface, &ctx) {
            failures.push(e);
        }
        if let Err(e) = check_declared_kinds_are_registered(&ctx) {
            failures.push(e);
        }
        visited.push(sub);
    }
    visited
}

/// Exhaustive sweep 2 — **every Settings sub-page**, drilled into through the
/// rail's own `row-activated`.
///
/// The rail rows carry no test id, so this is coverage the e2e suite
/// structurally cannot have: its only route to a settings sub-page is the `nav`
/// patch, which names the sub-page directly and therefore can never discover
/// one whose rail row is mis-wired.
#[test]
fn every_settings_sub_page_upholds_the_invariants() {
    run_on_gtk_thread(|| {
        let indexed = indexed_ids();
        let (_app, result) = offline_window();
        let mut failures = Vec::new();
        let mut headless = Vec::new();
        let visited = sweep_shell_rail(
            &result,
            &indexed,
            settings_tab_index(),
            "settings",
            "settings-nav-back",
            &mut failures,
            &mut headless,
        );
        // No known-gap list here on purpose (mirrors sweep 3's admin twin,
        // below): every Settings sub-page shows a heading now that the eight
        // linux was missing paint one (`ui/README.md` § Navigation model, "a
        // shell sub-page must paint a real, visible heading").
        assert!(
            headless.is_empty(),
            "Settings sub-page(s) {headless:?} show no heading"
        );
        // Every rail row must land on a DISTINCT sub-page: two rows resolving
        // to one page means a row is mis-wired and a sub-page is unreachable by
        // click — the rail's index-to-name mapping is positional
        // (`nav_rail.rs`), so an entry list that drifts from the stack's child
        // order silently redirects rows.
        let mut seen = std::collections::BTreeSet::new();
        for name in &visited {
            assert!(
                seen.insert(name.clone()),
                "two Settings rail rows both land on {name:?} — the positional row→child \
                 mapping has drifted; visited: {visited:?}"
            );
        }
        assert!(
            failures.is_empty(),
            "{} of {} Settings sub-pages break an invariant:\n  - {}",
            failures.len(),
            visited.len(),
            failures.join("\n  - ")
        );
    });
}

/// Exhaustive sweep 3 — **every Admin sub-page**, the structural twin of sweep
/// 2 (`views/admin.rs` builds its rail through the same `build_nav_rail`), so
/// it inherits the same blind spot if only hand-authored tests cover it.
#[test]
fn every_admin_sub_page_upholds_the_invariants() {
    run_on_gtk_thread(|| {
        let indexed = indexed_ids();
        let (_app, result) = offline_window();
        crate::views::sidebar::show_admin_sidebar_row(&result.widgets.sidebar_list_box);
        let mut failures = Vec::new();
        let mut headless = Vec::new();
        let visited = sweep_shell_rail(
            &result,
            &indexed,
            admin_tab_index(),
            "admin",
            "admin-nav-back",
            &mut failures,
            &mut headless,
        );
        // No known-gap list here on purpose: every admin sub-page shows a
        // heading once `admin-web`'s invisible shim is a real title, so this
        // sweep binds the whole shell with no exceptions.
        assert!(
            headless.is_empty(),
            "admin sub-page(s) {headless:?} show no heading"
        );
        let mut seen = std::collections::BTreeSet::new();
        for name in &visited {
            assert!(
                seen.insert(name.clone()),
                "two Admin rail rows both land on {name:?} — the positional row→child mapping \
                 has drifted; visited: {visited:?}"
            );
        }
        assert!(
            failures.is_empty(),
            "{} of {} Admin sub-pages break an invariant:\n  - {}",
            failures.len(),
            visited.len(),
            failures.join("\n  - ")
        );
    });
}

/// Sweep 4's body — for every sub-page of `shell_stack_name`, drill in, leave
/// through the real sidebar, come back through the real sidebar, and assert the
/// shell landed on its canonical entry.
///
/// This is the class a live user hit on tui — returning to Settings landed on
/// the stale sub-page "stuck forever", one of convention 17's three motivating
/// bugs. Sweep 4 **measured linux as one of the two apps that did not reset**
/// (2026-08-13); the cross-app measurement that followed went 4–2 for resetting
/// and was ruled the same day: `ui/README.md` § Navigation model → *Entering a
/// shell lands on its canonical entry*. Sub-page position is **shell state, not
/// session state**, so crossing into a shell always lands on Settings → Status
/// / Admin → Dashboard, never on the sub-page a previous visit left open. linux
/// conforms as of that ruling (`app.rs`, the content-stack visible-child notify
/// that already swaps the rail now also seats the shell's sub-stack on its
/// root), and this sweep is what holds it there.
///
/// Two properties the sweep pins beyond the landing itself, both of which
/// survive any future re-ruling: re-entry is **deterministic** (twice in a row
/// lands identically — a coin-flip would be a defect under any rule), and the
/// surface it lands on is a **live** one, never a blank or dead sub-page.
///
/// **Red-verified 2026-08-13** (convention 17: a new invariant proves itself
/// against the defect it claims to catch, before it counts as coverage). With
/// `app.rs`'s reset temporarily disabled, both halves fail on the landing
/// assertion specifically — *"re-entering the admin shell after opening
/// `Some("users")` landed on `Some("users")`"*, expected `"dashboard"` — not on
/// the determinism or liveness checks, which stayed green. So the assertion
/// grades the ruled behavior and nothing weaker.
fn assert_shell_re_entry_lands_on_canonical_entry(
    shell_tab: usize,
    shell_stack_name: &str,
    nav_back_id: &str,
    canonical_entry: &str,
    result: &crate::app::MainWindowResult,
) {
    let indexed = indexed_ids();
    let feed = feed_tab_index();

    click_sidebar_row(result, shell_tab);
    let shell = result
        .stack
        .child_by_name(shell_stack_name)
        .unwrap_or_else(|| panic!("no {shell_stack_name} shell"));
    let sub_stack = sub_stack_of(&shell);
    let rail = rail_list_for(&result.window, nav_back_id);

    for row in 0..rail_row_count(&rail) {
        click_sidebar_row(result, shell_tab);
        click_rail_row(&rail, row);
        let drilled = sub_stack.visible_child_name().map(|s| s.to_string());

        let leave_and_return = || {
            click_sidebar_row(result, feed);
            click_sidebar_row(result, shell_tab);
            sub_stack.visible_child_name().map(|s| s.to_string())
        };
        let first = leave_and_return();
        let second = leave_and_return();
        assert_eq!(
            first, second,
            "leaving and re-entering the {shell_stack_name} shell after opening {drilled:?} \
             landed on {first:?} then {second:?} — re-entry is not deterministic"
        );
        assert_eq!(
            first.as_deref(),
            Some(canonical_entry),
            "leaving and re-entering the {shell_stack_name} shell after opening {drilled:?} \
             landed on {first:?} — `ui/README.md` § Navigation model rules that entering a shell \
             lands on its canonical entry ({canonical_entry:?}), never the sub-page a previous \
             visit left open (sub-page position is shell state, not session state)"
        );

        let surface = sub_stack
            .visible_child()
            .expect("re-entering the shell shows some sub-page");
        let ids = showing_ids(&surface);
        let ctx = format!("{shell_stack_name} re-entry after {drilled:?} (landed on {first:?})");
        check_no_duplicate_non_indexed_ids(&ids, &indexed, &ctx).expect("re-entry surface");
    }
}

/// Sweep 4 — the stale-sub-page class, Settings half.
#[test]
fn returning_to_settings_lands_on_the_rail_root() {
    run_on_gtk_thread(|| {
        let (_app, result) = offline_window();
        assert_shell_re_entry_lands_on_canonical_entry(
            settings_tab_index(),
            "settings",
            "settings-nav-back",
            "status",
            &result,
        );
    });
}

/// Sweep 4 — the stale-sub-page class, Admin half. The ruling binds every
/// shell, and linux drives both sub-stacks from the same notify, so pinning
/// only Settings would leave half the implementation ungraded.
#[test]
fn returning_to_admin_lands_on_the_dashboard() {
    run_on_gtk_thread(|| {
        let (_app, result) = offline_window();
        crate::views::sidebar::show_admin_sidebar_row(&result.widgets.sidebar_list_box);
        assert_shell_re_entry_lands_on_canonical_entry(
            admin_tab_index(),
            "admin",
            "admin-nav-back",
            "dashboard",
            &result,
        );
    });
}

/// A sidebar row stays clickable after the page moved by another door.
///
/// The main sidebar navigates on `row-selected`, and a press on a row that is
/// already selected selects nothing — so whenever the content stack moved
/// WITHOUT the sidebar (the quick switcher, a sub-page's "View imported" deep
/// link, a notification tap-through, the agent's nav), the row of the page the
/// user had left kept its selection, and clicking it again went nowhere. The
/// store reviewer journey hit exactly this: Settings entered by `settings-tab`,
/// the feed reached by another door, and the teardown's `settings-tab` press
/// never brought the Settings rail back.
#[test]
fn a_sidebar_row_re_enters_its_page_after_another_door_moved_the_stack() {
    run_on_gtk_thread(|| {
        let (_app, result) = offline_window();
        click_sidebar_row(&result, settings_tab_index());
        assert_eq!(
            result.stack.visible_child_name().as_deref(),
            Some("settings")
        );

        crate::app::navigate_to_section(&result.window, "feed");
        assert_eq!(result.stack.visible_child_name().as_deref(), Some("feed"));

        click_sidebar_row(&result, settings_tab_index());
        assert_eq!(
            result.stack.visible_child_name().as_deref(),
            Some("settings"),
            "a settings-tab press after the stack moved to the feed by another door left the \
             app on {:?} — the sidebar still held the Settings row's selection, so the press \
             selected nothing and the row-selected nav never fired",
            result.stack.visible_child_name()
        );
        assert!(
            showing_ids(&result.window)
                .iter()
                .any(|id| id == "account-settings-link"),
            "back in Settings, the rail's Account row (account-settings-link) is not showing"
        );
    });
}

/// The DATA half of the fix, sibling to the
/// NAVIGATION half pinned above: leaving and returning to the Admin shell
/// through the REAL sidebar door (`select_row` — what `click_sidebar_row`'s
/// own doc comment says a pointer press ends in) must also refetch the
/// shell's dynamic feeds (`FaunaClient::refresh_admin_shell`), the same
/// class of gap `app.rs:1338-1340` already documents for `events` — before
/// this fix, the only door into `refresh_admin_shell`'s constituent fetches
/// was the once-per-session `AdminStatusLoaded` handler (a real nest
/// handshake) and the test-agent's own WS-RPC nav-patch channel
/// (`main.rs`), NEITHER of which a real sidebar click drives.
///
/// Proven without a live nest (this fixture's nest is a closed port —
/// `offline_window`'s own doc comment): `fetch_own_membership_tier_names`
/// unconditionally reports `OwnMembershipTierNamesLoaded` over the UI
/// channel even when the RPC fails (its own doc comment: "A failed read
/// degrades to an empty list"), so observing that message land after a
/// real re-entry is a faithful causal proof that `refresh_admin_shell` ran
/// on this door — with the bug still present, this message never arrives
/// here at all, since this offline fixture never runs the real
/// `AdminStatusLoaded` handshake that is its only other caller.
#[test]
fn returning_to_admin_refreshes_membership_tier_names() {
    run_on_gtk_thread(|| {
        let (_app, result, rx) = offline_window_with_channel();
        crate::views::sidebar::show_admin_sidebar_row(&result.widgets.sidebar_list_box);

        let admin = admin_tab_index();
        let feed = feed_tab_index();

        // First entry (not the edge under test) + leave, so the messages it
        // produces don't get credited to the re-entry below.
        click_sidebar_row(&result, admin);
        click_sidebar_row(&result, feed);
        drain(&rx);

        click_sidebar_row(&result, admin);

        assert!(
            wait_for_own_membership_tier_names_loaded(&rx, Duration::from_secs(10)),
            "returning to the Admin shell via the real sidebar row must refetch \
             own_membership_tier_names (part of `refresh_admin_shell`) — no \
             `OwnMembershipTierNamesLoaded` arrived on the UI channel within the budget"
        );
    });
}

/// Discard every message currently queued, without waiting for more.
fn drain(rx: &mpsc::Receiver<crate::app::UiMessage>) {
    while rx.try_recv().is_ok() {}
}

/// Poll `rx` until `OwnMembershipTierNamesLoaded` arrives or `budget` elapses.
/// Convention 14: a named generous ceiling + deadline poll, never a fixed sleep.
fn wait_for_own_membership_tier_names_loaded(
    rx: &mpsc::Receiver<crate::app::UiMessage>,
    budget: Duration,
) -> bool {
    let deadline = Instant::now() + budget;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        match rx.recv_timeout(remaining) {
            Ok(crate::app::UiMessage::Data(
                crate::app::DataMessage::OwnMembershipTierNamesLoaded { .. },
            )) => return true,
            Ok(_) => continue,
            Err(_) => return false,
        }
    }
}

// ---------------------------------------------------------------------------
// Fixture guards — a sweep that walks a hidden window passes vacuously
// ---------------------------------------------------------------------------

/// The fixture actually shows a surface. Without this, every sweep above could
/// go green over an empty id list forever: GTK's ancestor-aware `is_visible()`
/// reports every descendant of an unshown window hidden, which is exactly what
/// the first run of this walk measured (0 showing ids on all 13 pages).
#[test]
fn the_walk_sees_a_real_surface() {
    run_on_gtk_thread(|| {
        let (_app, result) = offline_window();
        let ids = showing_ids(&result.window);
        assert!(
            ids.len() > 20,
            "the offline fixture shows only {} test ids — the window is not really presented, \
             and every sweep in this module would pass vacuously; ids: {ids:?}",
            ids.len()
        );
        for tab in ["feed-tab", "settings-tab", "conversations-tab"] {
            assert!(
                ids.iter().any(|n| n == tab),
                "the sidebar row {tab} is not showing; ids: {ids:?}"
            );
        }
    });
}

/// The offline gate has something to say on this fixture — the twin guard for
/// invariants I6/I7, which are otherwise satisfied by an EMPTY registry.
///
/// It names the `admin-nest` declarations specifically rather than counting,
/// because a count says nothing about *which* control lost its declaration:
/// silently dropping the `declare_wire_kind` beside a `set_test_id` is the way
/// this mechanism decays, and it decays one control at a time. `build_main_window`
/// builds the admin view eagerly (`app.rs`), so these exist on every surface the
/// sweeps visit, which is what lets I6 run everywhere instead of on one page.
#[test]
fn the_offline_gate_holds_the_admin_nest_page() {
    run_on_gtk_thread(|| {
        let (_app, _result) = offline_window();
        let declared = crate::offline_gate::declarations();
        for id in [
            "admin-service-pairing-toggle",
            "admin-nest-serving-port-save-button",
            "admin-nest-nat-mode-save-button",
            "nest-os-restart-now-button",
            // `admin-factory-reset-button` is absent on purpose: arming the
            // confirm is local, so the wire kind rides on the dialog's confirm
            // button (`views/admin.rs` `build_factory_reset_section`).
            // The outside-app sign-in keys' two dispatching controls: the
            // ordinary rotation, and the one confirm both forced arms share
            // (declared with the key arm's kind until an arm re-declares it).
            // The two arm buttons dispatch nothing, so they declare nothing.
            "admin-nest-oauth-rotate-button",
            "admin-nest-oauth-confirm-button",
        ] {
            let (_, kind, enabled) = declared
                .iter()
                .find(|(name, _, _)| name == id)
                .unwrap_or_else(|| {
                    panic!(
                        "{id} declares no wire kind — its `declare_wire_kind` is gone, so the \
                         control is ungated offline and I6 cannot see it; declared: {:?}",
                        declared.iter().map(|(n, _, _)| n).collect::<Vec<_>>()
                    )
                });
            assert_eq!(
                fauna_protocol::offline_class::offline_class(kind),
                Some(fauna_protocol::offline_class::OfflineClass::OnlineOnly),
                "{id} declares {kind}, which this test assumes is OnlineOnly"
            );
            assert!(
                !enabled,
                "{id} issues {kind} and the fixture has no nest, but it is still enabled"
            );
        }
    });
}

/// The twin guard for the mail-aliases and mail-lists add/edit sheets'
/// submit buttons. Both buttons are persistent widgets whose dispatched kind
/// depends on `ctx.form_mode`, not on anything the widget itself carries, so
/// unlike the toggle in `build_alias_row` (rebuilt fresh from the snapshot on
/// every render) a stale re-declare here is invisible to I6/I7's generic
/// sweep — it only ever sees whatever was declared LAST, correct or not.
/// Named, like `the_offline_gate_holds_the_admin_nest_page`, so a dropped
/// `declare_wire_kind` call fails here with the missing id rather than
/// silently vanishing from the registry.
///
/// Both sheets seed `FormMode::Add`, so the pages' construction-time
/// declaration (`Create`) is what this fixture — which never clicks Edit —
/// can observe; `open_add_sheet`/`open_edit_sheet`'s re-declare calls are the
/// same one-line shape, exercised by `just fauna-linux-test-check`'s existing
/// GTK compile check rather than re-proven here.
#[test]
fn the_offline_gate_holds_the_mail_aliases_and_mail_lists_submit_buttons() {
    run_on_gtk_thread(|| {
        let (_app, _result) = offline_window();
        let declared = crate::offline_gate::declarations();
        for (id, expected_kind) in [
            (
                "mail-aliases-add-sheet-submit-button",
                "fauna.bridges.create_account_alias",
            ),
            (
                "mail-lists-add-sheet-submit-button",
                "fauna.bridges.create_account_list",
            ),
        ] {
            let (_, kind, enabled) = declared
                .iter()
                .find(|(name, _, _)| name == id)
                .unwrap_or_else(|| {
                    panic!(
                        "{id} declares no wire kind — its `declare_wire_kind` is gone, so the \
                         control is ungated offline and I6 cannot see it; declared: {:?}",
                        declared.iter().map(|(n, _, _)| n).collect::<Vec<_>>()
                    )
                });
            assert_eq!(
                *kind, expected_kind,
                "{id} declares {kind}, not the seeded FormMode::Add kind {expected_kind}"
            );
            assert_eq!(
                fauna_protocol::offline_class::offline_class(kind),
                Some(fauna_protocol::offline_class::OfflineClass::OnlineOnly),
                "{id} declares {kind}, which this test assumes is OnlineOnly"
            );
            assert!(
                !enabled,
                "{id} issues {kind} and the fixture has no nest, but it is still enabled"
            );
        }
    });
}

fn tab_index_of(target: crate::views::sidebar::SidebarItem) -> usize {
    all_sidebar_items()
        .iter()
        .position(|i| *i == target)
        .expect("sidebar item")
}

fn settings_tab_index() -> usize {
    tab_index_of(crate::views::sidebar::SidebarItem::Settings)
}

fn admin_tab_index() -> usize {
    tab_index_of(crate::views::sidebar::SidebarItem::Admin)
}

fn feed_tab_index() -> usize {
    tab_index_of(crate::views::sidebar::SidebarItem::Feed)
}

/// The twin guard for I10, which an app with no selectable text at all would
/// also satisfy: on the real feed and Settings pages some showing text IS
/// selectable, and the sidebar's own row captions — controls — are not.
#[test]
fn the_walk_sees_selectable_text_and_unselectable_controls() {
    fn showing_labels(root: &gtk::Widget, out: &mut Vec<gtk::Label>) {
        if let Some(label) = root.downcast_ref::<gtk::Label>() {
            out.push(label.clone());
        }
        let mut c = root.first_child();
        while let Some(child) = c {
            if crate::automation::find::is_showing(&child) {
                showing_labels(&child, out);
            }
            c = child.next_sibling();
        }
    }
    run_on_gtk_thread(|| {
        let (_app, result) = offline_window();
        for (tab, name) in [
            (feed_tab_index(), "feed"),
            (settings_tab_index(), "settings"),
        ] {
            click_sidebar_row(&result, tab);
            let page = result.stack.visible_child().expect("a visible page");
            let mut labels = Vec::new();
            showing_labels(&page, &mut labels);
            let selectable: Vec<_> = labels
                .iter()
                .filter(|l| l.is_selectable())
                .map(|l| l.text().to_string())
                .collect();
            assert!(
                !selectable.is_empty(),
                "the {name} page shows no selectable text at all — the read-text hook did not run; \
                 labels: {:?}",
                labels
                    .iter()
                    .map(|l| (
                        l.text().to_string(),
                        l.is_mapped(),
                        crate::read_text::is_read_text(l)
                    ))
                    .collect::<Vec<_>>()
            );
        }
        let mut captions = Vec::new();
        showing_labels(result.widgets.sidebar_list_box.upcast_ref(), &mut captions);
        assert!(!captions.is_empty(), "the sidebar shows no captions");
        let selectable: Vec<_> = captions
            .iter()
            .filter(|l| l.is_selectable())
            .map(|l| l.text().to_string())
            .collect();
        assert!(
            selectable.is_empty(),
            "sidebar row captions are controls, yet these are selectable: {selectable:?}"
        );
    });
}

// ---------------------------------------------------------------------------
// Sweep 5 — every page at every layout class
// ---------------------------------------------------------------------------
//
// `e2e-systematic-ui-walks.md` § Layout classes: the walk sizes its own window
// to the narrowest width of each class (the floor for compact), checks that
// the window could be made that narrow and that the shell decided the class,
// and asserts the class invariants on every page it reaches.

use fauna_core::presentation::LayoutClass;

const CLASSES: [LayoutClass; 4] = [
    LayoutClass::Compact,
    LayoutClass::Medium,
    LayoutClass::Expanded,
    LayoutClass::Large,
];

/// Run the main loop until `done`, or 10 s.
fn pump_until(done: impl Fn() -> bool) -> bool {
    let ctx = gtk::glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        if !ctx.iteration(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Let pending idles and the next layout land.
fn settle() {
    let ctx = gtk::glib::MainContext::default();
    let until = Instant::now() + Duration::from_millis(60);
    while Instant::now() < until {
        if !ctx.iteration(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Size the walk's window to the narrowest width of `class` and wait until
/// the shell decided `class` at that width.
fn size_window_to(result: &crate::app::MainWindowResult, class: LayoutClass) -> Result<(), String> {
    let width = crate::layout_class::narrowest_px(class);
    crate::layout_class::size_window_to_class(&result.window, class);
    let reached =
        pump_until(|| crate::layout_class::current() == class && result.window.width() == width);
    settle();
    // The page stack crossfades: until it ends, the page left is painted too.
    pump_until(|| !result.stack.is_transition_running());
    settle();
    if reached {
        Ok(())
    } else {
        let min = |w: Option<gtk::Widget>| w.map(|w| w.measure(gtk::Orientation::Horizontal, -1).0);
        let watch = result.window.content();
        let bin = watch.as_ref().and_then(|w| w.first_child());
        Err(format!(
            "asked for a {width} px window ({class:?}); it is {} px and the shell decided {:?} \
             (minimum widths: window {:?}, observer {:?}, bin {:?})",
            result.window.width(),
            crate::layout_class::current(),
            min(Some(result.window.clone().upcast())),
            min(watch.clone()),
            min(bin),
        ))
    }
}

/// Invariant 1 — nothing scrolls sideways: the page asks for no more width
/// than the window of its class has (a wider ask is a window GTK cannot make
/// that narrow, or content clipped off its side).
fn check_fits_the_width(result: &crate::app::MainWindowResult, ctx: &str) -> Result<(), String> {
    let width = result.window.width();
    // The shell's own content, under the observer (whose minimum is the floor
    // whatever the shape asks for).
    let Some(content) = result
        .window
        .content()
        .and_then(|watch| watch.first_child())
    else {
        return Err(format!("{ctx}: the window has no shell content"));
    };
    let (minimum, _, _, _) = content.measure(gtk::Orientation::Horizontal, -1);
    if minimum > width {
        let mut culprits = Vec::new();
        widest_asks(&content, width, &mut Vec::new(), &mut culprits);
        return Err(format!(
            "{ctx}: the page asks for {minimum} px of width in a {width} px window; \
             the asks past it: {}",
            culprits.join("; ")
        ));
    }
    Ok(())
}

/// The deepest widgets under `w` whose own minimum width is over `width` — the
/// widgets a fix for a `width` gap has to change, each named by its path of
/// test ids (or GTK type names where a widget has none).
fn widest_asks(w: &gtk::Widget, width: i32, path: &mut Vec<String>, out: &mut Vec<String>) {
    // A stack's pages not showing are not child-visible: a homogeneous stack's
    // hidden page that drives its width ends the path at the stack itself.
    if !(w.is_visible() && w.is_child_visible()) {
        return;
    }
    let (min, _, _, _) = w.measure(gtk::Orientation::Horizontal, -1);
    if min <= width {
        return;
    }
    let name = w.widget_name();
    path.push(if looks_like_a_gtype(&name) {
        w.type_().name().to_string()
    } else {
        name.to_string()
    });
    let before = out.len();
    let mut child = w.first_child();
    while let Some(c) = child {
        widest_asks(&c, width, path, out);
        child = c.next_sibling();
    }
    if out.len() == before {
        let ask = w.width_request();
        let label = w
            .downcast_ref::<gtk::Label>()
            .map(|l| {
                format!(
                    " label {:?}",
                    l.label().chars().take(40).collect::<String>()
                )
            })
            .unwrap_or_default();
        // No one child is over: the children's sum is (a box laid out
        // horizontally, a split view) — name each with its own minimum.
        let mut parts = Vec::new();
        let mut child = w.first_child();
        while let Some(c) = child {
            if c.is_visible() && c.is_child_visible() {
                let (m, _, _, _) = c.measure(gtk::Orientation::Horizontal, -1);
                let n = c.widget_name();
                parts.push(format!(
                    "{}={m}",
                    if looks_like_a_gtype(&n) {
                        c.type_().name().to_string()
                    } else {
                        n.to_string()
                    }
                ));
            }
            child = c.next_sibling();
        }
        out.push(format!(
            "{} ({min} px{}{label}{})",
            path.join(" > "),
            if ask > 0 {
                format!(", width_request {ask}")
            } else {
                String::new()
            },
            if parts.is_empty() {
                String::new()
            } else {
                format!(" = [{}]", parts.join(" + "))
            }
        ));
    }
    path.pop();
}

/// Invariant 2 — no painted text has zero area, read with the agent's own
/// measure (`automation::painted_text_area`).
fn check_text_has_area(root: &gtk::Widget, ctx: &str) -> Result<(), String> {
    let mut laid_out = Vec::new();
    crate::automation::painted_text_area::laid_out_text(root, &mut laid_out);
    let starved: Vec<String> = laid_out
        .iter()
        .filter(|e| !e.text.trim().is_empty())
        .filter(|e| {
            e.width < fauna_e2e_agent::MIN_READABLE_LAYOUT_UNIT
                || e.height < fauna_e2e_agent::MIN_READABLE_LAYOUT_UNIT
        })
        .map(|e| format!("{} ({}×{})", e.id, e.width, e.height))
        .collect();
    if starved.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{ctx}: text painted with no area: {}",
            starved.join(", ")
        ))
    }
}

/// Invariant 3, its sideways half — every showing id'd widget lies inside the
/// window's width (nothing reachable only by scrolling sideways).
fn check_within_the_window(result: &crate::app::MainWindowResult, ctx: &str) -> Result<(), String> {
    fn walk(w: &gtk::Widget, root: &gtk::Widget, width: f32, out: &mut Vec<String>) {
        if !(w.is_visible() && w.is_child_visible()) {
            return;
        }
        // A scroller built to scroll sideways owns what it scrolls.
        if let Some(scroll) = w.downcast_ref::<gtk::ScrolledWindow>()
            && scroll.hscrollbar_policy() != gtk::PolicyType::Never
        {
            return;
        }
        let name = w.widget_name();
        if !looks_like_a_gtype(&name)
            && let Some(bounds) = w.compute_bounds(root)
            && bounds.x() + bounds.width() > width + 0.5
            && bounds.width() > 0.0
        {
            out.push(format!(
                "{name} (right edge {})",
                bounds.x() + bounds.width()
            ));
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            walk(&c, root, width, out);
            child = c.next_sibling();
        }
    }
    // The observer is the window's content: its box is the room the class
    // was decided for (the window adds only its decoration's margin).
    let Some(root) = result.window.content() else {
        return Err(format!("{ctx}: the window has no content"));
    };
    let mut out = Vec::new();
    walk(&root, &root, root.width() as f32, &mut out);
    if out.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{ctx}: past the window's right edge: {}",
            out.join(", ")
        ))
    }
}

/// The pages the walk reaches at `class`: every sidebar page, and in compact
/// the More hub as well.
fn pages_at(class: LayoutClass) -> Vec<String> {
    let mut pages: Vec<String> = all_sidebar_items()
        .iter()
        .map(|i| i.stack_name().to_string())
        .collect();
    if class == LayoutClass::Compact {
        pages.push(crate::layout_class::MORE_PAGE.to_string());
    }
    pages
}

/// Exhaustive sweep 5 — every page at every class, through the real doors
/// (the sidebar row a click selects, which the compact bar and the More hub
/// also go through), asserting the three layout invariants on each, by kind:
/// `width` (1, the page's minimum width over the window's), `text` (2, painted
/// text with no area), `edge` (3, an element past the window's right edge,
/// read only where the width fits). The window always reaches the class (the
/// shell's own shape fits its narrowest window), and every surface holds all
/// three — no known gap is carried (the first run, 2026-11-21, found 45, every
/// one a page whose own widgets were sized for an 800 px floor or wider; all
/// fixed the same day).
#[test]
fn every_page_upholds_the_layout_invariants_at_every_class() {
    run_on_gtk_thread(|| {
        // The app's own stylesheet, as the app and the e2e agent load it: a
        // width is the one a person sees, never the bare theme's (the
        // mini-month's day cells are 28 px in the app, 50 under the theme).
        crate::load_css();
        let (_app, result) = offline_window();
        crate::views::sidebar::show_admin_sidebar_row(&result.widgets.sidebar_list_box);
        crate::views::sidebar::show_family_sidebar_row(&result.widgets.sidebar_list_box);
        let mut unreached = Vec::new();
        let mut found: std::collections::BTreeMap<(String, String, &str), String> =
            std::collections::BTreeMap::new();
        for class in CLASSES {
            for page in pages_at(class) {
                let ctx = format!("{class:?} page {page:?}");
                match all_sidebar_items()
                    .iter()
                    .position(|i| i.stack_name() == page)
                {
                    Some(i) => click_sidebar_row(&result, i),
                    None => result.stack.set_visible_child_name(&page),
                }
                if let Err(e) = size_window_to(&result, class) {
                    unreached.push(format!("{ctx}: {e}"));
                    continue;
                }
                let surface: gtk::Widget = result.window.clone().upcast();
                let width = check_fits_the_width(&result, &ctx);
                // A page over its width is laid out at its minimum and clipped,
                // so everything spanning it reads past the edge — which then
                // says nothing new, and moves with whatever transient banner
                // happens to be showing. The edge is read where the width fits.
                let edge = if width.is_ok() {
                    check_within_the_window(&result, &ctx)
                } else {
                    Ok(())
                };
                for (kind, check) in [
                    ("width", width),
                    ("text", check_text_has_area(&surface, &ctx)),
                    ("edge", edge),
                ] {
                    if let Err(e) = check {
                        found.insert((class.as_str().to_string(), page.clone(), kind), e);
                    }
                }
            }
        }
        assert!(
            unreached.is_empty(),
            "the window could not be sized into its class:\n  - {}",
            unreached.join("\n  - ")
        );
        assert!(
            found.is_empty(),
            "{} page × class surface(s) break a layout invariant:\n  - {}",
            found.len(),
            found
                .values()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("\n  - "),
        );
    });
}

/// The shape each class paints: compact has the bar and no main sidebar,
/// the other classes the main nav and no bar — feed-tab showing exactly once
/// at each, and connection-status at each.
#[test]
fn each_class_paints_its_navigation_shape() {
    run_on_gtk_thread(|| {
        let (_app, result) = offline_window();
        click_sidebar_row(&result, feed_tab_index());
        for class in CLASSES {
            size_window_to(&result, class).unwrap();
            let ids = showing_ids(&result.window);
            let has = |id: &str| ids.iter().any(|n| n == id);
            let count = |id: &str| ids.iter().filter(|n| *n == id).count();
            assert_eq!(
                count("feed-tab"),
                1,
                "{class:?}: feed-tab must show exactly once; {ids:?}"
            );
            match class {
                LayoutClass::Compact => {
                    assert!(has(fauna_ui_ids::MORE_TAB), "compact paints the bar's More");
                    assert!(!has("settings-tab"), "compact paints no main sidebar");
                }
                _ => {
                    assert!(!has(fauna_ui_ids::MORE_TAB), "{class:?} paints no bar");
                    assert!(has("settings-tab"), "{class:?} paints the main nav");
                }
            }
            assert!(
                has(fauna_ui_ids::CONNECTION_STATUS),
                "{class:?}: connection-status shows"
            );
        }
    });
}

/// The gated entries on the compact Settings root (ui.yaml
/// `navigation.gated_tabs`; `docs/goal/ui/README.md` § Navigation model): with
/// both gates shut neither shows; with both open, compact's Settings root
/// shows `admin-tab` and `family-tab` once each (the sidebar holding them
/// hidden) and no wider class shows either twice; in compact the root's
/// `admin-tab` opens Admin.
#[test]
fn compact_settings_root_carries_the_gated_entries() {
    run_on_gtk_thread(|| {
        let (_app, result) = offline_window();
        let settings_index = all_sidebar_items()
            .iter()
            .position(|i| i.stack_name() == "settings")
            .expect("settings is a sidebar page");
        click_sidebar_row(&result, settings_index);
        size_window_to(&result, LayoutClass::Compact).unwrap();
        let ids = showing_ids(&result.window);
        assert!(
            !ids.iter().any(|n| n == "admin-tab" || n == "family-tab"),
            "a shut gate shows no entry; {ids:?}"
        );
        crate::views::sidebar::show_admin_sidebar_row(&result.widgets.sidebar_list_box);
        crate::views::sidebar::show_family_sidebar_row(&result.widgets.sidebar_list_box);
        settle();
        for class in CLASSES {
            click_sidebar_row(&result, settings_index);
            size_window_to(&result, class).unwrap();
            let ids = showing_ids(&result.window);
            for id in ["admin-tab", "family-tab"] {
                let count = ids.iter().filter(|n| *n == id).count();
                if class == LayoutClass::Compact {
                    assert_eq!(count, 1, "compact: {id} shows once on Settings; {ids:?}");
                } else {
                    // Wider, the Settings shell's rail takes the sidebar slot
                    // and the main nav holding the gated rows is swapped out.
                    assert!(count <= 1, "{class:?}: {id} shows at most once; {ids:?}");
                }
            }
        }
        size_window_to(&result, LayoutClass::Compact).unwrap();
        click_sidebar_row(&result, settings_index);
        settle();
        let entry = crate::automation::find::find_in(result.window.upcast_ref(), "admin-tab")
            .expect("admin-tab shows on the compact Settings root");
        let row = entry
            .downcast_ref::<gtk::ListBoxRow>()
            .expect("admin-tab is a row");
        let list = row
            .parent()
            .and_downcast::<gtk::ListBox>()
            .expect("the entry sits in a list");
        assert_ne!(
            list, result.widgets.sidebar_list_box,
            "in compact admin-tab is the Settings root's, not the hidden sidebar's"
        );
        list.emit_by_name::<()>("row-activated", &[row]);
        settle();
        assert_eq!(result.stack.visible_child_name().as_deref(), Some("admin"));
    });
}

/// The More hub's door and way back, in compact: More opens the hub, a hub
/// row opens its page with `more-back-button`, and the button returns.
#[test]
fn the_more_hub_opens_a_destination_and_comes_back() {
    run_on_gtk_thread(|| {
        let (_app, result) = offline_window();
        size_window_to(&result, LayoutClass::Compact).unwrap();
        let click = |id: &str| {
            let w = crate::automation::find::find_in(result.window.upcast_ref(), id)
                .unwrap_or_else(|| panic!("{id} is not showing"));
            if let Some(b) = w.downcast_ref::<gtk::Button>() {
                b.emit_clicked();
            } else if let Some(row) = w.downcast_ref::<gtk::ListBoxRow>() {
                row.activate();
            } else {
                panic!("{id} is neither a button nor a row");
            }
            settle();
        };
        click(fauna_ui_ids::MORE_TAB);
        assert_eq!(result.stack.visible_child_name().as_deref(), Some("more"));
        assert!(
            showing_ids(&result.window)
                .iter()
                .any(|n| n == fauna_ui_ids::MORE_VIEW)
        );
        click("profile-tab");
        assert_eq!(
            result.stack.visible_child_name().as_deref(),
            Some("profile")
        );
        click(fauna_ui_ids::MORE_BACK_BUTTON);
        assert_eq!(result.stack.visible_child_name().as_deref(), Some("more"));
        click("feed-tab");
        assert_eq!(result.stack.visible_child_name().as_deref(), Some("feed"));
        assert!(
            !showing_ids(&result.window)
                .iter()
                .any(|n| n == fauna_ui_ids::MORE_BACK_BUTTON),
            "a bar page shows no way back to the hub"
        );
    });
}

/// The page's list/detail split, whether the stack page is the split itself
/// or wraps it.
fn split_of(result: &crate::app::MainWindowResult, page: &str) -> adw::NavigationSplitView {
    let child = result
        .stack
        .child_by_name(page)
        .unwrap_or_else(|| panic!("no {page:?} page in the stack"));
    if let Some(split) = child.downcast_ref::<adw::NavigationSplitView>() {
        return split.clone();
    }
    crate::layout_class::descendants_of_type::<adw::NavigationSplitView>(&child)
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("the {page:?} page has no list/detail split"))
}

/// The selection survives every threshold (`ui/README.md` § Navigation model:
/// "narrowing a window with a selection gives the detail with back; widening
/// a compact window that shows a detail gives list + that detail";
/// `e2e-systematic-ui-walks.md` § Layout classes) — tui's
/// `the_selection_survives_every_threshold` on linux's five list/detail
/// pages. Each page opens a detail at `large` through its own door, then the
/// window crosses every threshold down, up and down again: wider than compact
/// the split shows list and detail side by side; in compact it shows the
/// detail (a page holding no selection, its list), the detail's header
/// carrying the way back. A back to the list in compact keeps the selection:
/// widening shows it beside the list and narrowing pushes it again.
#[test]
fn a_selection_survives_every_threshold_on_each_list_detail_page() {
    run_on_gtk_thread(|| {
        use crate::views::sidebar::SidebarItem;
        let (_app, result) = offline_window();
        let manager = crate::conversations::manager();
        let mut failures = Vec::new();
        let pages = [
            (SidebarItem::Conversations, true),
            (SidebarItem::Feed, true),
            (SidebarItem::Bridges, true),
            // The open snapshot is reported from the backups machine's own
            // snapshot on every render, and offline no snapshot can be opened:
            // the walk's backups page holds none, and shows its list in
            // compact. Its open snapshot goes through the same tracker as the
            // three pages above.
            (SidebarItem::Backups, false),
            // A contact row opens that person's Profile page (`contacts.md`
            // § Relationship to Profile): the split never holds a selection.
            (SidebarItem::Contacts, false),
        ];
        for (item, selected) in pages {
            let page = item.stack_name();
            click_sidebar_row(&result, tab_index_of(item));
            size_window_to(&result, LayoutClass::Large).unwrap();
            let split = split_of(&result, page);
            // Open a detail through the page's own door.
            match item {
                SidebarItem::Conversations => {
                    manager.select_thread(fauna_conversations::ThreadId(
                        "row-7107-thread".to_string(),
                    ));
                    pump_until(|| crate::layout_class::has_selection(&split));
                }
                SidebarItem::Bridges => {
                    let row = gtk::ListBoxRow::new();
                    row.set_widget_name("row-7107-bridge");
                    row.set_child(Some(&gtk::Label::new(Some("row-7107-bridge"))));
                    result.widgets.bridges_list_box.append(&row);
                    row.activate();
                }
                _ => {}
            }
            settle();
            if crate::layout_class::has_selection(&split) != selected {
                failures.push(format!("{page}: the detail did not open"));
                continue;
            }
            for class in [
                LayoutClass::Expanded,
                LayoutClass::Medium,
                LayoutClass::Compact,
                LayoutClass::Medium,
                LayoutClass::Expanded,
                LayoutClass::Large,
                LayoutClass::Expanded,
                LayoutClass::Medium,
                LayoutClass::Compact,
            ] {
                if let Err(e) = size_window_to(&result, class) {
                    failures.push(format!("{page}: {e}"));
                    continue;
                }
                let compact = class == LayoutClass::Compact;
                if split.is_collapsed() != compact {
                    failures.push(format!(
                        "{page} at {class:?}: collapsed is {}",
                        split.is_collapsed()
                    ));
                }
                if compact && split.shows_content() != selected {
                    failures.push(format!(
                        "{page} at compact: shows the {} where it holds {} selection",
                        if split.shows_content() {
                            "detail"
                        } else {
                            "list"
                        },
                        if selected { "a" } else { "no" },
                    ));
                }
                if compact
                    && selected
                    && !split.content().is_some_and(|c| {
                        crate::layout_class::descendants_of_type::<adw::HeaderBar>(c.upcast_ref())
                            .iter()
                            .any(|h| h.is_visible())
                    })
                {
                    failures.push(format!(
                        "{page} at compact: the pushed detail paints no header to go back by"
                    ));
                }
            }
            if selected {
                // Back to the list (the header's back pops the content), widen,
                // narrow: the selection is kept and pushed again.
                split.set_show_content(false);
                size_window_to(&result, LayoutClass::Medium).unwrap();
                if !crate::layout_class::has_selection(&split) {
                    failures.push(format!("{page}: a back in compact dropped the selection"));
                }
                size_window_to(&result, LayoutClass::Compact).unwrap();
                if !split.shows_content() {
                    failures.push(format!(
                        "{page}: narrowing after a back did not push the kept selection"
                    ));
                }
            }
        }
        // The conversations manager is the process's singleton.
        manager.clear_selection();
        assert!(
            failures.is_empty(),
            "the selection did not survive a threshold:\n  - {}",
            failures.join("\n  - ")
        );
    });
}

/// Events, linux's one three-region page, keeps its opened event across every
/// threshold (`ui/README.md` § Navigation model → *Page shape per class*;
/// `ui/events.md` § Element IDs, the `event-detail-back` split applied per
/// class): at `large` the detail sits beside the calendars and the grid with no
/// way back; below it the opened event's detail is pushed — over the grid at
/// `medium` and `expanded`, over both in `compact` — with `event-detail-back`
/// painted and the grid's `new-event-btn` given way. The window crosses every
/// threshold down, up and down again with the event open, the page fitting its
/// class at each; then `event-detail-back` in compact closes it, giving the
/// calendars and the grid back (the new-event door with them), and no class
/// pushes a detail again.
#[test]
fn events_pushes_its_opened_event_by_class_across_every_threshold() {
    run_on_gtk_thread(|| {
        use crate::views::sidebar::SidebarItem;
        use fauna_ui_ids as ids;
        crate::load_css();
        let (_app, result) = offline_window();
        click_sidebar_row(&result, tab_index_of(SidebarItem::Events));
        size_window_to(&result, LayoutClass::Large).unwrap();
        let cal = &result.widgets.events_handles.calendar;
        // Open an event through the state the page's card press writes, and
        // the refresh `EventSelected` runs (the walk drains no UI channel).
        let client = Rc::new(crate::client::FaunaClient::new(
            "http://127.0.0.1:1".to_string(),
            "11".repeat(32),
            crate::client::ui_channel().0,
            fauna_launch_machine::LaunchMachine::new(
                std::sync::Arc::new(fauna_launch_machine::NullObserver),
                std::sync::Arc::new(fauna_launch_machine::InMemoryPersistence::new()),
            ),
        ));
        cal.state.borrow_mut().selected_event = Some(crate::rows::EventRow {
            id: "row-7133-event".to_string(),
            calendar_id: "row-7133-calendar".to_string(),
            summary: "row-7133-summary".to_string(),
            start_time: "2026-11-21T10:00:00".to_string(),
            end_time: Some("2026-11-21T11:00:00".to_string()),
            location: None,
            description: None,
            attendance_mode: None,
            capacity: None,
        });
        crate::views::events::event_detail::refresh_event_detail_panel(
            &cal.detail_panel,
            &cal.state,
            &client,
        );
        settle();
        let mut failures = Vec::new();
        let read = |class: LayoutClass, open: bool, failures: &mut Vec<String>| {
            let shown = showing_ids(&result.window);
            let has = |id: &str| shown.iter().any(|s| s == id);
            let pushed = open && class != LayoutClass::Large;
            if crate::layout_class::third_open(&cal.detail_panel) != open {
                failures.push(format!(
                    "{class:?}: the page's record of the opened event is wrong"
                ));
            }
            for (id, want) in [
                (ids::EVENT_DETAIL_SUMMARY, open),
                (ids::EVENT_DETAIL_BACK, pushed),
                (ids::NEW_EVENT_BTN, !pushed),
            ] {
                if has(id) != want {
                    failures.push(format!(
                        "{class:?} with the event {}: {id} {}",
                        if open { "open" } else { "closed" },
                        if want { "is not shown" } else { "is shown" },
                    ));
                }
            }
            if let Err(e) = check_fits_the_width(&result, &format!("{class:?} events")) {
                failures.push(e);
            }
        };
        for class in [
            LayoutClass::Large,
            LayoutClass::Expanded,
            LayoutClass::Medium,
            LayoutClass::Compact,
            LayoutClass::Medium,
            LayoutClass::Expanded,
            LayoutClass::Large,
            LayoutClass::Expanded,
            LayoutClass::Medium,
            LayoutClass::Compact,
        ] {
            if let Err(e) = size_window_to(&result, class) {
                failures.push(format!("events: {e}"));
                continue;
            }
            read(class, true, &mut failures);
        }
        // Back in compact closes the opened event.
        match crate::testid::find_by_test_id(&result.window, ids::EVENT_DETAIL_BACK)
            .and_downcast::<gtk::Button>()
        {
            Some(back) => back.emit_clicked(),
            None => failures.push("compact: no event-detail-back to press".to_string()),
        }
        settle();
        if cal.state.borrow().selected_event.is_some() {
            failures.push("event-detail-back left the event opened".to_string());
        }
        for class in [
            LayoutClass::Compact,
            LayoutClass::Medium,
            LayoutClass::Expanded,
            LayoutClass::Large,
        ] {
            if let Err(e) = size_window_to(&result, class) {
                failures.push(format!("events: {e}"));
                continue;
            }
            read(class, false, &mut failures);
        }
        assert!(
            failures.is_empty(),
            "events did not push its opened event by class:\n  - {}",
            failures.join("\n  - ")
        );
    });
}

/// The backups page's always-shown surfaces are the page's, not the open
/// snapshot's (`ui/README.md` § Navigation model → *Page shape per class*;
/// `ui/backups.md` § Audit-alert surface, § Restore history, § Manage backup
/// destinations): at the compact floor with no snapshot open — the collapsed
/// split showing its list — the `backup-audit-alert` banners, the restore
/// history and the destination list (with its add button and the page's one
/// `error-message` slot) all show without a selection, and they stay shown at
/// every wider class. The banner is planted in the page's alerts box (the
/// offline walk reaches no failing verdict) so its placement is what is read.
#[test]
fn backups_compact_reaches_its_page_surfaces_with_no_snapshot_open() {
    run_on_gtk_thread(|| {
        use crate::views::sidebar::SidebarItem;
        let (_app, result) = offline_window();
        click_sidebar_row(&result, tab_index_of(SidebarItem::Backups));
        let page = result
            .stack
            .child_by_name("backups")
            .expect("a backups page in the stack");
        // The page scroller → its viewport → the page column, whose first
        // child is the alerts box.
        let alerts = page
            .downcast_ref::<gtk::ScrolledWindow>()
            .and_then(|sw| sw.child())
            .and_downcast::<gtk::Viewport>()
            .and_then(|vp| vp.child())
            .and_then(|column| column.first_child())
            .and_downcast::<gtk::Box>()
            .expect("the page opens on its alerts box");
        let banner = gtk::Label::new(Some("a planted audit banner"));
        banner.set_widget_name(fauna_ui_ids::BACKUP_AUDIT_ALERT);
        alerts.append(&banner);
        alerts.set_visible(true);
        let split = split_of(&result, "backups");
        let mut failures = Vec::new();
        for class in [
            LayoutClass::Compact,
            LayoutClass::Medium,
            LayoutClass::Expanded,
            LayoutClass::Large,
            LayoutClass::Compact,
        ] {
            size_window_to(&result, class).unwrap();
            if class == LayoutClass::Compact && split.shows_content() {
                failures.push("compact with no snapshot open shows the detail".to_string());
            }
            let ids = showing_ids(&page);
            for id in [
                fauna_ui_ids::BACKUP_AUDIT_ALERT,
                fauna_ui_ids::RESTORE_HISTORY_SECTION,
                fauna_ui_ids::BACKUP_DESTINATION_ADD_BUTTON,
            ] {
                if !ids.iter().any(|n| n == id) {
                    failures.push(format!("{class:?}: {id} is not showing"));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "the backups page's own surfaces are out of reach:\n  - {}",
            failures.join("\n  - ")
        );
    });
}
