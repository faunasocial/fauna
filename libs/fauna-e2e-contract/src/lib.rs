//! The pure, wasm-safe half of the cross-app e2e observable contract — the
//! counting and parsing every app's leg shares, native and web alike.
//!
//! `fauna-e2e-agent` owns the contract (its state keys and command names, with
//! their docs) and hosts the native automation surface; it re-exports these so a
//! native host names them where it always has. They live here because the agent
//! crate carries an HTTP server a browser build must never link: the web leg
//! (`fauna-wasm` and `fauna-rpc-wasm`, both behind `test-helpers`, convention 15
//! rule (b)) reaches the same counters through this crate instead of a
//! TypeScript re-implementation that could drift from them.
//!
//! Pure data and arithmetic — no clock, no I/O, no runtime.

use serde_json::{Value, json};

/// The counter behind `fauna_e2e_agent::CONNECTION_REPORTS_KEY` — one per app, fed every
/// connection-state word the indicator receives.
#[derive(Debug, Default)]
pub struct ConnectionReports {
    reports: u64,
    transitions: u64,
    word: Option<&'static str>,
}

impl ConnectionReports {
    /// Record one report of `word` (a `ConnectionState::as_wire_word` answer).
    pub fn observe(&mut self, word: &'static str) {
        self.reports += 1;
        if self.word.is_some_and(|last| last != word) {
            self.transitions += 1;
        }
        self.word = Some(word);
    }

    /// The `fauna_e2e_agent::CONNECTION_REPORTS_KEY` value.
    pub fn json(&self) -> Value {
        json!({
            "reports": self.reports,
            "transitions": self.transitions,
            "word": self.word,
        })
    }
}

/// The log behind `fauna_e2e_agent::KNOCK_NOTICES_KEY` — one per app process,
/// fed at the knock-toast firing site.
///
/// `seen` counts every knock push the firing arm received, before the
/// muted-word gate (`behavior/notifications.md` § Muted words rule 6) decides;
/// `fired` appends one entry per toast actually raised, after every
/// suppression, ordered by firing and never trimmed. A positive read waits for
/// its entries; a negative one ("this muted knock raised no toast") waits for
/// `seen` to pass the value it read at plant time and then asserts `fired` did
/// not grow — no clock anywhere (convention 14).
#[derive(Debug, Default)]
pub struct KnockNotices {
    seen: u64,
    fired: Vec<FiredKnockNotice>,
}

#[derive(Debug)]
struct FiredKnockNotice {
    key: Option<String>,
    text: String,
    replace_id: Option<u32>,
}

impl KnockNotices {
    /// A knock push reached the firing arm (call before the muted gate).
    pub fn observe(&mut self) {
        self.seen += 1;
    }

    /// A knock toast was raised: the catalog `key` its text resolved from
    /// (`None` for a verbatim text), the painted `text`, and the platform
    /// notification id it replaces under (`None` where the arm has none).
    pub fn record(&mut self, key: Option<&str>, text: &str, replace_id: Option<u32>) {
        self.fired.push(FiredKnockNotice {
            key: key.map(str::to_owned),
            text: text.to_owned(),
            replace_id,
        });
    }

    /// The `fauna_e2e_agent::KNOCK_NOTICES_KEY` value.
    pub fn json(&self) -> Value {
        let fired: Vec<Value> = self
            .fired
            .iter()
            .map(|n| json!({ "key": n.key, "text": n.text, "replace_id": n.replace_id }))
            .collect();
        json!({ "seen": self.seen, "fired": fired })
    }
}

