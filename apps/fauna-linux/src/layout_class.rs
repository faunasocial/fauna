//! The linux shell's ONE observer of its window's width, and what the shell
//! paints for each layout class (`docs/goal/ui/README.md` § Navigation model).
//!
//! The class is decided once, in shared Rust: [`LayoutClass::from_scaled_width`]
//! over the window's width in GTK px and the person's text scale. No page and
//! no widget here carries a breakpoint of its own — every number is
//! `fauna_core::presentation::layout`'s. This module only says what the shell
//! does with the answer:
//!
//! - `expanded` / `large`: the labelled sidebar, as before;
//! - `medium`: the main nav as a narrow icon rail (labels on hover), the
//!   Settings and Admin rails keeping their labels;
//! - `compact`: no main sidebar — a bottom bar Conversations / Feed / Contacts
//!   / More, the More hub as a page, every `adw::NavigationSplitView` collapsed
//!   to a push stack, and a shell's rail painted over the page as its root —
//!   the Settings rail carrying the gated `admin-tab` / `family-tab` the
//!   hidden sidebar would otherwise hold.
//!
//! The connection and sync-agent indicators sit in the sidebar only where the
//! sidebar carries labels; at `medium` and `compact` they move to the top of
//! the page column, so they stay on every authenticated page at every class.

use fauna_core::presentation::{LayoutClass, PaneShape, layout};
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

thread_local! {
    /// The class the most recently allocated window decided. Read by the
    /// presentation seam ([`crate::presentation`]) and the state protocol.
    static CURRENT: Cell<LayoutClass> = const { Cell::new(LayoutClass::Medium) };
}

/// The layout class the app last decided (`medium` before any window has been
/// allocated — the ordinary desktop window).
pub(crate) fn current() -> LayoutClass {
    CURRENT.with(Cell::get)
}

/// The person's text scale, where 1.0 is GTK's default text size: GTK carries
/// it as the Xft DPI over the 96 DPI default (GNOME's text-scaling-factor lands
/// there). An unset or unreadable DPI is the default scale.
pub(crate) fn text_scale() -> f64 {
    let dpi = gtk::Settings::default().map_or(-1, |s| s.gtk_xft_dpi());
    if dpi <= 0 {
        1.0
    } else {
        f64::from(dpi) / (96.0 * 1024.0)
    }
}

/// The class of a window `width` GTK px wide, at the current text scale.
pub(crate) fn class_of_width(width: i32) -> LayoutClass {
    LayoutClass::from_scaled_width(f64::from(width), text_scale())
}

/// The window's floor in GTK px: the shared 320 × 480 scaled units, times the
/// text scale (a larger text size asks for a larger floor, never a clipped one).
pub(crate) fn floor_px() -> (i32, i32) {
    let scale = text_scale();
    (
        (layout::FLOOR_WIDTH_UNITS * scale).round() as i32,
        (layout::FLOOR_HEIGHT_UNITS * scale).round() as i32,
    )
}

/// The narrowest window of `class`, in GTK px at the current text scale — the
/// walk's and the resize command's sample sizes (the floor for `compact`).
pub(crate) fn narrowest_px(class: LayoutClass) -> i32 {
    let units = match class {
        LayoutClass::Compact => layout::FLOOR_WIDTH_UNITS,
        LayoutClass::Medium => layout::MEDIUM_MIN_UNITS,
        LayoutClass::Expanded => layout::EXPANDED_MIN_UNITS,
        LayoutClass::Large => layout::LARGE_MIN_UNITS,
    };
    (units * text_scale()).ceil() as i32
}

/// Size `window` so its content is the narrowest width of `class` — what the
/// agent's `set_window_size` and the walk ask for. The window's own frame (the
/// client-side decoration's margin) is added to the width, since the class is
/// decided from the content's width; the height is left as it is, never under
/// the floor.
pub(crate) fn size_window_to_class(window: &impl IsA<gtk::Window>, class: LayoutClass) {
    let window = window.upcast_ref::<gtk::Window>();
    if window.is_maximized() {
        window.unmaximize();
    }
    let frame = match window.child() {
        Some(content) => {
            let outer = window.measure(gtk::Orientation::Horizontal, -1).0;
            let inner = content.measure(gtk::Orientation::Horizontal, -1).0;
            (outer - inner).max(0)
        }
        None => 0,
    };
    let height = window
        .height()
        .max(window.default_height())
        .max(floor_px().1);
    window.set_default_size(narrowest_px(class) + frame, height);
}

