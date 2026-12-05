//! Launch screen — pre-wizard transient view.
//!
//! Shown while the silent challenge runs against a saved nest_url, and
//! during the transient-error retry CTA per
//! `docs/goal/behavior/onboarding.md` "App-launch routing" lines 246-253.
//!
//! Two visual sub-states:
//!
//! - Launching: a spinner + status label "Signing you in…" (no test ID on
//!   either), led — like TransientRetry — by `launch-identity-label`, the
//!   bound account's cached `handle@domain · tier`, absent while the cache
//!   holds no handle (`onboarding.md` § App-launch routing → *The cached
//!   identity on the launch surfaces*).
//!
//! - TransientRetry: title, error description (`launch-transient-error`),
//!   Retry (`launch-retry-button`), "Use a different nest"
//!   (`launch-fallthrough-button`), and (conditionally) "Recover a lost box"
//!   (`launch-recover-button`), and — always, it needs only a cloud token —
//!   "Retire a server" (`launch-retire-button`, opens the `nest_retire` page
//!   over this window: `nest-retirement.md` § Layout & flow). Shown when the silent challenge hits
//!   a retryable network failure; the user can retry, fall through to
//!   the wizard at handle_entry to pick a different domain, or — when the
//!   saved nest is reachable and custodies ≥1 deployment seed — enter box
//!   recovery. The recover button is hidden until the launch-time
//!   reachable-nest box-list read (`set_recover_boxes`) surfaces a box
//!   (box-recovery.md § Recovery UI (step 4); the surviving-device entry,
//!   mirroring the web `recoverableBoxes` gate).
//!
//! - NeedsUpdate: the NON-retry terminal surface shown when the nest
//!   authoritatively reports it is outdated (the launch machine's
//!   `Offline { transient: false }` carrying the localized `fauna.nest.outdated`
//!   message). The message renders in the canonical `error-message` element
//!   (matching web), the Retry button is omitted (retrying the same outdated
//!   nest is futile), and only `launch-fallthrough-button` remains. This is the
//!   "update prompt vs. retry" distinction of `version-compatibility.md` Dim 4 /
//!   `onboarding.md` § App-launch routing (version-mismatch row).
//!
//! - SignInRefused: a nest this app signed in to before now refuses the identity
//!   (the snapshot's `sign_in_refused` side channel on `Offline { transient:
//!   false }`). Paints `launch-sign-in-refused-notice`, WITH `launch-retry-button`
//!   (the admin's restore happens off this device) and `launch-fallthrough-button`.
//!   Mirrors `apps/fauna-tui/src/launch.rs`'s `LaunchSurface::SignInRefused`.
//!
//! - AccountIndexUnreadable: the saved account index is present and this
//!   build cannot use it (`version-compatibility.md` § 5 item 9). Checked
//!   BEFORE every other row — the machine projects it onto
//!   `Offline { transient: false }`, and the verdict rides the additive
//!   `LaunchSnapshot::account_index_refusal` side channel (the same pattern
//!   as `superseded_successor`). Paints `account-index-refusal-warning`,
//!   never a retry and never `launch-fallthrough-button` — the nest is not
//!   the problem. Only the malformed verdict adds
//!   `account-index-reset-button`, which reveals
//!   `account-index-reset-confirm-button` on a first press (a purely local
//!   reveal, no machine round trip) — the documented floor
//!   (`long-term-store.md` § Cleanup contract). Mirrors
//!   `apps/fauna-tui/src/launch.rs`'s `LaunchSurface::AccountIndexUnreadable`.
//!
//! - AccountLocked / IdentityStolenEntry: the locked launch surface
//!   (`devices.md` § The locked state; `ui/sessions.md` § Layout & flow → *The
//!   locked surface (leg 2)*), read off the snapshot's `locked_until_secs` side
//!   channel. The notice (`launch-account-locked-notice`) and its one action
//!   (`launch-account-locked-stolen-button`) — no retry, no fallthrough — and the
//!   `identity_stolen_entry` step over the existing recovery ids, which runs the
//!   stolen-identity ceremony with no session. Twin of tui's `locked.rs`.
//!
//! The 404-unregistered, decommissioned, and authenticated outcomes do
//! NOT use this view; they navigate immediately to the wizard at
//! invite_request, the wizard at handle_entry, or the authenticated main
//! window respectively (per the target doc's failure-mode table).
//!
//! ui.yaml: `onboarding.launch_retry` page. Cross-app peer
//! implementations:
//! - Web: `apps/fauna-web/src/routes/onboarding/+page.svelte` (`launchState`).
//! - macOS: `apps/fauna-apple/Fauna-macOS/Views/MainWindow/ContentView.swift`
//!   (`LaunchProgressView` + `LaunchRetryView`).
//! - Windows: `apps/fauna-windows/FaunaApp/FaunaApp/Views/LaunchRetryPage.xaml`.
//! - Android: `apps/fauna-android/app/src/main/java/com/fauna/app/ui/screen/LaunchRetryScreen.kt`.

use fauna_ui_ids as ids;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{Button, Label, Orientation};

use crate::i18n::strings as i18n;
use crate::testid::set_test_id;

/// Visual phase of the launch screen.
#[derive(Clone)]
pub enum LaunchPhase {
    /// Silent challenge in flight. Show spinner + `launch-status` text.
    Launching,
    /// Transient network failure. Show title + `launch-transient-error`
    /// (with the given message) + `launch-retry-button` +
    /// `launch-fallthrough-button`.
    TransientRetry { error: String },
    /// Terminal version mismatch: the nest reported it is outdated
    /// (`fauna.nest.outdated`). Show the localized `error` in `error-message`
    /// and `launch-fallthrough-button` only — NO `launch-retry-button` (retrying
    /// the same outdated nest is futile). version-compatibility.md Dim 4.
    NeedsUpdate { error: String },
    /// A nest this app signed in to before now refuses the identity (the
    /// machine's `Offline { transient: false }` told apart by the snapshot's
    /// `sign_in_refused` side channel; `onboarding.md` § App-launch routing →
    /// the previously-signed-in row). Show the sentence in
    /// `launch-sign-in-refused-notice`, **with** `launch-retry-button` — the
    /// remedy (the admin's restore) happens off this device, and the machine
    /// honours the retry from this state — plus `launch-fallthrough-button`.
    /// Twin of tui's `LaunchSurface::SignInRefused`.
    SignInRefused { error: String },
    /// The nest's pinned deployment identity changed, or it can no longer prove
    /// the identity we pinned (security.md § Transport trust — the
    /// SSH `known_hosts` model). Show the localized warning in `error-message`
    /// and `launch-fallthrough-button` only — NO `launch-retry-button`: a retry
    /// cannot change the verdict, and must never silently re-pin.
    ///
    /// The full uniform surface: the warning + the "trust this nest" re-trust
    /// button (`nest-identity-changed-trust-button` →
    /// `LaunchMachine::trust_nest_identity()`) + the fallthrough. `ui.yaml`'s
    /// `launch_identity_changed` was widened out of `platforms: [web]` to all
    /// apps (user-approved, rule A, 2026-07-13), so this is the same surface
    /// web renders. Linux warns and offers both ways out, rather than — as it
    /// did before this arm existed — falling into the catch-all and rendering a
    /// *dead* Retry button (`retry_silent_challenge()` is a no-op outside
    /// `Offline{transient:true}`) over a raw Rust debug dump.
    IdentityChanged { error: String },
    /// The fork variant of `launch_identity_changed` (`box-recovery.md`
    /// § Client acceptance — re-pin on a verified chain): the machine reported
    /// rotation-chain fork evidence (`LaunchSnapshot::identity_fork`). `warning`
    /// is the localized sentence naming BOTH heads, painted in
    /// `nest-identity-fork-warning`. **No trust button** — the machine refuses
    /// the re-trust on a fork, and an affordance that refuses is a lie; the
    /// fallthrough is the only way out. Twin of tui's
    /// `LaunchSurface::IdentityForked`.
    IdentityForked { warning: String },
    /// The saved account index is present and this build cannot use it
    /// (`version-compatibility.md` § 5 item 9). Show
    /// `account-index-refusal-warning` with the verdict's message; the
    /// `NewerBuild` verdict offers no action, the `Malformed` verdict adds
    /// `account-index-reset-button` (reveals the confirm) or, once revealed,
    /// `account-index-reset-confirm-button` (runs the documented floor).
    /// Never `launch-retry-button` or `launch-fallthrough-button` — the nest
    /// was never contacted.
    AccountIndexUnreadable {
        refusal: fauna_launch_machine::AccountIndexRefusal,
        /// The malformed verdict's start-over has been pressed and the
        /// confirm — which states the residual — is showing. Always `false`
        /// for the `NewerBuild` verdict, which offers no action at all.
        confirming: bool,
    },
    /// The machine is parked on `fauna.auth.account_locked` until
    /// `locked_until_secs` (the snapshot's side channel). Show
    /// `launch-account-locked-notice` — the lock sentence, the unlock time
    /// through the shared `format_unix_local`, and that a lock the owner did
    /// not set means somebody holds the secret key — and
    /// `launch-account-locked-stolen-button`. Never a retry or a fallthrough:
    /// nothing clears the lock before its time, and the machine runs the one
    /// refresh at that time itself.
    AccountLocked { locked_until_secs: u64 },
    /// `identity_stolen_entry`: the stolen-identity ceremony from outside a
    /// session, over the existing ids — `recovery-entry-phrase-field`,
    /// `identity-stolen-confirm-field`, `identity-stolen-button`,
    /// `recovery-entry-back-button`, and `error-message`.
    IdentityStolenEntry { locked_until_secs: u64 },
}

