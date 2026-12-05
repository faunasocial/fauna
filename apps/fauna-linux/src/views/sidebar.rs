use crate::i18n::strings::{backups, common, conversations, events, family, media, profile};
use adw::prelude::*;

// NB: the top-level "Peers" sidebar item was removed in the 2026-06-28
// sync/folder UI unification — the device roster + folder control plane now
// live as the Settings → Devices / Settings → Folders sub-pages
// (`views/devices_folders/`). The legacy `{"view":"devices"}` nav still lands on
// the roster via the settings shell (test_agent.rs nav seam).

// ---------------------------------------------------------------------------
// Sidebar items — one per top-level section
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SidebarItem {
    Conversations,
    Contacts,
    Profile,
    Events,
    Feed,
    Bridges,
    Media,
    Backups,
    Notifications,
    Moderation,
    Settings,
    /// GATED (ui.yaml `navigation.gated_tabs`): revealed only for a nest admin
    /// (`fauna.account.am_i_admin`) — see [`show_admin_sidebar_row`].
    Admin,
    /// GATED (ui.yaml `navigation.gated_tabs`): revealed only when
    /// `fauna.family.status` returns a relationship — guardian **or**
    /// supervised — or an incoming transfer proposal
    /// (`docs/goal/behavior/family-safety.md` § App surface + § Graduation
    /// & transfer). See [`show_family_sidebar_row`].
    Family,
}