// ---------------------------------------------------------------------------
// The observer: a bin that reports its allocated width
// ---------------------------------------------------------------------------

mod imp {
    use super::*;

    /// What the observer calls with each new allocated width.
    pub(super) type OnWidth = Rc<dyn Fn(i32)>;

    #[derive(Default)]
    pub struct WidthWatch {
        pub(super) on_width: RefCell<Option<OnWidth>>,
        pub(super) last: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for WidthWatch {
        const NAME: &'static str = "FaunaWidthWatch";
        type Type = super::WidthWatch;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for WidthWatch {
        fn constructed(&self) {
            self.parent_constructed();
            // What a shape asks for past the window is clipped, never painted
            // over the window's edge (the walk's sweep 5 reds on it).
            self.obj().set_overflow(gtk::Overflow::Hidden);
        }

        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for WidthWatch {
        /// The floor is the minimum, whatever the child's shape asks for: a GTK
        /// window never shrinks below its content's minimum, so passing the
        /// child's up would hold the window at the current shape's width and a
        /// narrower class could never be reached. The natural size is the
        /// child's.
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(child) = self.obj().first_child() else {
                return (0, 0, -1, -1);
            };
            let (_, natural, _, _) = child.measure(orientation, -1.max(for_size));
            let (floor_width, floor_height) = super::floor_px();
            let floor = match orientation {
                gtk::Orientation::Horizontal => floor_width,
                _ => floor_height,
            };
            (floor, natural.max(floor), -1, -1)
        }

        /// The child gets the allocation, or its own minimum where the shape
        /// asks for more (clipped) — the class re-decided from this width then
        /// picks the shape that fits.
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.obj().first_child() {
                let (min_w, _, _, _) = child.measure(gtk::Orientation::Horizontal, -1);
                let child_width = width.max(min_w);
                let (min_h, _, _, _) = child.measure(gtk::Orientation::Vertical, child_width);
                child.allocate(child_width, height.max(min_h), baseline, None);
            }
            if self.last.replace(width) == width {
                return;
            }
            // Never re-shape the tree inside its own allocation: the class's
            // changes (a collapse, a hidden column) land on the next idle.
            if let Some(on_width) = self.on_width.borrow().clone() {
                glib::idle_add_local_once(move || on_width(width));
            }
        }
    }
}

glib::wrapper! {
    /// The window's one width observer (`ui/README.md` § Navigation model:
    /// "each platform family has ONE observer of its window's width").
    pub struct WidthWatch(ObjectSubclass<imp::WidthWatch>)
        @extends gtk::Widget;
}

impl WidthWatch {
    /// Wrap `child`, calling `on_class` with every change of the class the
    /// allocated width decides (and once, with the first allocation's).
    ///
    /// Its minimum is the window's floor whatever the child's shape asks for
    /// (see `measure`), so the window can be dragged down to the floor and the
    /// class — re-decided from the new width — picks the shape that fits (the
    /// walk's sweep 5 checks that every class's shape fits its narrowest
    /// window).
    pub(crate) fn wrap(
        child: &impl IsA<gtk::Widget>,
        on_class: impl Fn(LayoutClass) + 'static,
    ) -> Self {
        let watch: Self = glib::Object::new();
        child.set_parent(&watch);
        let decided: Cell<Option<LayoutClass>> = Cell::new(None);
        *watch.imp().on_width.borrow_mut() = Some(Rc::new(move |width| {
            let class = class_of_width(width);
            CURRENT.with(|c| c.set(class));
            if decided.replace(Some(class)) != Some(class) {
                on_class(class);
            }
        }));
        watch
    }
}

// ---------------------------------------------------------------------------
// The shell's shape per class
// ---------------------------------------------------------------------------

/// The stack pages the compact bar carries, in the reference order
/// (Conversations / Feed / Contacts / More).
pub(crate) const BAR_PAGES: [&str; 3] = ["conversations", "feed", "contacts"];

/// The More hub's stack page name.
pub(crate) const MORE_PAGE: &str = "more";

/// The two shells whose rail takes the sidebar slot.
fn is_shell(page: &str) -> bool {
    matches!(page, "settings" | "admin")
}

/// Whether a page is a More destination in compact: neither on the bar nor
/// the hub itself.
pub(crate) fn is_more_destination(page: &str) -> bool {
    page != MORE_PAGE && !BAR_PAGES.contains(&page)
}

/// The width the main nav takes as a rail at `medium`, in GTK px.
const RAIL_WIDTH: f64 = 64.0;

/// Everything the class re-shapes, handed over by `build_main_window`.
pub(crate) struct Shell {
    pub split: adw::OverlaySplitView,
    pub sidebar_column: gtk::Box,
    pub main_nav: gtk::Widget,
    pub sidebar_scroll: gtk::ScrolledWindow,
    pub sidebar_list: gtk::ListBox,
    /// The connection and sync-agent indicators, in order.
    pub status: Vec<gtk::Widget>,
    /// Where the indicators sit when the sidebar carries no labels.
    pub page_status_slot: gtk::Box,
    pub bar: gtk::Box,
    pub toggle: gtk::ToggleButton,
    pub more_back: gtk::Button,
    pub stack: gtk::Stack,
    /// The gated `admin-tab` / `family-tab` on the Settings rail, shown only
    /// in compact, where the main sidebar holding them is hidden
    /// (`views::sidebar::build_compact_gated_entries`).
    pub compact_gated: gtk::Widget,
    pub class: Cell<LayoutClass>,
}

impl Shell {
    /// Re-shape the shell for `class`.
    pub(crate) fn apply(&self, class: LayoutClass) {
        self.class.set(class);
        let compact = class == LayoutClass::Compact;
        let rail = class == LayoutClass::Medium;

        // The indicators: in the sidebar only where it carries labels.
        let in_sidebar = !(compact || rail);
        let target: &gtk::Box = if in_sidebar {
            &self.sidebar_column
        } else {
            &self.page_status_slot
        };
        if self
            .status
            .iter()
            .any(|w| w.parent().as_ref() != Some(target.upcast_ref()))
        {
            for w in &self.status {
                if let Some(parent) = w.parent().and_downcast::<gtk::Box>() {
                    parent.remove(w);
                }
            }
            // Above the rail stack in the sidebar, in their order.
            for w in self.status.iter().rev() {
                target.prepend(w);
            }
        }
        self.page_status_slot.set_visible(!in_sidebar);

        crate::views::sidebar::set_rail(&self.sidebar_list, rail);
        self.main_nav.set_visible(!compact);
        self.compact_gated.set_visible(compact);
        self.bar.set_visible(compact);
        self.split.set_collapsed(compact);

        // Every list/detail page collapses to a push stack in compact, from
        // this one class — never a per-page breakpoint.
        collapse_splits(self.stack.upcast_ref(), compact);
        arrange_regions(class);
        self.page_changed();
    }