/// The `retry_box`'s title text for the three phases that show it — chrome,
/// not an automatable element (no test id; mirrors tui's `LaunchSurface::
/// title()`). NeedsUpdate/IdentityChanged re-label rather than reuse
/// `RETRY_TITLE`: the nest WAS reached in both, so "Couldn't reach your nest"
/// would misstate what happened (copy-audit, 2026-08-04).
/// Whether `phase` carries `launch-identity-label`: only `launch_progress`
/// (Launching) and `launch_retry` (TransientRetry) — every other launch
/// surface names its own problem (`onboarding.md` § App-launch routing → *The
/// cached identity on the launch surfaces*).
fn identity_shown(phase: &LaunchPhase) -> bool {
    matches!(
        phase,
        LaunchPhase::Launching | LaunchPhase::TransientRetry { .. }
    )
}

/// This surface's name in `fauna_e2e_agent::ROOT_SURFACE_KEY`'s journal: its
/// ui.yaml page, or a `launch_*` name for a surface ui.yaml gives no page of
/// its own — the same names tui's `LaunchSurface::root_surface_name` gives. A
/// total match, so a new phase must be named here.
fn root_surface_name(phase: &LaunchPhase) -> &'static str {
    match phase {
        LaunchPhase::Launching => fauna_e2e_agent::ROOT_SURFACE_LAUNCH_PROGRESS,
        LaunchPhase::TransientRetry { .. } => "launch_retry",
        LaunchPhase::NeedsUpdate { .. } => "launch_needs_update",
        LaunchPhase::SignInRefused { .. } => "launch_sign_in_refused",
        LaunchPhase::IdentityChanged { .. } | LaunchPhase::IdentityForked { .. } => {
            "launch_identity_changed"
        }
        LaunchPhase::AccountIndexUnreadable { .. } => "launch_account_index_unreadable",
        LaunchPhase::AccountLocked { .. } => "launch_account_locked",
        LaunchPhase::IdentityStolenEntry { .. } => "identity_stolen_entry",
    }
}

/// The recover entry's answer: the shared `launch_recover_possibility` over
/// the custodied boxes the launch-time read found (absent with none).
fn recover_answer(boxes: &[String]) -> fauna_core::possibility::Possibility {
    fauna_launch_machine::launch_recover_possibility(u32::try_from(boxes.len()).unwrap_or(u32::MAX))
}

/// Paint the account-index refusal surface: the warning, and the reset /
/// confirm buttons from the shared
/// `AccountIndexRefusal::start_over_possibility`. Whether the start-over is
/// offered at all is that answer (a newer build's index is intact and an
/// update restores it: absent); which of its two buttons shows, the reveal
/// then the confirm stating the residual, is this surface's step.
fn paint_account_index(
    warning: &Label,
    reset: &Button,
    confirm: &Button,
    refusal: &fauna_launch_machine::AccountIndexRefusal,
    confirming: bool,
) {
    let start_over = refusal.start_over_possibility();
    warning.set_visible(true);
    match (start_over.is_shown(), confirming) {
        (false, _) => {
            warning.set_text(i18n::onboarding::launch::INDEX_NEWER_BUILD);
            crate::possible::paint(reset, None, start_over.clone());
            crate::possible::paint(confirm, None, start_over);
        }
        (true, false) => {
            warning.set_text(i18n::onboarding::launch::INDEX_MALFORMED);
            crate::possible::paint(reset, None, start_over);
            confirm.set_visible(false);
        }
        (true, true) => {
            warning.set_text(i18n::onboarding::launch::INDEX_MALFORMED_RESET_RESIDUAL);
            reset.set_visible(false);
            crate::possible::paint(confirm, None, start_over);
        }
    }
}

fn retry_title_text(phase: &LaunchPhase) -> &'static str {
    match phase {
        LaunchPhase::Launching | LaunchPhase::TransientRetry { .. } => i18n::launch::RETRY_TITLE,
        LaunchPhase::NeedsUpdate { .. } => i18n::launch::NEEDS_UPDATE_TITLE,
        LaunchPhase::SignInRefused { .. } => i18n::onboarding::launch::SIGN_IN_REFUSED_TITLE,
        LaunchPhase::IdentityChanged { .. } | LaunchPhase::IdentityForked { .. } => {
            i18n::launch::IDENTITY_CHANGED_TITLE
        }
        LaunchPhase::AccountLocked { .. } => i18n::onboarding::launch::ACCOUNT_LOCKED_TITLE,
        LaunchPhase::IdentityStolenEntry { .. } => i18n::settings::recovery_kit::STOLEN,
        LaunchPhase::AccountIndexUnreadable { refusal, .. } => match refusal {
            fauna_launch_machine::AccountIndexRefusal::NewerBuild { .. } => {
                i18n::onboarding::launch::INDEX_NEWER_BUILD_TITLE
            }
            fauna_launch_machine::AccountIndexRefusal::Malformed => {
                i18n::onboarding::launch::INDEX_MALFORMED_TITLE
            }
        },
    }
}

/// Handles the launch view exposes to its caller. Caller wires up
/// `on_retry`, `on_trust`, `on_fallthrough`, and `on_recover` to the
/// silent-challenge controller.
pub struct LaunchView {
    pub window: adw::ApplicationWindow,
    /// Switch the launch screen between Launching and TransientRetry.
    pub set_phase: Rc<dyn Fn(LaunchPhase)>,
    /// Feed the launch-time box list (the hex `nest_actor_id`s from
    /// `crate::client::load_recoverable_boxes` — this device's store joined with
    /// the saved nest). A non-empty list reveals
    /// the surviving-device `launch-recover-button`; empty hides it. Called
    /// best-effort after the transient-retry surface paints, so the button
    /// appears only once the read resolves (box-recovery.md § Recovery UI
    /// (step 4)).
    pub set_recover_boxes: Rc<dyn Fn(Vec<String>)>,
    /// Per `OnboardingResult` convention: exposed so `start_test_agent_if_enabled`
    /// can mirror it into the test-agent JSON payload.
    pub error_label: Label,
    /// The phase on screen — read by the locked notice's follower, which acts
    /// only while the notice itself shows (`main.rs::follow_lock_snapshot`).
    pub phase: Rc<RefCell<LaunchPhase>>,
    /// Settle `identity-stolen-button`'s ceremony: re-arm the step and show
    /// `message` on `error-message` (`None` clears it — the success arm, whose
    /// account switch replaces this window).
    pub settle_stolen: Rc<dyn Fn(Option<String>)>,
    /// The wizard's first-setup glue when this launch is the one a wizard's
    /// `LoggedIn` started (`crate::FirstSetup`): held through every Retry, run
    /// by the `Online` arm, dropped with this view on any other exit.
    pub first_setup: RefCell<Option<crate::FirstSetup>>,
}