/// Parse a `fauna_e2e_agent::RECONNECT_BACKOFF` payload: `Ok(Some((initial, max)))` to pace,
/// `Ok(None)` to restore, `Err` naming what is wrong. Shared so every app reads
/// the same shape and refuses the same malformed ones.
pub fn reconnect_backoff_bounds(
    payload: &Value,
) -> Result<Option<(std::time::Duration, std::time::Duration)>, String> {
    let initial = payload.get("initial_ms");
    let max = payload.get("max_ms");
    match (initial, max) {
        (None, None) => Ok(None),
        (Some(initial), Some(max)) => {
            let (Some(initial), Some(max)) = (initial.as_u64(), max.as_u64()) else {
                return Err(format!(
                    "initial_ms/max_ms must be non-negative integers, got {initial} / {max}"
                ));
            };
            if initial == 0 || max < initial {
                return Err(format!(
                    "need 0 < initial_ms <= max_ms, got {initial} / {max}"
                ));
            }
            Ok(Some((
                std::time::Duration::from_millis(initial),
                std::time::Duration::from_millis(max),
            )))
        }
        _ => Err("give both initial_ms and max_ms, or neither to restore".to_string()),
    }
}

/// Whether `id` names an error surface in `fauna_e2e_agent::PAINTED_ERRORS_KEY`'s sense.
pub fn is_error_surface(id: &str) -> bool {
    id == "error-message" || id.ends_with("-error")
}

/// The tally behind `fauna_e2e_agent::PAINTED_ERRORS_KEY` — one per app, fed each painted
/// frame's `(id, text)` pairs (every element, or just the error-shaped ones;
/// it filters with [`is_error_surface`] itself).
#[derive(Debug, Default)]
pub struct PaintedErrorTally {
    count: u64,
    showing: Vec<(String, String)>,
}

impl PaintedErrorTally {
    /// Record one painted frame.
    pub fn observe<'a>(&mut self, frame: impl IntoIterator<Item = (&'a str, &'a str)>) {
        let now: Vec<(String, String)> = frame
            .into_iter()
            .filter(|(id, text)| is_error_surface(id) && !text.trim().is_empty())
            .map(|(id, text)| (id.to_string(), text.to_string()))
            .collect();
        self.count += now.iter().filter(|e| !self.showing.contains(e)).count() as u64;
        self.showing = now;
    }

    /// The `fauna_e2e_agent::PAINTED_ERRORS_KEY` value.
    pub fn json(&self) -> Value {
        json!({
            "count": self.count,
            "showing": self
                .showing
                .iter()
                .map(|(id, text)| json!({ "id": id, "text": text }))
                .collect::<Vec<_>>(),
        })
    }
}

/// `fauna_e2e_agent::ROOT_SURFACE_KEY`'s name for the onboarding wizard (any
/// of its steps).
pub const ROOT_SURFACE_WIZARD: &str = "wizard";
/// … for the launch progress view (ui.yaml `onboarding.launch_progress`).
pub const ROOT_SURFACE_LAUNCH_PROGRESS: &str = "launch_progress";
/// … for the signed-in app (any of its pages).
pub const ROOT_SURFACE_APP: &str = "app";
/// How many entries the journal keeps; older ones are dropped, `seq` keeps
/// counting. A journey reads one sign-in's handful of changes.
pub const ROOT_SURFACE_JOURNAL_CAP: usize = 64;

/// The journal behind `fauna_e2e_agent::ROOT_SURFACE_KEY` — one per app, fed
/// once per painted frame with what the app's root showed: one of the
/// `ROOT_SURFACE_*` names, another launch surface's ui.yaml page name, or
/// `None` when the frame painted nothing. An entry is appended only when that
/// changes.
#[derive(Debug, Default)]
pub struct RootSurfaceJournal {
    next_seq: u64,
    entries: std::collections::VecDeque<(u64, Option<String>)>,
    now: Option<Option<String>>,
}

impl RootSurfaceJournal {
    /// Record one painted frame.
    pub fn observe(&mut self, showing: Option<&str>) {
        let showing = showing.map(str::to_string);
        if self.now.as_ref() == Some(&showing) {
            return;
        }
        if self.entries.len() == ROOT_SURFACE_JOURNAL_CAP {
            self.entries.pop_front();
        }
        self.entries.push_back((self.next_seq, showing.clone()));
        self.next_seq += 1;
        self.now = Some(showing);
    }