    /// Re-shape what depends on the page as well as the class: the sidebar's
    /// width (a rail only while the main nav shows), whether the collapsed
    /// sidebar is open (a shell's rail is the compact root), the toggle and
    /// More's way back.
    pub(crate) fn page_changed(&self) {
        let class = self.class.get();
        let page = self
            .stack
            .visible_child_name()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let compact = class == LayoutClass::Compact;
        let shell = is_shell(&page);
        let rail = class == LayoutClass::Medium && !shell;
        if rail {
            self.sidebar_scroll.set_width_request(-1);
            self.split.set_min_sidebar_width(RAIL_WIDTH);
            self.split.set_max_sidebar_width(RAIL_WIDTH);
        } else {
            self.sidebar_scroll
                .set_width_request(if compact { -1 } else { 200 });
            self.split.set_min_sidebar_width(180.0);
            self.split.set_max_sidebar_width(280.0);
        }
        if compact {
            // A shell's rail is painted over the page as its root; the rail's
            // own row press hides it (the sub-page is pushed) and the header
            // toggle brings it back. Off a shell nothing is overlaid.
            self.split.set_sidebar_width_fraction(1.0);
            self.split.set_max_sidebar_width(f64::from(i32::MAX));
            self.split.set_show_sidebar(shell);
            self.toggle.set_visible(shell);
            self.toggle.set_active(shell);
        } else {
            self.split.set_sidebar_width_fraction(0.25);
            self.split.set_show_sidebar(true);
            self.toggle.set_visible(true);
            self.toggle.set_active(true);
        }
        self.more_back
            .set_visible(compact && is_more_destination(&page));
        // A page built after the class was decided (a rebuilt profile, a
        // lazily-built detail) takes the class as it is shown.
        if let Some(child) = self.stack.visible_child() {
            collapse_splits(&child, compact);
        }
    }