/// What the locked surface's two gestures hand the caller.
pub struct LockedHooks {
    /// `identity-stolen-button` pressed with the confirm word typed: run the
    /// ceremony over the pasted kit and answer through
    /// [`LaunchView::settle_stolen`].
    pub on_stolen: Box<dyn Fn(String)>,
    /// `recovery-entry-back-button`: the notice is back on screen; re-read the
    /// machine, which may have left the lock while the user was on the step.
    pub on_back: Box<dyn Fn()>,
}

/// Build the launch window — in `host` when the launch runs in a window that is
/// already on screen (the wizard's, at its `LoggedIn` exit or an append-mode
/// switch: `onboarding.md` § Wizard exit handling → *The wizard becomes the app
/// in place*), else in a new one. Initial phase is `Launching`.
///
/// Caller is responsible for:
/// - Calling `set_phase(TransientRetry { error })` when the silent
///   challenge returns a transient failure.
/// - Tearing down this window (calling `window.destroy()`, NOT
///   `window.close()`) and presenting the next window (main authenticated
///   window or onboarding wizard) when the silent challenge resolves.
///   `close()` fires `connect_close_request`, which calls `app.quit()`
///   for the user-clicked-X case; programmatic teardown must bypass that.
#[allow(clippy::too_many_arguments)] // one callback per launch-surface exit; grouping them would only add a struct to unpack at the one call site
pub fn build_launch_window<F, G, H, R, T, I>(
    app: &adw::Application,
    host: Option<adw::ApplicationWindow>,
    on_retry: F,
    on_fallthrough: G,
    on_recover: H,
    // `launch-retire-button`: open the `nest_retire` page over this window
    // (`nest-retirement.md` § Layout & flow). Always offered on the
    // transient-retry surface — it needs no custodied seed, only a cloud token.
    on_retire: R,
    // `nest-identity-changed-trust-button`: the explicit re-trust
    // (`LaunchMachine::trust_nest_identity()` — forget the pin, re-TOFU,
    // re-challenge). The ONLY path that forgets a pin.
    on_trust: T,
    // `account-index-reset-confirm-button`: the documented floor
    // (`long-term-store.md` § Cleanup contract) — erase every account +
    // wipe the credential namespace + land on onboarding. Only reachable
    // from the `Malformed` verdict's confirm; a no-op call site would be a
    // bug (`views::launch` guards it, not the caller).
    on_reset: I,
    locked: LockedHooks,
) -> LaunchView
where
    F: Fn() + 'static,
    G: Fn() + 'static,
    // Surviving-device recovery entry: receives the launch-time box list
    // (`recoverableBoxes` on web) so the wizard can seed identity + push the
    // boxes into the recovery machine.
    H: Fn(Vec<String>) + 'static,
    R: Fn() + 'static,
    T: Fn() + 'static,
    I: Fn() + 'static,
{
    let outer = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();

    let header = adw::HeaderBar::new();
    header.set_show_end_title_buttons(true);
    header.set_show_start_title_buttons(true);
    outer.append(&header);

    // Banner-level error label for orchestrator-style errors. Always
    // present so the test agent can mirror its content per
    // OnboardingResult convention; visibility is toggled by callers.
    let error_label = Label::new(None);
    error_label.set_halign(gtk::Align::Fill);
    error_label.set_xalign(0.0);
    error_label.set_wrap(true);
    error_label.add_css_class("error-banner");
    error_label.set_visible(false);
    set_test_id(&error_label, ids::ERROR_MESSAGE);
    outer.append(&error_label);

    let center = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(16)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .vexpand(true)
        .hexpand(true)
        .build();
    center.set_margin_top(48);
    center.set_margin_bottom(48);
    center.set_margin_start(48);
    center.set_margin_end(48);
    outer.append(&center);

    // `launch-identity-label` (`launch_progress` + `launch_retry`): the bound
    // account's cached identity, painted by `set_phase` on those two phases
    // only, hidden (absent) on every other surface and while nothing is cached.
    let identity_label = Label::new(None);
    identity_label.add_css_class("dim-label");
    identity_label.set_visible(false);
    set_test_id(&identity_label, ids::LAUNCH_IDENTITY_LABEL);
    center.append(&identity_label);

    // ── Launching sub-state ───────────────────────────────────────────
    let launching_box = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .halign(gtk::Align::Center)
        .build();

    let spinner = gtk::Spinner::new();
    spinner.set_size_request(48, 48);
    spinner.start();
    launching_box.append(&spinner);

    // No test ID on the launching status text — ui.yaml's
    // onboarding.launch_retry page only defines the retry-phase IDs, and
    // peer clients (Windows, Android) don't expose one either.
    let status = Label::new(Some(i18n::launch::SIGNING_IN));
    status.add_css_class("dim-label");
    launching_box.append(&status);

    center.append(&launching_box);

    // ── TransientRetry sub-state ──────────────────────────────────────
    let retry_box = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .halign(gtk::Align::Center)
        .build();
    retry_box.set_visible(false);

    let retry_title = Label::new(Some(i18n::launch::RETRY_TITLE));
    retry_title.add_css_class("title-3");
    retry_box.append(&retry_title);

    let transient_error = Label::new(None);
    transient_error.set_wrap(true);
    transient_error.add_css_class("dim-label");
    set_test_id(&transient_error, ids::LAUNCH_TRANSIENT_ERROR);
    retry_box.append(&transient_error);

    // `launch_identity_changed` (ui.yaml): the SSH known_hosts warning. Its own
    // element, not the generic `error-message` — the page names it explicitly,
    // and an e2e asserting "the user was warned about a changed nest identity"
    // must not be satisfiable by any old error text.
    let identity_warning = Label::new(None);
    identity_warning.set_wrap(true);
    identity_warning.add_css_class("error");
    identity_warning.set_visible(false);
    set_test_id(&identity_warning, ids::NEST_IDENTITY_CHANGED_WARNING);
    retry_box.append(&identity_warning);

    // The fork variant of the same page: its own element naming both heads, so
    // an e2e asserting "the user was told the nest's identity chain forked"
    // cannot be satisfied by the ordinary changed-identity warning.
    let fork_warning = Label::new(None);
    fork_warning.set_wrap(true);
    fork_warning.add_css_class("error");
    fork_warning.set_visible(false);
    set_test_id(&fork_warning, ids::NEST_IDENTITY_FORK_WARNING);
    retry_box.append(&fork_warning);

    // `launch_sign_in_refused` (ui.yaml): the nest no longer signs this identity
    // in. Its own element, like the identity warning, so an e2e asserting "the
    // user was told this nest no longer signs them in" cannot be satisfied by
    // any old error text.
    let sign_in_refused_notice = Label::new(None);
    sign_in_refused_notice.set_wrap(true);
    sign_in_refused_notice.add_css_class("error");
    sign_in_refused_notice.set_visible(false);
    set_test_id(&sign_in_refused_notice, ids::LAUNCH_SIGN_IN_REFUSED_NOTICE);
    retry_box.append(&sign_in_refused_notice);

    // `launch_account_index_unreadable` (ui.yaml): the saved account index is
    // present and this build cannot use it. Its own element — the two
    // verdicts differ in the action they offer, so a generic `error-message`
    // couldn't distinguish "update helps" from "update cannot help".
    let account_index_warning = Label::new(None);
    account_index_warning.set_wrap(true);
    account_index_warning.add_css_class("error");
    account_index_warning.set_visible(false);
    set_test_id(&account_index_warning, ids::ACCOUNT_INDEX_REFUSAL_WARNING);
    retry_box.append(&account_index_warning);

    let buttons = gtk::Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(gtk::Align::Center)
        .build();
    buttons.set_margin_top(12);

    let retry_btn = Button::with_label(i18n::launch::RETRY_BUTTON);
    retry_btn.add_css_class("suggested-action");
    set_test_id(&retry_btn, ids::LAUNCH_RETRY_BUTTON);
    {
        let on_retry = Rc::new(on_retry);
        retry_btn.connect_clicked(move |_| on_retry());
    }
    buttons.append(&retry_btn);

    // "Trust this nest and continue" — the explicit, user-approved re-trust
    // (`LaunchMachine::trust_nest_identity()`: forget the pin, re-TOFU, re-run
    // the silent challenge). Visible ONLY on the IdentityChanged surface; the pin
    // is never forgotten by any other path (no silent re-pin, ever).
    let trust_btn = Button::with_label(i18n::onboarding::launch::IDENTITY_CHANGED_TRUST);
    trust_btn.add_css_class("suggested-action");
    trust_btn.set_visible(false);
    set_test_id(&trust_btn, ids::NEST_IDENTITY_CHANGED_TRUST_BUTTON);
    {
        let on_trust = Rc::new(on_trust);
        trust_btn.connect_clicked(move |_| on_trust());
    }
    buttons.append(&trust_btn);

    // "Start over on this device" — shown ONLY for the malformed verdict,
    // never the version one (`account-index-reset-button`). Reveals
    // `account-index-reset-confirm-button`; performs nothing itself — a
    // purely local reveal, no machine round trip (mirrors tui's
    // `LaunchAction::StartOver`/`reveal_start_over`).
    let account_index_reset_btn =
        Button::with_label(i18n::onboarding::launch::INDEX_MALFORMED_RESET);
    account_index_reset_btn.add_css_class("destructive-action");
    account_index_reset_btn.set_visible(false);
    set_test_id(&account_index_reset_btn, ids::ACCOUNT_INDEX_RESET_BUTTON);
    buttons.append(&account_index_reset_btn);

    // Inline destructive confirm for starting over (mirrors
    // `sign-out-confirm-button`). Its own surface already states the
    // residual (the warning label's text switches to
    // `INDEX_MALFORMED_RESET_RESIDUAL` when this button is shown) before it
    // runs `on_reset` — the documented floor (`clear_all` + re-onboard).
    let account_index_confirm_btn =
        Button::with_label(i18n::onboarding::launch::INDEX_MALFORMED_RESET_CONFIRM);
    account_index_confirm_btn.add_css_class("destructive-action");
    account_index_confirm_btn.set_visible(false);
    set_test_id(
        &account_index_confirm_btn,
        ids::ACCOUNT_INDEX_RESET_CONFIRM_BUTTON,
    );
    buttons.append(&account_index_confirm_btn);

    let fallthrough_btn = Button::with_label(i18n::launch::USE_DIFFERENT_NEST);
    set_test_id(&fallthrough_btn, ids::LAUNCH_FALLTHROUGH_BUTTON);
    {
        let on_fallthrough = Rc::new(on_fallthrough);
        fallthrough_btn.connect_clicked(move |_| on_fallthrough());
    }
    buttons.append(&fallthrough_btn);

    // Surviving-device recovery entry (box-recovery.md § Recovery UI (step 4)).
    // Hidden until the launch-time reachable-nest read (`set_recover_boxes`)
    // surfaces ≥1 custodied box — mirrors the web `{#if recoverableBoxes.length}`
    // gate. On click it hands the read box list to `on_recover`, which seeds the
    // identity for recovery and drops the wizard into `nest_recovery`.
    let recoverable: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let recover_btn = Button::with_label(i18n::onboarding::launch::RECOVER_LOST_BOX);
    recover_btn.add_css_class("flat");
    recover_btn.set_visible(false);
    set_test_id(&recover_btn, ids::LAUNCH_RECOVER_BUTTON);
    {
        let on_recover = Rc::new(on_recover);
        let recoverable = recoverable.clone();
        recover_btn.connect_clicked(move |_| {
            // The gesture asks the answer the button was painted from first
            // (`launch_recover_possibility` over the boxes the read found).
            let boxes = recoverable.borrow().clone();
            if recover_answer(&boxes).is_possible() {
                on_recover(boxes);
            }
        });
    }
    buttons.append(&recover_btn);

    // Retire a server (`nest-retirement.md` § Layout & flow): an unreachable
    // nest is the commonest reason to want the box gone, so this is shown on the
    // transient-retry surface unconditionally (set_phase below).
    let retire_btn = Button::with_label(i18n::onboarding::launch::RETIRE_SERVER);
    retire_btn.add_css_class("flat");
    retire_btn.set_visible(false);
    set_test_id(&retire_btn, ids::LAUNCH_RETIRE_BUTTON);
    {
        let on_retire = Rc::new(on_retire);
        retire_btn.connect_clicked(move |_| on_retire());
    }
    buttons.append(&retire_btn);

    retry_box.append(&buttons);

    // `account-switcher-list` (ui.yaml `onboarding.launch_retry.optional_elements`):
    // the way back to another held account when this one cannot be reached —
    // above all after an append-mode finish whose new account's launch failed
    // (`onboarding.md` § Wizard exit handling → *The finished wizard holds*).
    // Painted by `set_phase` on `TransientRetry` only, and only when the
    // registry holds more than one account; rebuilt from the registry at every
    // paint, like `launch-identity-label`. Twin of tui's
    // `launch::switcher_elements`.
    let switcher_group = adw::PreferencesGroup::builder()
        .title(i18n::settings::account_page::ACCOUNTS)
        .build();
    switcher_group.set_margin_top(12);
    switcher_group.set_visible(false);
    set_test_id(&switcher_group, ids::ACCOUNT_SWITCHER_LIST);
    let switcher_rows: Rc<RefCell<Vec<adw::ActionRow>>> = Rc::new(RefCell::new(Vec::new()));
    let switcher_wired = Rc::new(std::cell::Cell::new(false));
    retry_box.append(&switcher_group);
    center.append(&retry_box);

    // ── The locked surface (leg 2) ───────────────────────────────────────
    let locked_box = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .halign(gtk::Align::Center)
        .build();
    locked_box.set_visible(false);
    locked_box.set_width_request(420);

    let locked_title = Label::new(None);
    locked_title.add_css_class("title-3");
    locked_box.append(&locked_title);

    // `launch_account_locked`: the standing notice and its one action.
    let locked_notice_box = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .build();
    let locked_notice = Label::new(None);
    locked_notice.set_wrap(true);
    locked_notice.add_css_class("error");
    set_test_id(&locked_notice, ids::LAUNCH_ACCOUNT_LOCKED_NOTICE);
    locked_notice_box.append(&locked_notice);
    // The Settings section's own label: one name for the action wherever it is
    // offered.
    let locked_stolen_btn = Button::with_label(i18n::settings::recovery_kit::STOLEN);
    locked_stolen_btn.add_css_class("destructive-action");
    locked_stolen_btn.set_halign(gtk::Align::Center);
    set_test_id(&locked_stolen_btn, ids::LAUNCH_ACCOUNT_LOCKED_STOLEN_BUTTON);
    locked_notice_box.append(&locked_stolen_btn);
    locked_box.append(&locked_notice_box);

    // `identity_stolen_entry`: existing elements only. The Settings section's
    // own warning describes the irreversible act — one sentence everywhere.
    let stolen_box = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .build();
    let stolen_warning = Label::new(Some(i18n::settings::recovery_kit::STOLEN_WARNING));
    stolen_warning.set_wrap(true);
    stolen_warning.add_css_class("dim-label");
    stolen_box.append(&stolen_warning);
    let stolen_phrase = gtk::PasswordEntry::builder().hexpand(true).build();
    stolen_phrase.set_show_peek_icon(true);
    stolen_phrase.set_property(
        "placeholder-text",
        i18n::settings::recovery_kit::KIT_PHRASE_PLACEHOLDER,
    );
    set_test_id(&stolen_phrase, ids::RECOVERY_ENTRY_PHRASE_FIELD);
    stolen_box.append(&stolen_phrase);
    let stolen_confirm = gtk::Entry::builder()
        .hexpand(true)
        .placeholder_text(i18n::settings::recovery_kit::STOLEN_CONFIRM_PLACEHOLDER)
        .build();
    set_test_id(&stolen_confirm, ids::IDENTITY_STOLEN_CONFIRM_FIELD);
    stolen_box.append(&stolen_confirm);
    let stolen_actions = gtk::Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(gtk::Align::End)
        .build();
    let stolen_back = Button::with_label(i18n::common::BACK);
    set_test_id(&stolen_back, ids::RECOVERY_ENTRY_BACK_BUTTON);
    stolen_actions.append(&stolen_back);
    let stolen_btn = Button::with_label(i18n::settings::recovery_kit::STOLEN);
    stolen_btn.add_css_class("destructive-action");
    set_test_id(&stolen_btn, ids::IDENTITY_STOLEN_BUTTON);
    stolen_actions.append(&stolen_btn);
    stolen_box.append(&stolen_actions);
    locked_box.append(&stolen_box);

    center.append(&locked_box);

    // ── Window ────────────────────────────────────────────────────────
    let window = match host {
        Some(host) => {
            crate::window_host::host_content(&host, &outer);
            host
        }
        None => {
            let window = adw::ApplicationWindow::builder()
                .default_width(600)
                .default_height(420)
                .resizable(false)
                .content(&outer)
                .build();
            window.set_application(Some(app));
            window
        }
    };
    crate::window_host::set_root_surface(&window, root_surface_name(&LaunchPhase::Launching));

    // Same close-handling as the onboarding window: app.hold() in main.rs
    // keeps the process alive for the authenticated session, so on a
    // pre-onboarding launch screen we have to quit on close or we leak
    // a headless zombie. Replaces a hosting wizard's own handler.
    {
        let app_for_quit = app.clone();
        crate::window_host::set_close_handler(&window, move |_| {
            app_for_quit.quit();
            gtk::glib::Propagation::Proceed
        });
    }

    // ── set_phase closure ─────────────────────────────────────────────
    let phase_state: Rc<RefCell<LaunchPhase>> = Rc::new(RefCell::new(LaunchPhase::Launching));
    let set_phase: Rc<dyn Fn(LaunchPhase)> = {
        let launching_box = launching_box.clone();
        let retry_box = retry_box.clone();
        let retry_title = retry_title.clone();
        let transient_error = transient_error.clone();
        let retry_btn = retry_btn.clone();
        let recover_btn = recover_btn.clone();
        let retire_btn = retire_btn.clone();
        let error_label = error_label.clone();
        let identity_warning = identity_warning.clone();
        let fork_warning = fork_warning.clone();
        let sign_in_refused_notice = sign_in_refused_notice.clone();
        let trust_btn = trust_btn.clone();
        let fallthrough_btn = fallthrough_btn.clone();
        let account_index_warning = account_index_warning.clone();
        let account_index_reset_btn = account_index_reset_btn.clone();
        let account_index_confirm_btn = account_index_confirm_btn.clone();
        let phase_state = phase_state.clone();
        let locked_box = locked_box.clone();
        let locked_title = locked_title.clone();
        let locked_notice = locked_notice.clone();
        let locked_notice_box = locked_notice_box.clone();
        let stolen_box = stolen_box.clone();
        let stolen_phrase = stolen_phrase.clone();
        let stolen_confirm = stolen_confirm.clone();
        let identity_label = identity_label.clone();
        let switcher_group = switcher_group.clone();
        let switcher_rows = switcher_rows.clone();
        let switcher_wired = switcher_wired.clone();
        // Weak: the window's own buttons hold this closure.
        let window = window.downgrade();
        Rc::new(move |phase: LaunchPhase| {
            if let Some(window) = window.upgrade() {
                crate::window_host::set_root_surface(&window, root_surface_name(&phase));
            }
            paint_switcher(
                &switcher_group,
                &switcher_rows,
                &switcher_wired,
                matches!(phase, LaunchPhase::TransientRetry { .. }),
            );
            let identity = identity_shown(&phase)
                .then(|| crate::account_registry().launch_identity_line())
                .flatten();
            identity_label.set_text(identity.as_deref().unwrap_or(""));
            identity_label.set_visible(identity.is_some());
            // The locked surface owns the whole centre: neither the spinner nor
            // the retry box (and so no retry and no fallthrough) shows with it.
            let locked = match &phase {
                LaunchPhase::AccountLocked { locked_until_secs } => {
                    Some((*locked_until_secs, false))
                }
                LaunchPhase::IdentityStolenEntry { locked_until_secs } => {
                    Some((*locked_until_secs, true))
                }
                _ => None,
            };
            locked_box.set_visible(locked.is_some());
            if let Some((locked_until_secs, entry)) = locked {
                launching_box.set_visible(false);
                retry_box.set_visible(false);
                locked_title.set_text(retry_title_text(&phase));
                locked_notice.set_text(&locked_notice_text(locked_until_secs));
                locked_notice_box.set_visible(!entry);
                stolen_box.set_visible(entry);
                if !entry {
                    // Leaving the step drops what was typed: the kit outranks
                    // the seed. `error-message` is kept on purpose — one arm of
                    // the ceremony puts the successor seed in it as the only way
                    // back in (`StolenOutcome::carries_the_only_seed`).
                    stolen_phrase.set_text("");
                    stolen_confirm.set_text("");
                }
                *phase_state.borrow_mut() = phase;
                return;
            }
            // Each arm sets every property it cares about — set_phase may be
            // called repeatedly (Launching → … → terminal), so a stale property
            // from a prior phase must never leak through.
            retire_btn.set_visible(matches!(phase, LaunchPhase::TransientRetry { .. }));
            // Only the fork arm shows the fork warning; hiding it here keeps
            // every other arm from having to know it exists.
            fork_warning.set_visible(false);
            match &phase {
                LaunchPhase::Launching => {
                    launching_box.set_visible(true);
                    retry_box.set_visible(false);
                    error_label.set_visible(false);
                    identity_warning.set_visible(false);
                    sign_in_refused_notice.set_visible(false);
                    trust_btn.set_visible(false);
                    fallthrough_btn.set_visible(true);
                    account_index_warning.set_visible(false);
                    account_index_reset_btn.set_visible(false);
                    account_index_confirm_btn.set_visible(false);
                    // Reset the recovery entry — the launch-time read re-runs on
                    // the next transient failure (set_recover_boxes re-shows it).
                    recover_btn.set_visible(false);
                }
                LaunchPhase::TransientRetry { error } => {
                    launching_box.set_visible(false);
                    error_label.set_visible(false);
                    identity_warning.set_visible(false);
                    sign_in_refused_notice.set_visible(false);
                    trust_btn.set_visible(false);
                    fallthrough_btn.set_visible(true);
                    account_index_warning.set_visible(false);
                    account_index_reset_btn.set_visible(false);
                    account_index_confirm_btn.set_visible(false);
                    retry_title.set_text(retry_title_text(&phase));
                    retry_title.set_visible(true);
                    transient_error.set_text(
                        &fauna_launch_machine::render_text::transient_error_text(error),
                    );
                    transient_error.set_visible(true);
                    retry_btn.set_visible(true);
                    retry_box.set_visible(true);
                    // `launch-recover-button` visibility is owned by
                    // `set_recover_boxes` (the async box-list read), fired after
                    // this surface paints — leave it as-is here.
                }
                LaunchPhase::NeedsUpdate { error } => {
                    // Non-retry "update required": reuse the failure box but render
                    // the localized message in `error-message` (matching web), drop
                    // the transient label, and hide the Retry button so only
                    // "Use a different nest" remains. version-compatibility.md Dim 4.
                    launching_box.set_visible(false);
                    retry_title.set_text(retry_title_text(&phase));
                    retry_title.set_visible(true);
                    transient_error.set_visible(false);
                    retry_btn.set_visible(false);
                    identity_warning.set_visible(false);
                    sign_in_refused_notice.set_visible(false);
                    trust_btn.set_visible(false);
                    fallthrough_btn.set_visible(true);
                    account_index_warning.set_visible(false);
                    account_index_reset_btn.set_visible(false);
                    account_index_confirm_btn.set_visible(false);
                    // A version-mismatch nest is reachable but outdated — recovery
                    // against it is not the offered action, so hide the entry.
                    recover_btn.set_visible(false);
                    // An empty message never registers as visible (apple's
                    // lesson, mirrored from tui's `LaunchSurface::error_text`):
                    // a blank label is worse than none, and the retry-box
                    // chrome above already carries the surface's title.
                    crate::settings::render_error_label(
                        &error_label,
                        (!error.is_empty()).then_some(error.as_str()),
                    );
                    retry_box.set_visible(true);
                }
                LaunchPhase::SignInRefused { error } => {
                    // The one terminal surface WITH a retry: the admin's restore
                    // happens off this device, and the machine honours
                    // `retry_silent_challenge()` from this state. The sentence
                    // goes in its OWN `launch-sign-in-refused-notice` element.
                    launching_box.set_visible(false);
                    retry_title.set_text(retry_title_text(&phase));
                    retry_title.set_visible(true);
                    transient_error.set_visible(false);
                    error_label.set_visible(false);
                    identity_warning.set_visible(false);
                    trust_btn.set_visible(false);
                    account_index_warning.set_visible(false);
                    account_index_reset_btn.set_visible(false);
                    account_index_confirm_btn.set_visible(false);
                    // Recovering a box is not the offered action against a nest
                    // that refused this identity.
                    recover_btn.set_visible(false);
                    sign_in_refused_notice.set_text(error);
                    sign_in_refused_notice.set_visible(true);
                    retry_btn.set_visible(true);
                    fallthrough_btn.set_visible(true);
                    retry_box.set_visible(true);
                }
                LaunchPhase::IdentityChanged { error } => {
                    // Same non-retry shape as NeedsUpdate, and for a stronger
                    // reason: the pin verdict is a possible-MITM signal, so a Retry
                    // CTA would both be futile and risk re-pinning by habit
                    // (never a retry loop, never a silent re-pin).
                    launching_box.set_visible(false);
                    retry_title.set_text(retry_title_text(&phase));
                    retry_title.set_visible(true);
                    transient_error.set_visible(false);
                    retry_btn.set_visible(false);
                    error_label.set_visible(false);
                    sign_in_refused_notice.set_visible(false);
                    fallthrough_btn.set_visible(true);
                    account_index_warning.set_visible(false);
                    account_index_reset_btn.set_visible(false);
                    account_index_confirm_btn.set_visible(false);
                    // Never offer to recover a box through a nest that just failed
                    // to prove it is that box.
                    recover_btn.set_visible(false);
                    // The warning goes in its OWN `nest-identity-changed-warning`
                    // element (ui.yaml `launch_identity_changed`), not the generic
                    // `error-message`, and the two explicit ways out are the trust
                    // button + the fallthrough.
                    identity_warning.set_text(error);
                    identity_warning.set_visible(true);
                    trust_btn.set_visible(true);
                    retry_box.set_visible(true);
                }
                LaunchPhase::IdentityForked { warning } => {
                    // The hard warning naming both heads and the fallthrough
                    // ONLY: no retry, no trust button, no recover.
                    launching_box.set_visible(false);
                    retry_title.set_text(retry_title_text(&phase));
                    retry_title.set_visible(true);
                    transient_error.set_visible(false);
                    retry_btn.set_visible(false);
                    error_label.set_visible(false);
                    sign_in_refused_notice.set_visible(false);
                    identity_warning.set_visible(false);
                    trust_btn.set_visible(false);
                    account_index_warning.set_visible(false);
                    account_index_reset_btn.set_visible(false);
                    account_index_confirm_btn.set_visible(false);
                    recover_btn.set_visible(false);
                    fork_warning.set_text(warning);
                    fork_warning.set_visible(true);
                    fallthrough_btn.set_visible(true);
                    retry_box.set_visible(true);
                }
                // Painted above; unreachable here.
                LaunchPhase::AccountLocked { .. } | LaunchPhase::IdentityStolenEntry { .. } => {}
                LaunchPhase::AccountIndexUnreadable {
                    refusal,
                    confirming,
                } => {
                    // Never a retry or fallthrough — the nest was never
                    // contacted, so neither CTA means anything here.
                    launching_box.set_visible(false);
                    retry_title.set_text(retry_title_text(&phase));
                    retry_title.set_visible(true);
                    transient_error.set_visible(false);
                    retry_btn.set_visible(false);
                    error_label.set_visible(false);
                    identity_warning.set_visible(false);
                    sign_in_refused_notice.set_visible(false);
                    trust_btn.set_visible(false);
                    fallthrough_btn.set_visible(false);
                    recover_btn.set_visible(false);
                    paint_account_index(
                        &account_index_warning,
                        &account_index_reset_btn,
                        &account_index_confirm_btn,
                        refusal,
                        *confirming,
                    );
                    retry_box.set_visible(true);
                }
            }
            *phase_state.borrow_mut() = phase;
        })
    };

    // Two purely local account-index actions — no machine round trip, exactly
    // like tui's `LaunchAction::StartOver`/`ConfirmStartOver`
    // (`reveal_start_over`/`start_over`): reveal the confirm by re-entering
    // `set_phase` with `confirming: true`, or — once revealed — run the
    // documented floor. Both are guarded on the current phase so a stray
    // click (e.g. a delayed event after the surface changed) is inert.
    {
        let phase_state = phase_state.clone();
        let set_phase = set_phase.clone();
        account_index_reset_btn.connect_clicked(move |_| {
            let refusal = match &*phase_state.borrow() {
                LaunchPhase::AccountIndexUnreadable {
                    refusal,
                    confirming: false,
                } if refusal.start_over_possibility().is_possible() => Some(*refusal),
                _ => None,
            };
            if let Some(refusal) = refusal {
                set_phase(LaunchPhase::AccountIndexUnreadable {
                    refusal,
                    confirming: true,
                });
            }
        });
    }
    {
        let phase_state = phase_state.clone();
        let on_reset = Rc::new(on_reset);
        account_index_confirm_btn.connect_clicked(move |_| {
            let armed = matches!(
                &*phase_state.borrow(),
                LaunchPhase::AccountIndexUnreadable {
                    refusal,
                    confirming: true,
                } if refusal.start_over_possibility().is_possible()
            );
            if armed {
                on_reset();
            }
        });
    }

    // ── set_recover_boxes closure ─────────────────────────────────────
    // Store the launch-time reachable-nest box list + reveal the recovery entry
    // when it's non-empty (the surviving-device path). Called best-effort from
    // the transient-retry handler once the async read resolves.
    let set_recover_boxes: Rc<dyn Fn(Vec<String>)> = {
        let recover_btn = recover_btn.clone();
        let recoverable = recoverable.clone();
        Rc::new(move |boxes: Vec<String>| {
            let answer = recover_answer(&boxes);
            *recoverable.borrow_mut() = boxes;
            crate::possible::paint(&recover_btn, None, answer);
        })
    };

    // ── The locked surface's gestures ────────────────────────────────────
    // A busy ceremony holds the step: the button stays disabled and Back is
    // inert, so a second press cannot mint a second successor.
    let stolen_busy = Rc::new(std::cell::Cell::new(false));
    // The button is painted from the shared draft answer (`ui/README.md`
    // § Offer only what is possible, rule 4's form case): the kit pasted, then
    // the confirm word, and no ceremony already on its way.
    let arm_stolen: Rc<dyn Fn()> = {
        let stolen_btn = stolen_btn.clone();
        let stolen_phrase = stolen_phrase.clone();
        let stolen_confirm = stolen_confirm.clone();
        let stolen_back = stolen_back.clone();
        let stolen_busy = stolen_busy.clone();
        Rc::new(move || {
            let idle = !stolen_busy.get();
            crate::possible::paint(
                &stolen_btn,
                None,
                stolen_answer(&stolen_phrase.text(), &stolen_confirm.text()).and(
                    fauna_core::possibility::Possibility::for_write(
                        fauna_core::possibility::ReadState::Resolved,
                        idle,
                    ),
                ),
            );
            stolen_back.set_sensitive(idle);
        })
    };
    arm_stolen();
    {
        let arm_stolen = arm_stolen.clone();
        stolen_confirm.connect_changed(move |_| arm_stolen());
    }
    {
        let arm_stolen = arm_stolen.clone();
        stolen_phrase.connect_changed(move |_| arm_stolen());
    }
    {
        let phase_state = phase_state.clone();
        let set_phase = set_phase.clone();
        let error_label = error_label.clone();
        locked_stolen_btn.connect_clicked(move |_| {
            let shown = match &*phase_state.borrow() {
                LaunchPhase::AccountLocked { locked_until_secs } => Some(*locked_until_secs),
                _ => None,
            };
            if let Some(locked_until_secs) = shown {
                error_label.set_visible(false);
                set_phase(LaunchPhase::IdentityStolenEntry { locked_until_secs });
            }
        });
    }
    let LockedHooks { on_stolen, on_back } = locked;
    {
        let phase_state = phase_state.clone();
        let stolen_busy = stolen_busy.clone();
        let stolen_phrase = stolen_phrase.clone();
        let stolen_confirm = stolen_confirm.clone();
        let error_label = error_label.clone();
        let arm_stolen = arm_stolen.clone();
        stolen_btn.connect_clicked(move |_| {
            // Re-checked here and not only in the render: an agent driving the
            // id directly reaches this with the button disabled.
            if !matches!(
                &*phase_state.borrow(),
                LaunchPhase::IdentityStolenEntry { .. }
            ) || stolen_busy.get()
            {
                return;
            }
            // The shared draft answer the button is painted from, asked again.
            let draft = stolen_answer(&stolen_phrase.text(), &stolen_confirm.text());
            if crate::possible::refused_at_press(&draft, &error_label) {
                return;
            }
            crate::settings::render_error_label(&error_label, None);
            stolen_busy.set(true);
            arm_stolen();
            on_stolen(stolen_phrase.text().to_string());
        });
    }
    {
        let phase_state = phase_state.clone();
        let set_phase = set_phase.clone();
        let stolen_busy = stolen_busy.clone();
        stolen_back.connect_clicked(move |_| {
            let shown = match &*phase_state.borrow() {
                LaunchPhase::IdentityStolenEntry { locked_until_secs } => Some(*locked_until_secs),
                _ => None,
            };
            let Some(locked_until_secs) = shown else {
                return;
            };
            if stolen_busy.get() {
                return;
            }
            set_phase(LaunchPhase::AccountLocked { locked_until_secs });
            on_back();
        });
    }
    let settle_stolen: Rc<dyn Fn(Option<String>)> = {
        let stolen_busy = stolen_busy.clone();
        let error_label = error_label.clone();
        let stolen_phrase = stolen_phrase.clone();
        let stolen_confirm = stolen_confirm.clone();
        Rc::new(move |message: Option<String>| {
            stolen_busy.set(false);
            if message.is_none() {
                // Landed: both secrets die here — the pasted kit outranks the
                // seed, and the successor seed is in the registry.
                stolen_phrase.set_text("");
                stolen_confirm.set_text("");
            }
            crate::settings::render_error_label(&error_label, message.as_deref());
            arm_stolen();
        })
    };

    // A switch from `account-switcher-list` the registry refuses is said here,
    // on this surface's `error-message`, and the surface stays.
    crate::settings::account::set_launch_error_label(&error_label);

    LaunchView {
        window,
        set_phase,
        set_recover_boxes,
        error_label,
        phase: phase_state,
        settle_stolen,
        first_setup: RefCell::new(None),
    }
}