    /// The `fauna_e2e_agent::ROOT_SURFACE_KEY` value:
    /// `{"journal": [{"seq": N, "showing": "…"|null}], "now": "…"|null}`.
    pub fn json(&self) -> Value {
        json!({
            "journal": self
                .entries
                .iter()
                .map(|(seq, showing)| json!({ "seq": seq, "showing": showing }))
                .collect::<Vec<_>>(),
            "now": self.now.clone().flatten(),
        })
    }
}

/// How many entries [`ToplevelWindowJournal`] keeps; older ones are dropped,
/// `seq` keeps counting. The window set moves a handful of times per journey.
pub const TOPLEVEL_WINDOWS_JOURNAL_CAP: usize = 512;

/// The journal behind `fauna_e2e_agent::TOPLEVEL_WINDOWS_KEY` — one per app
/// whose shell owns top-level windows, fed with the set of visible windows
/// each time it may have changed: `(id, name)` pairs, `id` a process-local
/// serial naming one window object for its whole life, `name` the window's
/// own name (a widget name, a scene identifier). An entry is appended only
/// when the set (or a visible window's name) changes; the caller's order is
/// normalized by `id`.
#[derive(Debug, Default)]
pub struct ToplevelWindowJournal {
    next_seq: u64,
    entries: std::collections::VecDeque<(u64, Vec<(u64, String)>)>,
    now: Vec<(u64, String)>,
}

impl ToplevelWindowJournal {
    /// Record the visible windows now.
    pub fn observe(&mut self, visible: &[(u64, &str)]) {
        let mut set: Vec<(u64, String)> = visible
            .iter()
            .map(|(id, name)| (*id, (*name).to_string()))
            .collect();
        set.sort_by_key(|(id, _)| *id);
        if self.entries.back().map(|(_, last)| last) == Some(&set) {
            return;
        }
        if self.entries.len() == TOPLEVEL_WINDOWS_JOURNAL_CAP {
            self.entries.pop_front();
        }
        self.entries.push_back((self.next_seq, set.clone()));
        self.next_seq += 1;
        self.now = set;
    }

    /// The `fauna_e2e_agent::TOPLEVEL_WINDOWS_KEY` value:
    /// `{"journal": [{"seq": N, "visible": [{"id": K, "name": "…"}]}],
    /// "now": [{"id": K, "name": "…"}]}`.
    pub fn json(&self) -> Value {
        fn set_json(set: &[(u64, String)]) -> Value {
            Value::Array(
                set.iter()
                    .map(|(id, name)| json!({ "id": id, "name": name }))
                    .collect(),
            )
        }
        json!({
            "journal": self
                .entries
                .iter()
                .map(|(seq, set)| json!({ "seq": seq, "visible": set_json(set) }))
                .collect::<Vec<_>>(),
            "now": set_json(&self.now),
        })
    }
}

/// Build `fauna_e2e_agent::LAUNCH_TOKEN_KEY`'s value:
/// `{"expires_in_secs": <i64>|null, "own_session_ids": [..]}`.
/// `expires_at_secs` is the held bearer's deadline on the client clock (or
/// `None` when no bearer is held), `now_secs` that same clock's `now` — both
/// read by the caller, since this crate has no clock. Here rather than in the
/// agent crate so web (`fauna-wasm`) and the UniFFI apps (`fauna-ffi`) build
/// the same shape as tui and linux.
pub fn launch_token_json(
    expires_at_secs: Option<u64>,
    now_secs: i64,
    own_session_ids: &[String],
) -> Value {
    json!({
        "expires_in_secs": expires_at_secs.map(|e| e as i64 - now_secs),
        "own_session_ids": own_session_ids,
    })
}

