//! The explain component on linux (`docs/goal/ui/README.md` § Placement, cost
//! and explanation, rule 8; ui.yaml `components.explain`): rung 4 of the
//! explanation ladder, one shared component on all 7 apps. tui leads
//! (`App::open_explain` / `App::close_explain`, `apps/fauna-tui/src/app.rs`);
//! macos and ios share FaunaKit's `.faunaExplained`, web `Explained.svelte`.
//!
//! [`explained`] is the one way a linux page puts an element behind it: it
//! returns a horizontal box holding the page's element and, beside it, an (i)
//! button `<element-id>-explain` (ui.yaml `id_generation_patterns.
//! explain_controls`). A press, or the button's keyboard activation (Enter /
//! Space on the focused control) — never hover — pops a `gtk::Popover` holding
//! `explain-text` and `explain-close`, the focus moved to `explain-close`; Esc
//! or `explain-close` pops it down and hands the focus back to the explained
//! element (to the control when the element cannot take it). The explanation
//! is also the element's accessible description (AT-SPI `Description`, read by
//! a screen reader with no extra gesture) and its `description` test attr, the
//! read tui's registry answers. The popover starts closed, so a page built
//! again on arrival starts with its explanations closed.
//!
//! No page explains anything yet: each page's explanations move behind it in
//! its page's placement pass.

use gtk::prelude::*;

use crate::i18n::strings;
use crate::testid::{set_test_attr_text, set_test_id};

/// The test attr the explanation rides on the explained element — the name
/// tui's registry answers (`fauna_tui::element::DESCRIPTION_ATTR`).
pub(crate) const DESCRIPTION_ATTR: &str = "description";

/// The explain control's id for one explained element: `<element-id>-explain`.
pub(crate) fn explain_control_id(element_id: &str) -> String {
    format!("{element_id}-explain")
}