/// One `account-switcher-item` of the launch surface's switcher: the actor id,
/// the display label, and whether it is the active (unreachable) account.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LaunchSwitcherRow {
    actor_id: String,
    label: String,
    is_active: bool,
}

/// The switcher rows `launch_retry` paints, in registry order, from the
/// registry's `(actor_id, handle)` pairs and its active account — empty unless
/// the device holds more than one account (`onboarding.md` § Wizard exit
/// handling → *The finished wizard holds*). The active row is the registry's
/// active pointer, as on tui: the launch that failed is that account's.
fn launch_switcher_rows<'a>(
    accounts: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    active: Option<&str>,
) -> Vec<LaunchSwitcherRow> {
    let rows: Vec<LaunchSwitcherRow> = accounts
        .into_iter()
        .map(|(actor_id, handle)| LaunchSwitcherRow {
            actor_id: actor_id.to_string(),
            label: fauna_core::format::account_display_label(handle, actor_id),
            is_active: active.is_some_and(|a| a.eq_ignore_ascii_case(actor_id)),
        })
        .collect();
    if rows.len() < 2 { Vec::new() } else { rows }
}

/// Repaint the switcher group: shown with fresh rows from the registry when
/// `shown` and more than one account is held, else hidden and emptied. Every
/// non-active row switches through the Settings switcher's own Stage-2 gate
/// (`settings::account::request_switch_account` — the in-app re-auth prompt for
/// a flagged target, then the app's switch seam, which re-runs the launch as
/// that account). The deferred wizard work stays with its own account: it rides
/// that account's held launch, which a switch tears down with the windows.
fn paint_switcher(
    group: &adw::PreferencesGroup,
    rows: &Rc<RefCell<Vec<adw::ActionRow>>>,
    wired: &std::cell::Cell<bool>,
    shown: bool,
) {
    for row in rows.borrow_mut().drain(..) {
        group.remove(&row);
    }
    let fresh = if shown {
        let registry = crate::account_registry();
        let entries = registry.list();
        let active = registry.active();
        launch_switcher_rows(
            entries
                .iter()
                .map(|e| (e.actor_id.as_str(), e.handle.as_deref())),
            active.as_deref(),
        )
    } else {
        Vec::new()
    };
    group.set_visible(!fresh.is_empty());
    for entry in fresh {
        let row = adw::ActionRow::builder()
            .title(&entry.label)
            .activatable(!entry.is_active)
            .build();
        set_test_id(&row, ids::ACCOUNT_SWITCHER_ITEM);
        if !entry.is_active {
            // The row's own `activated` (real users, the agent's `activate()`
            // fallback) and the group listbox's `row-activated` (the agent's
            // path for an AdwActionRow) both land here; the prompt guard and
            // the switch handler's re-entrancy guard dedupe the double fire,
            // exactly as on the Settings switcher.
            let actor = entry.actor_id.clone();
            row.connect_activated(move |r| {
                crate::settings::account::request_switch_account(actor.clone(), r.upcast_ref());
            });
        }
        group.add(&row);
        rows.borrow_mut().push(row);
    }
    wire_switcher_listbox(rows, wired);
}