/// Build `fauna_e2e_agent::CUSTODY_CEREMONY_INGEST_KEY`'s value:
/// `{"seen", "moved", "duplicate", "refused", "uncaptured"}`. The caller reads
/// the counts (`fauna_client_conversations::custody_ceremony_ingest_counts`,
/// which owns the counting); here rather than in each app so tui, linux and
/// the UniFFI apps (`fauna-ffi`) publish one shape.
pub fn custody_ceremony_ingest_json(
    seen: u64,
    moved: u64,
    duplicate: u64,
    refused: u64,
    uncaptured: u64,
) -> Value {
    json!({
        "seen": seen,
        "moved": moved,
        "duplicate": duplicate,
        "refused": refused,
        "uncaptured": uncaptured,
    })
}

/// Under this many layout units (DIP, or a terminal cell) in either dimension a
/// box shows nothing — `frame_invariants.py::_MIN_READABLE_DIP`, the checker's
/// own threshold.
pub const MIN_READABLE_LAYOUT_UNIT: f64 = 1.0;

/// At most this many entries per frame: a build broken in a shared way starves
/// every element of every frame, and the state push is the command ack path.
pub const PAINTED_TEXT_AREA_MAX: usize = 16;

/// One id-bearing text element as the app's own layout placed it — the input to
/// [`PaintedTextArea`]. `width`/`height` are the ROOM the layout gave it (its box
/// capped by every ancestor that clips it; a scroll viewport is not such a clip),
/// never its arranged size alone. `pane` is the box of its nearest ancestor that
/// has one (`None` when none has), `depth` the box-less ancestors between them.
#[derive(Debug, Clone, PartialEq)]
pub struct LaidOutText {
    pub id: String,
    pub text: String,
    pub width: f64,
    pub height: f64,
    pub pane: Option<(f64, f64)>,
    pub depth: u32,
}

/// The value behind `fauna_e2e_agent::PAINTED_TEXT_AREA_KEY` — convention 17's
/// `painted-text-has-area` field (`frame_invariants.py::
/// _check_painted_text_has_area` owns the contract and the verdict). One per app,
/// fed each laid-out frame; it keeps the frame's STARVED elements only (non-empty
/// text, a box under [`MIN_READABLE_LAYOUT_UNIT`] in either dimension), in the
/// order given, at most [`PAINTED_TEXT_AREA_MAX`]. Whether the pane had area is
/// the checker's call, not this one's.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PaintedTextArea {
    starved: Vec<LaidOutText>,
}

impl PaintedTextArea {
    /// Replace the record with one laid-out frame's starved elements.
    pub fn observe(&mut self, frame: impl IntoIterator<Item = LaidOutText>) {
        self.starved = frame
            .into_iter()
            .filter(|e| {
                !e.text.trim().is_empty()
                    && (e.width < MIN_READABLE_LAYOUT_UNIT || e.height < MIN_READABLE_LAYOUT_UNIT)
            })
            .take(PAINTED_TEXT_AREA_MAX)
            .collect();
    }

    /// The `fauna_e2e_agent::PAINTED_TEXT_AREA_KEY` value: `{"starved": [{"id",
    /// "text", "width", "height", "pane", "depth"}, …]}`.
    pub fn json(&self) -> Value {
        json!({
            "starved": self
                .starved
                .iter()
                .map(|e| json!({
                    "id": e.id,
                    "text": e.text,
                    "width": e.width,
                    "height": e.height,
                    "pane": e.pane.map(|(w, h)| json!({ "width": w, "height": h })),
                    "depth": e.depth,
                }))
                .collect::<Vec<_>>(),
        })
    }
}

/// Past this many layout units beyond its room an element counts as running
/// out of it — a sub-unit residue of rounding is never an overflow.
pub const LAYOUT_REACH_TOLERANCE: f64 = 1.0;

/// At most this many entries per reading per frame, for the reason
/// [`PAINTED_TEXT_AREA_MAX`] gives.
pub const LAYOUT_REACH_MAX: usize = 16;