impl SidebarItem {
    /// Standard sidebar items (always visible). The two GATED items (Admin,
    /// Family) are appended after these, hidden, and revealed by their
    /// respective `show_*_sidebar_row` — so they must NOT appear here.
    pub const ALL: [SidebarItem; 11] = [
        SidebarItem::Conversations,
        SidebarItem::Contacts,
        SidebarItem::Profile,
        SidebarItem::Events,
        SidebarItem::Feed,
        SidebarItem::Bridges,
        SidebarItem::Media,
        SidebarItem::Backups,
        SidebarItem::Notifications,
        SidebarItem::Moderation,
        SidebarItem::Settings,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            SidebarItem::Conversations => conversations::list::TITLE,
            SidebarItem::Contacts => common::CONTACTS,
            SidebarItem::Profile => profile::TITLE,
            SidebarItem::Events => events::TITLE,
            SidebarItem::Feed => common::FEED,
            SidebarItem::Bridges => common::BRIDGES,
            SidebarItem::Media => media::TITLE,
            SidebarItem::Backups => backups::TITLE,
            SidebarItem::Notifications => common::NOTIFICATIONS,
            SidebarItem::Moderation => common::MODERATION,
            SidebarItem::Settings => common::SETTINGS,
            SidebarItem::Admin => common::ADMIN,
            SidebarItem::Family => family::TITLE,
        }
    }

    pub fn icon_name(&self) -> &'static str {
        match self {
            SidebarItem::Conversations => "mail-unread-symbolic",
            SidebarItem::Contacts => "avatar-default-symbolic",
            SidebarItem::Profile => "contact-new-symbolic",
            SidebarItem::Events => "x-office-calendar-symbolic",
            SidebarItem::Feed => "network-wireless-symbolic",
            SidebarItem::Bridges => "network-workgroup-symbolic",
            SidebarItem::Media => "folder-documents-symbolic",
            SidebarItem::Backups => "drive-harddisk-symbolic",
            SidebarItem::Notifications => "bell-symbolic",
            SidebarItem::Moderation => "security-high-symbolic",
            SidebarItem::Settings => "emblem-system-symbolic",
            SidebarItem::Admin => "preferences-system-symbolic",
            SidebarItem::Family => "system-users-symbolic",
        }
    }

    /// Stack page name used as the child-name in `gtk::Stack`.
    pub fn stack_name(&self) -> &'static str {
        match self {
            SidebarItem::Conversations => "conversations",
            SidebarItem::Contacts => "contacts",
            SidebarItem::Profile => "profile",
            SidebarItem::Events => "events",
            SidebarItem::Feed => "feed",
            SidebarItem::Bridges => "bridges",
            SidebarItem::Media => "media",
            SidebarItem::Backups => "backups",
            SidebarItem::Notifications => "notifications",
            SidebarItem::Moderation => "moderation",
            SidebarItem::Settings => "settings",
            SidebarItem::Admin => "admin",
            SidebarItem::Family => "family",
        }
    }

    /// Widget name used on the sidebar `ListBoxRow` for E2E test targeting.
    pub fn tab_widget_name(&self) -> &'static str {
        match self {
            SidebarItem::Conversations => "conversations-tab",
            SidebarItem::Contacts => "contacts-tab",
            SidebarItem::Profile => "profile-tab",
            SidebarItem::Events => "events-tab",
            SidebarItem::Feed => "feed-tab",
            SidebarItem::Bridges => "bridges-tab",
            SidebarItem::Media => "media-tab",
            SidebarItem::Backups => "backups-tab",
            SidebarItem::Notifications => "notifications-tab",
            SidebarItem::Moderation => "moderation-tab",
            SidebarItem::Settings => "settings-tab",
            SidebarItem::Admin => "admin-tab",
            SidebarItem::Family => "family-tab",
        }
    }

    /// Look up a `SidebarItem` by its zero-based index in the sidebar. Indices
    /// `0..ALL.len()` map to `ALL`; the two GATED rows follow in build order —
    /// `ALL.len()` is `Admin`, `ALL.len() + 1` is `Family`. (A `ListBoxRow`'s
    /// `index()` counts every row, hidden ones included, so the mapping is
    /// stable whether or not either gate has fired.)
    pub fn from_index(index: usize) -> Option<SidebarItem> {
        if index < SidebarItem::ALL.len() {
            SidebarItem::ALL.get(index).copied()
        } else if index == SidebarItem::ALL.len() {
            Some(SidebarItem::Admin)
        } else if index == SidebarItem::ALL.len() + 1 {
            Some(SidebarItem::Family)
        } else {
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Build the sidebar ListBox
// ---------------------------------------------------------------------------

/// Build the sidebar `gtk::ListBox`. Calls `on_select` whenever the user
/// picks a different row.
///
/// The two GATED rows (ui.yaml `navigation.gated_tabs`) are appended at the end,
/// in this order, both initially hidden:
/// - `admin-tab` — call `show_admin_sidebar_row()` when admin status is confirmed.
/// - `family-tab` — call `show_family_sidebar_row()` when `fauna.family.status`
///   returns any relationship (guardian or supervised) or an incoming
///   transfer proposal.
pub fn build_sidebar(on_select: impl Fn(SidebarItem) + 'static) -> gtk::ListBox {
    let list_box = gtk::ListBox::new();
    list_box.set_selection_mode(gtk::SelectionMode::Single);
    list_box.add_css_class("sidebar-list");
    list_box.add_css_class("navigation-sidebar");

    for item in SidebarItem::ALL {
        let row = build_sidebar_row(item);
        list_box.append(&row);
    }

    // Admin row — hidden by default, shown when admin status is confirmed.
    let admin_row = build_sidebar_row(SidebarItem::Admin);
    admin_row.set_visible(false);
    list_box.append(&admin_row);

    // Family row — hidden by default, shown when `fauna.family.status` returns a
    // guardianship (either role). Fails closed: on a status error it stays hidden.
    let family_row = build_sidebar_row(SidebarItem::Family);
    family_row.set_visible(false);
    list_box.append(&family_row);

    list_box.connect_row_selected(move |_, row| {
        if let Some(row) = row {
            let index = row.index() as usize;
            if let Some(item) = SidebarItem::from_index(index) {
                on_select(item);
            }
        }
    });

    // Select the first row by default.
    if let Some(first) = list_box.row_at_index(0) {
        list_box.select_row(Some(&first));
    }

    list_box
}

/// Bring the sidebar's selection in step with the content stack's `page`.
///
/// The list navigates on `row-selected`, and a press on a row that is already
/// selected selects nothing — so a page reached by any door other than the
/// sidebar (the quick switcher, a sub-page's deep link out, a notification
/// tap-through, the test agent's nav) used to leave the row of the page the user
/// left still selected, and pressing that row again went nowhere. Called from the
/// content stack's visible-child notify, the one place every door passes
/// through, so each door no longer owes its own `select_row`.
///
/// The page's own row is selected when it is showing; selecting it re-runs
/// `on_select` with the page the stack already shows, which GTK's stack ignores.
/// The Profile row is the exception: its `on_select` reopens the viewer's OWN
/// profile, so a profile page reached by a tap-through onto another actor only
/// clears the selection — a later Profile press then still selects, and
/// navigates. Any page without a showing row clears it the same way.
pub fn sync_selection_to_page(list_box: &gtk::ListBox, page: &str) {
    let selected = list_box
        .selected_row()
        .and_then(|row| SidebarItem::from_index(row.index() as usize));
    if selected.is_some_and(|item| item.stack_name() == page) {
        return;
    }
    let target = (0..=SidebarItem::ALL.len() + 1)
        .filter_map(|i| SidebarItem::from_index(i).map(|item| (i, item)))
        .find(|(_, item)| item.stack_name() == page && *item != SidebarItem::Profile)
        .and_then(|(i, _)| list_box.row_at_index(i as i32))
        .filter(|row| row.is_visible());
    match target {
        Some(row) => list_box.select_row(Some(&row)),
        None => list_box.unselect_all(),
    }
}

/// Show the Admin sidebar row. Call this when admin status is confirmed.
/// Production paints the row through [`paint_admin_sidebar_row`]; this is the
/// walk tests' shorthand for "the admin entry is open".
#[cfg(test)]
pub fn show_admin_sidebar_row(list_box: &gtk::ListBox) {
    paint_admin_sidebar_row(list_box, true);
}

/// Paint the Admin sidebar row (`admin-tab`) from the shared admin-entry
/// answer (`fauna_client_account::admin_entry_possibility`): absent for a
/// non-admin, never a disabled row (`docs/goal/ui/README.md` § Offer only
/// what is possible, rule 2; `admin.md` § Errors & edge cases).
pub fn paint_admin_sidebar_row(list_box: &gtk::ListBox, is_admin: bool) {
    let admin_index = SidebarItem::ALL.len() as i32; // index 11 (after the 11 standard items)
    if let Some(row) = list_box.row_at_index(admin_index) {
        crate::possible::paint(
            &row,
            None,
            fauna_client_account::admin_entry_possibility(is_admin),
        );
    }
}

/// Show the Family sidebar row (`family-tab`). Call this when
/// `fauna.family.status` returns any relationship — guardian **or** supervised
/// — or an incoming transfer proposal (family-safety.md § App surface →
/// Navigation; § Graduation & transfer widened the gate so a proposed
/// guardian with no other family relationship can reach the prompt).
pub fn show_family_sidebar_row(list_box: &gtk::ListBox) {
    let family_index = SidebarItem::ALL.len() as i32 + 1; // index 12 (after Admin)
    if let Some(row) = list_box.row_at_index(family_index) {
        row.set_visible(true);
    }
}

/// Whether the Family sidebar row (`family-tab`) is currently gated in — the
/// one fact the Notifications tap-through reads to offer a `Family` destination
/// only while the tab it leads to is reachable (`notifications.md` § Deep-link
/// destinations).
pub fn family_sidebar_row_shown(list_box: &gtk::ListBox) -> bool {
    let family_index = SidebarItem::ALL.len() as i32 + 1;
    list_box
        .row_at_index(family_index)
        .is_some_and(|row| row.is_visible())
}

/// The gated entries as the compact Settings root carries them (ui.yaml
/// `navigation.gated_tabs`; `docs/goal/ui/README.md` § Navigation model): in
/// compact the main sidebar is hidden, so `admin-tab` and `family-tab` sit
/// inside Settings, Admin then Family as on the sidebar.
///
/// Each entry follows its sidebar row's gate rather than carrying one of its
/// own: its `visible` and `sensitive` are bound to the row that
/// [`paint_admin_sidebar_row`] / [`show_family_sidebar_row`] paint, so the two
/// can never disagree. The returned box is shown only while the class is
/// compact (`layout_class::Shell::apply`), when the sidebar row is not — so
/// each id shows once at every class. Activating an entry calls `on_select`,
/// the sidebar's own row selection, the one nav door every page takes.
pub fn build_compact_gated_entries(
    sidebar: &gtk::ListBox,
    on_select: impl Fn(SidebarItem) + 'static,
) -> gtk::Box {
    let items = [SidebarItem::Admin, SidebarItem::Family];
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("navigation-sidebar");
    for (offset, item) in items.iter().enumerate() {
        let row = build_sidebar_row(*item);
        row.set_activatable(true);
        if let Some(gate) = sidebar.row_at_index((SidebarItem::ALL.len() + offset) as i32) {
            for property in ["visible", "sensitive"] {
                gate.bind_property(property, &row, property)
                    .sync_create()
                    .build();
            }
        }
        list.append(&row);
    }
    list.connect_row_activated(move |_, row| {
        if let Some(item) = items.get(row.index() as usize) {
            on_select(*item);
        }
    });
    let entries = gtk::Box::new(gtk::Orientation::Vertical, 0);
    entries.append(&list);
    entries.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    entries.set_visible(false);
    entries
}

/// Paint the main nav as a narrow icon rail (`rail`, the `medium` layout
/// class — `ui/README.md` § Navigation model: icons, the label on hover or
/// focus) or as the labelled sidebar. The row keeps its `{page}-tab` id and
/// its label widget either way; only the label's paint moves to the tooltip.
pub fn set_rail(list_box: &gtk::ListBox, rail: bool) {
    let mut index = 0;
    while let Some(row) = list_box.row_at_index(index) {
        index += 1;
        let Some(hbox) = row.child().and_downcast::<gtk::Box>() else {
            continue;
        };
        let Some(label) = hbox.last_child().and_downcast::<gtk::Label>() else {
            continue;
        };
        label.set_visible(!rail);
        if let Some(icon) = hbox.first_child() {
            icon.set_margin_end(if rail { 0 } else { 12 });
        }
        // Centred in the rail, the row's own padding is all the margin it
        // needs: the labelled margins would push it past the rail's width.
        hbox.set_margin_start(if rail { 0 } else { 12 });
        hbox.set_margin_end(if rail { 0 } else { 12 });
        hbox.set_halign(if rail {
            gtk::Align::Center
        } else {
            gtk::Align::Fill
        });
        row.set_tooltip_text(rail.then(|| label.text()).as_deref());
    }
}

/// Build a single sidebar row: icon + label in a horizontal box.
fn build_sidebar_row(item: SidebarItem) -> gtk::ListBoxRow {
    let icon = gtk::Image::from_icon_name(item.icon_name());
    icon.set_margin_end(12);

    let label = gtk::Label::new(Some(item.label()));
    label.set_halign(gtk::Align::Start);

    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    hbox.set_margin_top(8);
    hbox.set_margin_bottom(8);
    hbox.set_margin_start(12);
    hbox.set_margin_end(12);
    hbox.append(&icon);
    hbox.append(&label);

    let row = gtk::ListBoxRow::new();
    row.set_child(Some(&hbox));
    // Use the tab widget name for E2E test targeting.
    crate::testid::set_test_id(&row, item.tab_widget_name());

    row
}