/// Wire the group's internal listbox `row-activated` once (the rows' parent
/// exists only after the first row is added): it forwards to the row's own
/// `activated`, so both actuation paths run the one handler above.
fn wire_switcher_listbox(rows: &Rc<RefCell<Vec<adw::ActionRow>>>, wired: &std::cell::Cell<bool>) {
    if wired.get() {
        return;
    }
    let Some(listbox) = rows
        .borrow()
        .first()
        .and_then(|r| r.parent())
        .and_downcast::<gtk::ListBox>()
    else {
        return;
    };
    wired.set(true);
    let rows = rows.clone();
    listbox.connect_row_activated(move |_lb, row| {
        let target = rows
            .borrow()
            .iter()
            .find(|r| r.upcast_ref::<gtk::ListBoxRow>() == row)
            .filter(|r| r.is_activatable())
            .cloned();
        if let Some(r) = target {
            r.emit_by_name::<()>("activated", &[]);
        }
    });
}

/// `launch-account-locked-notice`: the shared lock sentence, the unlock time
/// through the shared `format_unix_local`, and the REQUIRED sentence that a lock
/// the owner did not set means somebody holds the secret key (`devices.md` § The
/// two panic buttons, point 5). The same three strings, in the same order, as
/// tui's `locked::notice_text`.
fn locked_notice_text(locked_until_secs: u64) -> String {
    let time =
        fauna_core::format::format_unix_local(i64::try_from(locked_until_secs).unwrap_or(i64::MAX));
    format!(
        "{} {} {}",
        i18n::onboarding::launch::ACCOUNT_LOCKED,
        i18n::onboarding::launch::account_locked_until(&time),
        i18n::onboarding::launch::ACCOUNT_LOCKED_NOT_YOURS
    )
}