/// One id-bearing element as the app's own layout placed it — the input to
/// [`LayoutReach`]. `left`/`top`/`right`/`bottom` are its frame in its window's
/// content space (top-left origin, y growing down); `room_width`/`room_height`
/// the room it must fit: the window's content, or, for an element of a sheet
/// or dialog, the width of the window it was raised over (a sheet never asks
/// for more than the window — `docs/goal/ui/README.md` § Navigation model).
/// `scrolls_x` is true when some ancestor scrolls sideways (a container built
/// to — a table's own scroller); `under_scroll` when any ancestor scrolls.
#[derive(Debug, Clone, PartialEq)]
pub struct LaidOutBox {
    pub id: String,
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub room_width: f64,
    pub room_height: f64,
    pub scrolls_x: bool,
    pub under_scroll: bool,
}

/// The values behind `fauna_e2e_agent::{SIDEWAYS_OVERFLOW_KEY,
/// FIRST_VIEW_REACH_KEY}` — convention 17's `no-sideways-scroll` and
/// `first-view-reachable` fields, the layout classes' invariants (1) and (3)
/// (`docs/goal/architecture/e2e-systematic-ui-walks.md` § Layout classes;
/// `frame_invariants.py` owns each contract and verdict). One per app, fed
/// each laid-out frame; it keeps, in the order given and at most
/// [`LAYOUT_REACH_MAX`] each:
///
/// * **overflowing** — an element that starts inside its room's width but
///   ends more than [`LAYOUT_REACH_TOLERANCE`] past it, with no ancestor that
///   scrolls sideways: the window would have to scroll sideways to show it,
///   and nothing can. An element that STARTS outside the room is not kept —
///   transition debris or a pane slid away, never present content.
/// * **unreachable** — an element starting inside the room's width, under no
///   scroll view at all, whose frame runs past the room's bottom (its top
///   never above the room — a toolbar item sits above the content and is
///   reachable): no scroll can bring it into view. Content inside a scroll
///   view is never kept, because which of it is first-view is the page's
///   placement, not this record's; the reading can miss an unreachable
///   element, never invent one.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LayoutReach {
    overflowing: Vec<LaidOutBox>,
    unreachable: Vec<LaidOutBox>,
}

impl LayoutReach {
    /// Replace both readings with one laid-out frame's.
    pub fn observe(&mut self, frame: impl IntoIterator<Item = LaidOutBox>) {
        self.overflowing.clear();
        self.unreachable.clear();
        let t = LAYOUT_REACH_TOLERANCE;
        for e in frame {
            if e.room_width <= 0.0 || e.room_height <= 0.0 {
                continue;
            }
            let starts_inside = e.left > -t && e.left < e.room_width;
            if starts_inside
                && !e.scrolls_x
                && e.right > e.room_width + t
                && self.overflowing.len() < LAYOUT_REACH_MAX
            {
                self.overflowing.push(e.clone());
            }
            if starts_inside
                && !e.under_scroll
                && e.top > -t
                && e.bottom > e.room_height + t
                && self.unreachable.len() < LAYOUT_REACH_MAX
            {
                self.unreachable.push(e);
            }
        }
    }

    /// The `fauna_e2e_agent::SIDEWAYS_OVERFLOW_KEY` value: `{"overflowing":
    /// [{"id", "left", "right", "room"}, …]}`, `room` the width it must fit.
    pub fn overflow_json(&self) -> Value {
        json!({
            "overflowing": self
                .overflowing
                .iter()
                .map(|e| json!({
                    "id": e.id, "left": e.left, "right": e.right, "room": e.room_width,
                }))
                .collect::<Vec<_>>(),
        })
    }