/// Put `element` (carrying test id `element_id`, already set) behind the
/// explain component with `explanation`, and return the box to place in the
/// page where `element` would have gone.
pub(crate) fn explained(
    element: &impl IsA<gtk::Widget>,
    element_id: &str,
    explanation: &str,
) -> gtk::Box {
    let element: gtk::Widget = element.clone().upcast();
    // After `set_test_id`, whose test-build stamp writes the id into the same
    // property: the explanation is the description a screen reader reads.
    element.update_property(&[gtk::accessible::Property::Description(explanation)]);
    set_test_attr_text(&element, DESCRIPTION_ATTR, explanation);

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    row.append(&element);

    let control = gtk::Button::from_icon_name("help-about-symbolic");
    control.add_css_class("flat");
    control.add_css_class("circular");
    control.set_valign(gtk::Align::Center);
    set_test_id(&control, &explain_control_id(element_id));
    control.update_property(&[gtk::accessible::Property::Label(strings::common::EXPLAIN)]);
    row.append(&control);

    let text = gtk::Label::new(Some(explanation));
    text.set_wrap(true);
    text.set_max_width_chars(40);
    text.set_xalign(0.0);
    text.set_selectable(true);
    set_test_id(&text, fauna_ui_ids::EXPLAIN_TEXT);

    let close = gtk::Button::with_label(strings::common::CLOSE);
    close.set_halign(gtk::Align::Start);
    set_test_id(&close, fauna_ui_ids::EXPLAIN_CLOSE);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    body.set_margin_top(6);
    body.set_margin_bottom(6);
    body.set_margin_start(6);
    body.set_margin_end(6);
    body.append(&text);
    body.append(&close);

    let popover = gtk::Popover::new();
    popover.set_child(Some(&body));
    popover.set_parent(&control);
    popover.update_property(&[gtk::accessible::Property::Label(strings::common::EXPLAIN)]);
    // Esc closes it. GtkPopover binds Escape itself; bound here too so the
    // close is this component's own contract, the same as every modal's
    // (`modal_escape::close_on_escape`).
    let escape = gtk::ShortcutController::new();
    {
        let pop = popover.downgrade();
        escape.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("Escape"),
            Some(gtk::CallbackAction::new(move |_, _| {
                if let Some(pop) = pop.upgrade() {
                    pop.popdown();
                }
                gtk::glib::Propagation::Stop
            })),
        ));
    }
    popover.add_controller(escape);

    // A press or keyboard activation toggles it; never hover.
    {
        let pop = popover.downgrade();
        control.connect_clicked(move |_| {
            let Some(pop) = pop.upgrade() else { return };
            if pop.is_visible() {
                pop.popdown();
            } else {
                pop.popup();
            }
        });
    }
    // Open: the focus goes to `explain-close`, so Esc and Tab act inside it.
    {
        let close = close.downgrade();
        popover.connect_show(move |_| {
            if let Some(close) = close.upgrade() {
                close.grab_focus();
            }
        });
    }
    {
        let pop = popover.downgrade();
        close.connect_clicked(move |_| {
            if let Some(pop) = pop.upgrade() {
                pop.popdown();
            }
        });
    }
    // Closed by any path: the focus is handed back to the explained element.
    // On the next idle, because GtkPopover's own hide restores the focus to
    // the widget that held it before the popup (the control) after `closed`
    // has run, which would undo a grab made here.
    {
        let element = element.downgrade();
        let control_w = control.downgrade();
        popover.connect_closed(move |_| {
            let element = element.clone();
            let control_w = control_w.clone();
            gtk::glib::idle_add_local_once(move || {
                let back = element.upgrade().is_some_and(|e| e.grab_focus());
                if !back && let Some(c) = control_w.upgrade() {
                    c.grab_focus();
                }
            });
        });
    }
    // The popover is parented to the control by hand, so it is unparented
    // with it (GTK warns on a widget finalized with a child still attached).
    {
        let pop = popover.downgrade();
        control.connect_destroy(move |_| {
            if let Some(pop) = pop.upgrade() {
                pop.unparent();
            }
        });
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::find::find_in;
    use crate::testid::{run_on_gtk_thread, test_attr_text};
    use std::time::{Duration, Instant};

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

    struct Mounted {
        window: gtk::Window,
        element: gtk::Button,
        control: gtk::Button,
    }

    fn mount() -> Mounted {
        let element = gtk::Button::with_label("Pause sync");
        // A fixture's name, not a ui.yaml id: `set_widget_name` is the carrier
        // `find_in` reads, and it keeps the registry lint's app scan off it.
        element.set_widget_name("row-7251-element");
        let row = explained(
            &element,
            "row-7251-element",
            "Sync stops until you resume it.",
        );
        let window = gtk::Window::new();
        window.set_child(Some(&row));
        window.present();
        assert!(
            pump_until(|| window.is_mapped()),
            "the test window never mapped"
        );
        let root: gtk::Widget = window.clone().upcast();
        let control = find_in(&root, "row-7251-element-explain")
            .expect("the control `<element-id>-explain` sits beside the element")
            .downcast::<gtk::Button>()
            .expect("the control is a button");
        Mounted {
            window,
            element,
            control,
        }
    }

    fn popover_of(control: &gtk::Button) -> gtk::Popover {
        let mut child = control.first_child();
        while let Some(w) = child {
            if let Ok(p) = w.clone().downcast::<gtk::Popover>() {
                return p;
            }
            child = w.next_sibling();
        }
        panic!("the control carries the explain popover");
    }

    /// The explanation is the element's description, its `description` attr
    /// tui answers, and the control is `<element-id>-explain`; it starts closed.
    #[test]
    fn the_explanation_is_the_elements_description_and_starts_closed() {
        run_on_gtk_thread(|| {
            let m = mount();
            assert_eq!(
                test_attr_text(&m.element, DESCRIPTION_ATTR).as_deref(),
                Some("Sync stops until you resume it.")
            );
            assert_eq!(explain_control_id("x"), "x-explain");
            assert!(!popover_of(&m.control).is_visible(), "closed on arrival");
            m.window.destroy();
        });
    }

    /// A press opens it, showing `explain-text` and `explain-close` with the
    /// focus on the close; `explain-close` closes it and hands the focus back
    /// to the explained element.
    #[test]
    fn a_press_opens_it_and_explain_close_returns_the_focus() {
        run_on_gtk_thread(|| {
            let m = mount();
            let pop = popover_of(&m.control);
            m.control.emit_clicked();
            assert!(pump_until(|| pop.is_mapped()), "a press pops it up");
            let root: gtk::Widget = m.window.clone().upcast();
            let text = find_in(&root, fauna_ui_ids::EXPLAIN_TEXT)
                .expect("explain-text is painted while open")
                .downcast::<gtk::Label>()
                .unwrap();
            assert_eq!(text.text(), "Sync stops until you resume it.");
            assert!(text.is_selectable(), "read-only text is selectable");
            let close = find_in(&root, fauna_ui_ids::EXPLAIN_CLOSE)
                .expect("explain-close is painted while open")
                .downcast::<gtk::Button>()
                .unwrap();
            assert!(
                pump_until(|| close.has_focus()),
                "the focus moves to explain-close"
            );
            close.emit_clicked();
            assert!(pump_until(|| !pop.is_visible()), "explain-close closes it");
            assert!(
                pump_until(|| m.element.has_focus()),
                "the focus is handed back to the explained element"
            );
            m.window.destroy();
        });
    }

    /// The control's keyboard activation (Enter / Space on the focused
    /// button) opens it, and Esc — the popover's own Escape shortcut — closes
    /// it with the focus back on the element.
    #[test]
    fn keyboard_activation_opens_it_and_escape_closes_it() {
        run_on_gtk_thread(|| {
            let m = mount();
            let pop = popover_of(&m.control);
            m.control.grab_focus();
            assert!(
                m.control.activate(),
                "the control takes keyboard activation"
            );
            assert!(
                pump_until(|| pop.is_mapped()),
                "keyboard activation pops it up"
            );
            let escape = pop
                .observe_controllers()
                .into_iter()
                .filter_map(|c| c.ok()?.downcast::<gtk::ShortcutController>().ok())
                .flat_map(|sc| {
                    let list = sc.upcast::<gtk::gio::ListModel>();
                    (0..list.n_items())
                        .filter_map(|i| list.item(i)?.downcast::<gtk::Shortcut>().ok())
                        .collect::<Vec<_>>()
                })
                .find(|s| s.trigger().is_some_and(|t| t.to_str().as_str() == "Escape"))
                .expect("the popover binds Escape");
            let action = escape.action().expect("the Escape shortcut has an action");
            action.activate(gtk::ShortcutActionFlags::empty(), &pop, None);
            assert!(pump_until(|| !pop.is_visible()), "Esc closes it");
            assert!(
                pump_until(|| m.element.has_focus()),
                "the focus is handed back to the explained element"
            );
            m.window.destroy();
        });
    }
}