/// `identity-stolen-button`'s draft answer on the signed-out door: the shared
/// predicate over the kit and the confirm word as typed (kit first).
fn stolen_answer(phrase: &str, confirm: &str) -> fauna_core::possibility::Possibility {
    fauna_client_recovery::ceremony::stolen_entry_possibility(phrase, confirm)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `launch_retry`'s switcher (`onboarding.md` § Wizard exit handling → *The
    /// finished wizard holds*): nothing with one account; with more, one row per
    /// account in registry order, the active (unreachable) one marked.
    #[test]
    fn the_launch_switcher_paints_only_with_more_than_one_account() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        assert!(launch_switcher_rows([(a.as_str(), Some("alice"))], Some(&a)).is_empty());
        assert!(launch_switcher_rows(std::iter::empty(), None).is_empty());
        let rows = launch_switcher_rows(
            [(a.as_str(), Some("alice")), (b.as_str(), None)],
            Some(&b.to_uppercase()),
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].actor_id, a);
        assert_eq!(rows[0].label, "alice");
        assert!(!rows[0].is_active);
        assert_eq!(rows[1].actor_id, b);
        assert!(rows[1].is_active);
        assert_eq!(
            rows[1].label,
            fauna_core::format::account_display_label(None, &b)
        );
    }

    /// Pins each arm's retry-box title (2026-08-05 copy audit — NeedsUpdate and
    /// IdentityChanged re-label rather than reuse RETRY_TITLE, since both mean
    /// the nest WAS reached).
    /// The account-index reset buttons paint from the shared start-over answer:
    /// absent on a newer build's index (neither shows), possible on a malformed
    /// one (the reveal, then the confirm).
    #[test]
    fn the_account_index_reset_paints_from_the_start_over_answer() {
        use fauna_launch_machine::AccountIndexRefusal;
        crate::testid::run_on_gtk_thread(|| {
            let warning = Label::new(None);
            let reset = Button::new();
            let confirm = Button::new();
            let newer = AccountIndexRefusal::NewerBuild {
                index_v: 9,
                index_min: 9,
                bin_v: 1,
            };
            paint_account_index(&warning, &reset, &confirm, &newer, false);
            assert!(warning.is_visible());
            assert!(!reset.is_visible() && !confirm.is_visible(), "absent");

            paint_account_index(
                &warning,
                &reset,
                &confirm,
                &AccountIndexRefusal::Malformed,
                false,
            );
            assert!(reset.is_visible() && reset.is_sensitive());
            assert!(!confirm.is_visible());

            paint_account_index(
                &warning,
                &reset,
                &confirm,
                &AccountIndexRefusal::Malformed,
                true,
            );
            assert!(!reset.is_visible());
            assert!(confirm.is_visible() && confirm.is_sensitive());
        });
    }

    /// The recover entry paints from `launch_recover_possibility` over the
    /// custodied boxes the read found: absent with none, possible with one.
    #[test]
    fn the_recover_entry_paints_from_the_custodied_boxes_answer() {
        crate::testid::run_on_gtk_thread(|| {
            let recover = Button::new();
            crate::possible::paint(&recover, None, recover_answer(&[]));
            assert!(!recover.is_visible(), "no custodied box, no entry");
            crate::possible::paint(&recover, None, recover_answer(&["box".to_string()]));
            assert!(recover.is_visible() && recover.is_sensitive());
        });
    }

    #[test]
    fn the_identity_label_rides_only_the_progress_and_retry_phases() {
        assert!(identity_shown(&LaunchPhase::Launching));
        assert!(identity_shown(&LaunchPhase::TransientRetry {
            error: "timed out".into()
        }));
        assert!(!identity_shown(&LaunchPhase::NeedsUpdate {
            error: "outdated".into()
        }));
        assert!(!identity_shown(&LaunchPhase::SignInRefused {
            error: "refused".into()
        }));
    }

    #[test]
    fn retry_title_text_matches_the_reached_or_not_distinction() {
        assert_eq!(
            retry_title_text(&LaunchPhase::TransientRetry {
                error: "x".to_string()
            }),
            i18n::launch::RETRY_TITLE
        );
        assert_eq!(
            retry_title_text(&LaunchPhase::NeedsUpdate {
                error: "x".to_string()
            }),
            i18n::launch::NEEDS_UPDATE_TITLE
        );
        assert_eq!(
            retry_title_text(&LaunchPhase::SignInRefused {
                error: "x".to_string()
            }),
            i18n::onboarding::launch::SIGN_IN_REFUSED_TITLE
        );
        assert_eq!(
            retry_title_text(&LaunchPhase::IdentityChanged {
                error: "x".to_string()
            }),
            i18n::launch::IDENTITY_CHANGED_TITLE
        );
        assert_eq!(
            retry_title_text(&LaunchPhase::IdentityForked {
                warning: "x".to_string()
            }),
            i18n::launch::IDENTITY_CHANGED_TITLE,
            "the fork variant is the same page, same title"
        );
    }

    /// The two account-index verdicts title distinctly — the
    /// version case says "update needed", the malformed case says the saved
    /// accounts can't be read; neither reuses `RETRY_TITLE` since the nest
    /// was never contacted.
    #[test]
    fn account_index_unreadable_titles_by_verdict() {
        use fauna_launch_machine::AccountIndexRefusal;
        assert_eq!(
            retry_title_text(&LaunchPhase::AccountIndexUnreadable {
                refusal: AccountIndexRefusal::NewerBuild {
                    index_v: 2,
                    index_min: 2,
                    bin_v: 1,
                },
                confirming: false,
            }),
            i18n::onboarding::launch::INDEX_NEWER_BUILD_TITLE
        );
        assert_eq!(
            retry_title_text(&LaunchPhase::AccountIndexUnreadable {
                refusal: AccountIndexRefusal::Malformed,
                confirming: true,
            }),
            i18n::onboarding::launch::INDEX_MALFORMED_TITLE
        );
    }
}