    /// The `fauna_e2e_agent::FIRST_VIEW_REACH_KEY` value: `{"unreachable":
    /// [{"id", "top", "bottom", "room"}, …]}`, `room` the height it must fit.
    pub fn reach_json(&self) -> Value {
        json!({
            "unreachable": self
                .unreachable
                .iter()
                .map(|e| json!({
                    "id": e.id, "top": e.top, "bottom": e.bottom, "room": e.room_height,
                }))
                .collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(id: &str, left: f64, top: f64, right: f64, bottom: f64) -> LaidOutBox {
        LaidOutBox {
            id: id.into(),
            left,
            top,
            right,
            bottom,
            room_width: 320.0,
            room_height: 600.0,
            scrolls_x: false,
            under_scroll: false,
        }
    }

    /// An element running past its room's width is overflowing unless an
    /// ancestor scrolls sideways; one starting outside the room is debris,
    /// and a sub-unit residue is rounding.
    #[test]
    fn layout_reach_keeps_sideways_overflow_outside_a_side_scroller() {
        let mut reach = LayoutReach::default();
        assert_eq!(reach.overflow_json(), json!({ "overflowing": [] }));
        assert_eq!(reach.reach_json(), json!({ "unreachable": [] }));
        let mut table = boxed("table", 0.0, 10.0, 900.0, 40.0);
        table.scrolls_x = true;
        table.under_scroll = true;
        reach.observe([
            boxed("wide", 10.0, 10.0, 480.0, 40.0),
            boxed("fits", 0.0, 10.0, 320.0, 40.0),
            boxed("residue", 0.0, 10.0, 320.5, 40.0),
            boxed("debris", -89.0, 10.0, 400.0, 40.0),
            boxed("parked", 330.0, 10.0, 500.0, 40.0),
            table,
        ]);
        assert_eq!(
            reach.overflow_json(),
            json!({ "overflowing": [
                { "id": "wide", "left": 10.0, "right": 480.0, "room": 320.0 },
            ]})
        );
        assert_eq!(reach.reach_json(), json!({ "unreachable": [] }));
    }

    /// Past the room's bottom is unreachable only under no scroll view; a
    /// toolbar item above the content is not, and each frame replaces the last.
    #[test]
    fn layout_reach_keeps_unscrollable_content_past_the_bottom() {
        let mut reach = LayoutReach::default();
        let mut scrolled = boxed("scrolled", 0.0, 700.0, 100.0, 740.0);
        scrolled.under_scroll = true;
        reach.observe([
            boxed("below", 0.0, 580.0, 100.0, 640.0),
            boxed("gone", 0.0, 700.0, 100.0, 740.0),
            boxed("toolbar", 0.0, -40.0, 100.0, -10.0),
            boxed("inside", 0.0, 10.0, 100.0, 600.0),
            scrolled,
        ]);
        assert_eq!(
            reach.reach_json(),
            json!({ "unreachable": [
                { "id": "below", "top": 580.0, "bottom": 640.0, "room": 600.0 },
                { "id": "gone", "top": 700.0, "bottom": 740.0, "room": 600.0 },
            ]})
        );
        reach.observe([boxed("inside", 0.0, 10.0, 100.0, 600.0)]);
        assert_eq!(reach.reach_json(), json!({ "unreachable": [] }));
    }

    /// A frame broken in a shared way is capped on both readings.
    #[test]
    fn layout_reach_caps_its_entries() {
        let mut reach = LayoutReach::default();
        reach.observe((0..40).map(|i| boxed(&format!("e{i}"), 0.0, 590.0, 400.0, 700.0)));
        assert_eq!(
            reach.overflow_json()["overflowing"]
                .as_array()
                .unwrap()
                .len(),
            LAYOUT_REACH_MAX
        );
        assert_eq!(
            reach.reach_json()["unreachable"].as_array().unwrap().len(),
            LAYOUT_REACH_MAX
        );
    }

    fn laid_out(id: &str, text: &str, width: f64, height: f64) -> LaidOutText {
        LaidOutText {
            id: id.into(),
            text: text.into(),
            width,
            height,
            pane: Some((80.0, 20.0)),
            depth: 0,
        }
    }

    /// Only a starved element with text of its own is kept — a box under one
    /// unit in EITHER dimension — and the shape is the one the checker reads.
    #[test]
    fn painted_text_area_keeps_starved_text_only() {
        let mut area = PaintedTextArea::default();
        assert_eq!(area.json(), json!({ "starved": [] }));
        area.observe([
            laid_out("title", "Room", 0.0, 1.0),
            laid_out("fits", "Fine", 12.0, 1.0),
            laid_out("flat", "Flat", 4.0, 0.5),
            laid_out("empty", "  ", 0.0, 0.0),
        ]);
        assert_eq!(
            area.json(),
            json!({ "starved": [
                { "id": "title", "text": "Room", "width": 0.0, "height": 1.0,
                  "pane": { "width": 80.0, "height": 20.0 }, "depth": 0 },
                { "id": "flat", "text": "Flat", "width": 4.0, "height": 0.5,
                  "pane": { "width": 80.0, "height": 20.0 }, "depth": 0 },
            ]})
        );
        // Each frame replaces the last: a starve fixed is a record emptied.
        area.observe([laid_out("fits", "Fine", 12.0, 1.0)]);
        assert_eq!(area.json(), json!({ "starved": [] }));
    }

    /// A frame broken in a shared way is capped, so the ack path stays small.
    #[test]
    fn painted_text_area_caps_its_entries() {
        let mut area = PaintedTextArea::default();
        area.observe((0..40).map(|i| laid_out(&format!("e{i}"), "x", 0.0, 1.0)));
        assert_eq!(
            area.json()["starved"].as_array().unwrap().len(),
            PAINTED_TEXT_AREA_MAX
        );
    }

    /// The five tally counts land under the names the cross-app journeys
    /// read, so tui, linux and the UniFFI apps publish one shape.
    #[test]
    fn custody_ceremony_ingest_names_each_count() {
        assert_eq!(
            custody_ceremony_ingest_json(5, 2, 1, 1, 1),
            json!({ "seen": 5, "moved": 2, "duplicate": 1, "refused": 1, "uncaptured": 1 })
        );
    }

    /// A flood reads as N entries under one replace id, in firing order, and
    /// a withheld knock moves `seen` without growing `fired`.
    #[test]
    fn knock_notices_log_every_fire_and_count_every_push() {
        let mut log = KnockNotices::default();
        assert_eq!(log.json(), json!({ "seen": 0, "fired": [] }));
        log.observe();
        log.record(
            Some("notifications.row_knock"),
            "a wants to connect: hi",
            Some(7),
        );
        log.observe();
        log.record(None, "verbatim", None);
        log.observe();
        assert_eq!(
            log.json(),
            json!({ "seen": 3, "fired": [
                { "key": "notifications.row_knock", "text": "a wants to connect: hi", "replace_id": 7 },
                { "key": null, "text": "verbatim", "replace_id": null },
            ]})
        );
    }

    /// Stickiness is read as "reports moved, transitions did not", so a repeat
    /// of the same word must count as a report and never as a transition.
    #[test]
    fn connection_reports_count_repeats_as_reports_only() {
        let mut reports = ConnectionReports::default();
        for word in [
            "connecting",
            "disconnected",
            "unreachable",
            "unreachable",
            "unreachable",
        ] {
            reports.observe(word);
        }
        assert_eq!(
            reports.json(),
            json!({ "reports": 5, "transitions": 2, "word": "unreachable" })
        );
        reports.observe("connected");
        assert_eq!(reports.json()["transitions"], 3);
    }

    #[test]
    fn reconnect_backoff_payloads_parse_or_refuse() {
        use std::time::Duration;
        assert_eq!(reconnect_backoff_bounds(&json!({})), Ok(None));
        assert_eq!(
            reconnect_backoff_bounds(&json!({ "initial_ms": 20, "max_ms": 100 })),
            Ok(Some((
                Duration::from_millis(20),
                Duration::from_millis(100)
            )))
        );
        // Each of these would leave the production pace silently in force.
        for bad in [
            json!({ "initial_ms": 20 }),
            json!({ "initial_ms": 0, "max_ms": 100 }),
            json!({ "initial_ms": 200, "max_ms": 100 }),
            json!({ "initial_ms": "20", "max_ms": 100 }),
        ] {
            assert!(
                reconnect_backoff_bounds(&bad).is_err(),
                "{bad} must be refused"
            );
        }
    }

    /// The root-surface journal appends a CHANGE only, numbers entries from 0,
    /// and records a frame that painted nothing as `null` — the one entry the
    /// in-place witness forbids between the wizard and the app.
    #[test]
    fn the_root_surface_journal_records_each_change() {
        let mut journal = RootSurfaceJournal::default();
        assert_eq!(journal.json(), json!({ "journal": [], "now": null }));
        journal.observe(Some(ROOT_SURFACE_WIZARD));
        journal.observe(Some(ROOT_SURFACE_WIZARD));
        journal.observe(None);
        journal.observe(Some(ROOT_SURFACE_LAUNCH_PROGRESS));
        journal.observe(Some(ROOT_SURFACE_APP));
        assert_eq!(
            journal.json(),
            json!({
                "journal": [
                    { "seq": 0, "showing": "wizard" },
                    { "seq": 1, "showing": null },
                    { "seq": 2, "showing": "launch_progress" },
                    { "seq": 3, "showing": "app" },
                ],
                "now": "app",
            })
        );
    }

    /// The journal is bounded: past its cap the OLDEST entries go, `seq` keeps
    /// counting, so a reader anchored on a `seq` still finds what followed it.
    #[test]
    fn the_root_surface_journal_drops_the_oldest_past_its_cap() {
        let mut journal = RootSurfaceJournal::default();
        for i in 0..(ROOT_SURFACE_JOURNAL_CAP + 3) {
            journal.observe(Some(if i % 2 == 0 {
                ROOT_SURFACE_APP
            } else {
                ROOT_SURFACE_WIZARD
            }));
        }
        let value = journal.json();
        let entries = value["journal"].as_array().unwrap();
        assert_eq!(entries.len(), ROOT_SURFACE_JOURNAL_CAP);
        assert_eq!(entries[0]["seq"], 3);
    }

    /// The window journal appends a CHANGE of the visible set only, whatever
    /// order the caller lists it in, and an empty set is an entry — the gap
    /// the in-place witness forbids (a window closed before the next opened).
    #[test]
    fn the_toplevel_window_journal_records_each_change() {
        let mut journal = ToplevelWindowJournal::default();
        assert_eq!(journal.json(), json!({ "journal": [], "now": [] }));
        journal.observe(&[(1, "main")]);
        journal.observe(&[(1, "main")]);
        journal.observe(&[(2, "sheet"), (1, "main")]);
        journal.observe(&[(1, "main"), (2, "sheet")]);
        journal.observe(&[]);
        journal.observe(&[(3, "main")]);
        assert_eq!(
            journal.json(),
            json!({
                "journal": [
                    { "seq": 0, "visible": [{ "id": 1, "name": "main" }] },
                    { "seq": 1, "visible": [
                        { "id": 1, "name": "main" }, { "id": 2, "name": "sheet" },
                    ] },
                    { "seq": 2, "visible": [] },
                    { "seq": 3, "visible": [{ "id": 3, "name": "main" }] },
                ],
                "now": [{ "id": 3, "name": "main" }],
            })
        );
    }

    /// The tally counts APPEARANCES: a standing error once, a re-raised one
    /// again, and never a log or an empty line.
    #[test]
    fn the_painted_error_tally_counts_each_appearance() {
        let mut tally = PaintedErrorTally::default();
        tally.observe([("feed-view", "posts"), ("error-message", "")]);
        assert_eq!(tally.json()["count"], 0, "an empty error line is no error");
        tally.observe([
            ("error-message", "boom"),
            ("archive-import-error-log", "old"),
        ]);
        tally.observe([("error-message", "boom")]);
        assert_eq!(tally.json()["count"], 1, "a standing error counts once");
        tally.observe([("error-message", "boom"), ("contact-find-error", "nope")]);
        assert_eq!(tally.json()["count"], 2, "a second surface counts");
        tally.observe([]);
        tally.observe([("error-message", "boom")]);
        assert_eq!(
            tally.json()["count"],
            3,
            "cleared and raised again counts again"
        );
        assert_eq!(
            tally.json()["showing"],
            json!([{ "id": "error-message", "text": "boom" }])
        );
    }
}