    /// The compact sub-page was chosen on a shell's rail: show it.
    pub(crate) fn shell_row_chosen(&self) {
        if self.class.get() == LayoutClass::Compact {
            self.split.set_show_sidebar(false);
            self.toggle.set_active(false);
        }
    }
}

/// Collapse (or expand) every list/detail split view under `root`. A split
/// that collapses while it holds a selection shows its detail, with the
/// content page's back to the list (`ui/README.md` § Navigation model: "the
/// selection survives a class change"); one with none shows its list.
fn collapse_splits(root: &gtk::Widget, compact: bool) {
    for split in descendants_of_type::<adw::NavigationSplitView>(root) {
        if split.is_collapsed() != compact {
            split.set_collapsed(compact);
            if compact {
                split.set_show_content(has_selection(&split));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// A three-region page: its third pane pushed by class
// ---------------------------------------------------------------------------

/// The shape of a three-region page at `class` (`docs/goal/ui/README.md`
/// § Navigation model → *Page shape per class*), given whether its third pane
/// (the opened item) is open — shared Rust's [`PaneShape::of`] over three
/// panes, the list (Events: the calendars) and the main area (the grid) its
/// two-pane root: `large` all three side by side; `medium` and `expanded` the
/// list beside the main area, an open third pane pushed over the main area
/// with a back; `compact` one column — the list above the main area, an open
/// third pane pushed over both with a back (macos's `EventSplitView` reads the
/// same shape). Whether the third pane is open is the page's own selection,
/// so the shape survives every class change.
pub(crate) fn region_shape(class: LayoutClass, third_open: bool) -> PaneShape {
    PaneShape::of(class, 3, 2, if third_open { 2 } else { 1 })
}

/// One registered three-region page.
struct Regions {
    regions: glib::WeakRef<gtk::Box>,
    scroll: glib::WeakRef<gtk::ScrolledWindow>,
    list: glib::WeakRef<gtk::Widget>,
    main: glib::WeakRef<gtk::Widget>,
    third: glib::WeakRef<gtk::Widget>,
    back: glib::WeakRef<gtk::Widget>,
    open: Cell<bool>,
}

thread_local! {
    /// Every page body built by [`three_regions`].
    static REGIONS: RefCell<Vec<Rc<Regions>>> = const { RefCell::new(Vec::new()) };
}

/// Lay a page's three regions — `list`, `main` and `third`, the third carrying
/// its own `back` control — out by the shell's class ([`region_shape`]), and
/// return the page body: a vertical scroller (scrolling only where the regions
/// stack) over a box of the regions, a separator between each shown pair. The
/// third pane starts closed; the page opens and closes it from its own
/// selection with [`set_third_open`]. The class is the shell's, applied on
/// every change ([`Shell::apply`]); the page carries no breakpoint of its own.
pub(crate) fn three_regions(
    list: &impl IsA<gtk::Widget>,
    main: &impl IsA<gtk::Widget>,
    third: &impl IsA<gtk::Widget>,
    back: &impl IsA<gtk::Widget>,
) -> gtk::ScrolledWindow {
    let regions = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    regions.append(list);
    regions.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    regions.append(main);
    regions.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    regions.append(third);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .hexpand(true)
        .vexpand(true)
        .child(&regions)
        .build();
    let entry = Rc::new(Regions {
        regions: regions.downgrade(),
        scroll: scroll.downgrade(),
        list: list.upcast_ref::<gtk::Widget>().downgrade(),
        main: main.upcast_ref::<gtk::Widget>().downgrade(),
        third: third.upcast_ref::<gtk::Widget>().downgrade(),
        back: back.upcast_ref::<gtk::Widget>().downgrade(),
        open: Cell::new(false),
    });
    REGIONS.with(|r| {
        let mut r = r.borrow_mut();
        r.retain(|e| e.regions.upgrade().is_some());
        r.push(Rc::clone(&entry));
    });
    arrange(&entry, current());
    scroll
}

/// The registered page whose third pane is `inside` or holds it.
fn regions_holding(inside: &gtk::Widget) -> Option<Rc<Regions>> {
    REGIONS.with(|r| {
        r.borrow()
            .iter()
            .find(|e| {
                e.third
                    .upgrade()
                    .is_some_and(|t| inside == &t || inside.is_ancestor(&t))
            })
            .cloned()
    })
}

/// The page opened (`true`) or closed its third pane — `inside` is the third
/// pane or any widget in it. Re-shapes the page at the current class; an
/// unchanged state changes nothing.
pub(crate) fn set_third_open(inside: &impl IsA<gtk::Widget>, open: bool) {
    if let Some(entry) = regions_holding(inside.upcast_ref())
        && entry.open.replace(open) != open
    {
        arrange(&entry, current());
    }
}

/// Whether the three-region page holding `inside` has its third pane open
/// (the walk's read of the page's record).
#[cfg(test)]
pub(crate) fn third_open(inside: &impl IsA<gtk::Widget>) -> bool {
    regions_holding(inside.upcast_ref()).is_some_and(|e| e.open.get())
}

fn arrange_regions(class: LayoutClass) {
    let live: Vec<Rc<Regions>> = REGIONS.with(|r| {
        let mut r = r.borrow_mut();
        r.retain(|e| e.regions.upgrade().is_some());
        r.clone()
    });
    for entry in live {
        arrange(&entry, class);
    }
}

fn arrange(entry: &Regions, class: LayoutClass) {
    let (Some(regions), Some(scroll), Some(list), Some(main), Some(third), Some(back)) = (
        entry.regions.upgrade(),
        entry.scroll.upgrade(),
        entry.list.upgrade(),
        entry.main.upgrade(),
        entry.third.upgrade(),
        entry.back.upgrade(),
    ) else {
        return;
    };
    let shape = region_shape(class, entry.open.get());
    let (along, across) = if shape.side_by_side {
        (gtk::Orientation::Horizontal, gtk::Orientation::Vertical)
    } else {
        (gtk::Orientation::Vertical, gtk::Orientation::Horizontal)
    };
    regions.set_orientation(along);
    // Side by side the regions fill the page's height themselves; stacked,
    // the page scrolls top to bottom.
    scroll.set_vscrollbar_policy(if shape.side_by_side {
        gtk::PolicyType::Never
    } else {
        gtk::PolicyType::Automatic
    });
    list.set_visible(shape.shown[0]);
    main.set_visible(shape.shown[1]);
    third.set_visible(shape.shown[2]);
    back.set_visible(shape.back);
    // A separator shows only between two shown regions, turned with them.
    let children: Vec<gtk::Widget> = {
        let mut out = Vec::new();
        let mut c = regions.first_child();
        while let Some(w) = c {
            c = w.next_sibling();
            out.push(w);
        }
        out
    };
    let shown = |w: &gtk::Widget| !w.is::<gtk::Separator>() && w.get_visible();
    for (i, c) in children.iter().enumerate() {
        if let Some(sep) = c.downcast_ref::<gtk::Separator>() {
            sep.set_orientation(across);
            sep.set_visible(children[..i].iter().any(shown) && children[i + 1..].iter().any(shown));
        }
    }
}

// ---------------------------------------------------------------------------
// The selection a list/detail page holds
// ---------------------------------------------------------------------------

/// One page's selection, keyed by its split view.
type SelectionSlot = (glib::WeakRef<adw::NavigationSplitView>, Option<String>);

thread_local! {
    /// What each list/detail page last reported as its selection — the one
    /// record the collapse reads, so no page carries a class rule of its own.
    static SELECTIONS: RefCell<Vec<SelectionSlot>> = const { RefCell::new(Vec::new()) };
}

/// The selection `split`'s page last reported (`None`: nothing selected, or
/// the page never reported one).
pub(crate) fn selection_of(split: &adw::NavigationSplitView) -> Option<String> {
    SELECTIONS.with(|s| {
        s.borrow()
            .iter()
            .find(|(w, _)| w.upgrade().as_ref() == Some(split))
            .and_then(|(_, key)| key.clone())
    })
}

/// Whether `split`'s page holds a selection.
pub(crate) fn has_selection(split: &adw::NavigationSplitView) -> bool {
    selection_of(split).is_some()
}

/// A list/detail page reports its selection — a stable key of what its detail
/// shows (a thread id, a bridge id, a snapshot id), or `None` when the detail
/// shows nothing. Called from every render, it acts only on a change: a new
/// selection in a collapsed split pushes the detail; losing it shows the list.
/// An unchanged one leaves the split as the person left it, so a back to the
/// list keeps the selection and is not undone by the next repaint.
pub(crate) fn note_selection(split: &adw::NavigationSplitView, key: Option<&str>) {
    let changed = SELECTIONS.with(|s| {
        let mut s = s.borrow_mut();
        s.retain(|(w, _)| w.upgrade().is_some());
        match s
            .iter_mut()
            .find(|(w, _)| w.upgrade().as_ref() == Some(split))
        {
            Some((_, old)) if old.as_deref() == key => false,
            Some((_, old)) => {
                *old = key.map(str::to_owned);
                true
            }
            None => {
                s.push((split.downgrade(), key.map(str::to_owned)));
                true
            }
        }
    });
    if changed && split.is_collapsed() {
        split.set_show_content(key.is_some());
    }
}

/// The person picked a list row that opens `split`'s detail again (one already
/// selected included): in a collapsed split, push it.
pub(crate) fn show_detail(split: &adw::NavigationSplitView) {
    if split.is_collapsed() && has_selection(split) {
        split.set_show_content(true);
    }
}

/// [`show_detail`] for the split a pressed list widget sits in — what a row's
/// press handler calls, needing no handle to its page's split.
pub(crate) fn show_detail_from(pressed: &impl IsA<gtk::Widget>) {
    if let Some(split) = pressed
        .ancestor(adw::NavigationSplitView::static_type())
        .and_downcast::<adw::NavigationSplitView>()
    {
        show_detail(&split);
    }
}

// ---------------------------------------------------------------------------
// The reading width
// ---------------------------------------------------------------------------

/// The widest a line of running text paints, in GTK px: the shared 720 scaled
/// units times the text scale (`ui/README.md` § Navigation model: "running
/// text never paints a line wider than 720 scaled units").
pub(crate) fn reading_max_px() -> i32 {
    (layout::READING_MAX_UNITS * text_scale()).round() as i32
}

mod reading {
    use super::*;

    /// The children a layout places (visible ones).
    fn shown(w: &gtk::Widget) -> Vec<gtk::Widget> {
        let mut out = Vec::new();
        let mut c = w.first_child();
        while let Some(child) = c {
            if child.should_layout() {
                out.push(child.clone());
            }
            c = child.next_sibling();
        }
        out
    }
    /// The widest block's minimum width.
    fn min_width(children: &[gtk::Widget]) -> i32 {
        children
            .iter()
            .map(|c| c.measure(gtk::Orientation::Horizontal, -1).0)
            .max()
            .unwrap_or(0)
    }
    /// The width the blocks are laid out at, given `room`.
    fn line_width(children: &[gtk::Widget], room: i32) -> i32 {
        room.min(reading_max_px()).max(min_width(children))
    }

    #[derive(Default)]
    pub struct ReadingLayout {
        /// The gap between blocks: the box's own spacing, read before its
        /// box layout was replaced (only a box layout carries one).
        pub(super) spacing: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ReadingLayout {
        const NAME: &'static str = "FaunaReadingLayout";
        type Type = super::ReadingLayout;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for ReadingLayout {}

    impl LayoutManagerImpl for ReadingLayout {
        fn request_mode(&self, _widget: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(
            &self,
            w: &gtk::Widget,
            orientation: gtk::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let children = shown(w);
            match orientation {
                gtk::Orientation::Horizontal => {
                    let min = min_width(&children);
                    let natural = children
                        .iter()
                        .map(|c| c.measure(gtk::Orientation::Horizontal, -1).1)
                        .max()
                        .unwrap_or(0)
                        .min(reading_max_px())
                        .max(min);
                    (min, natural, -1, -1)
                }
                _ => {
                    let width = if for_size < 0 {
                        line_width(&children, i32::MAX)
                    } else {
                        line_width(&children, for_size)
                    };
                    let gaps = self.spacing.get() * (children.len() as i32 - 1).max(0);
                    let (min, natural) = children.iter().fold((gaps, gaps), |(m, n), c| {
                        let (cm, cn, _, _) = c.measure(gtk::Orientation::Vertical, width);
                        (m + cm, n + cn)
                    });
                    (min, natural, -1, -1)
                }
            }
        }

        fn allocate(&self, w: &gtk::Widget, width: i32, _height: i32, _baseline: i32) {
            let children = shown(w);
            let line = line_width(&children, width);
            let gap = self.spacing.get();
            let mut y = 0;
            for c in &children {
                let (_, h, _, _) = c.measure(gtk::Orientation::Vertical, line);
                c.size_allocate(&gtk::Allocation::new(0, y, line, h), -1);
                y += h + gap;
            }
        }
    }
}

glib::wrapper! {
    /// A body of running text laid out at no more than the reading width
    /// (see [`cap_reading_width`]).
    pub struct ReadingLayout(ObjectSubclass<reading::ReadingLayout>)
        @extends gtk::LayoutManager;
}

/// Lay `body` — a vertical box of running text, one child per block — out at
/// no more than the reading width, whatever width its pane gives it: its
/// blocks stack top to bottom at `min(allocated, reading width)` (never under
/// the widest block's minimum), and the rest of the pane is margin to their
/// right. The tree is unchanged — the box keeps its children, its test id and
/// its read — only its layout manager is replaced.
pub(crate) fn cap_reading_width(body: &gtk::Box) {
    let layout: ReadingLayout = glib::Object::new();
    layout.imp().spacing.set(body.spacing());
    body.set_layout_manager(Some(layout));
}

/// Every descendant of `root` of type `T`, depth first.
pub(crate) fn descendants_of_type<T: IsA<gtk::Widget>>(root: &gtk::Widget) -> Vec<T> {
    fn walk<T: IsA<gtk::Widget>>(w: &gtk::Widget, out: &mut Vec<T>) {
        let mut child = w.first_child();
        while let Some(c) = child {
            if let Some(t) = c.downcast_ref::<T>() {
                out.push(t.clone());
            }
            walk(&c, out);
            child = c.next_sibling();
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_narrowest_window_of_each_class_decides_that_class() {
        crate::testid::run_on_gtk_thread(|| {
            for class in [
                LayoutClass::Compact,
                LayoutClass::Medium,
                LayoutClass::Expanded,
                LayoutClass::Large,
            ] {
                assert_eq!(class_of_width(narrowest_px(class)), class);
            }
            assert_eq!(
                class_of_width(narrowest_px(LayoutClass::Medium) - 1),
                LayoutClass::Compact
            );
        });
    }

    #[test]
    fn the_floor_is_the_shared_floor_at_the_default_text_scale() {
        crate::testid::run_on_gtk_thread(|| {
            if (text_scale() - 1.0).abs() < f64::EPSILON {
                assert_eq!(floor_px(), (320, 480));
            }
        });
    }

    #[test]
    fn a_three_region_page_pushes_its_third_pane_below_large() {
        use LayoutClass::*;
        let read = |s: PaneShape| (s.shown, s.back, s.side_by_side);
        for open in [false, true] {
            assert_eq!(
                read(region_shape(Large, open)),
                (vec![true; 3], false, true)
            );
        }
        for class in [Medium, Expanded] {
            assert_eq!(
                read(region_shape(class, false)),
                (vec![true, true, false], false, true)
            );
            assert_eq!(
                read(region_shape(class, true)),
                (vec![true, false, true], true, true)
            );
        }
        assert_eq!(
            read(region_shape(Compact, false)),
            (vec![true, true, false], false, false)
        );
        assert_eq!(
            read(region_shape(Compact, true)),
            (vec![false, false, true], true, false)
        );
    }

    #[test]
    fn more_destinations_are_what_the_bar_does_not_carry() {
        assert!(!is_more_destination("feed"));
        assert!(!is_more_destination(MORE_PAGE));
        assert!(is_more_destination("settings"));
        assert!(is_more_destination("profile"));
    }
}
