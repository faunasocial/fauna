"""The store-listing screenshots — the real app, on fixture content, captured to PNG.

A store listing needs screenshots of the app as a user meets it
(`docs/goal/architecture/installers/windows.md` § Store distribution, the
screenshots paragraph). This module produces them through the harness rather than
by hand: the real app, signed in to a test nest, shows injected fixture content
(invented people at reserved domains, never anyone's real details), and the
driver sizes the app's OWN window and captures it alone — never the screen, so
no other window on a shared dev box can land in a listing image.

**Gate:** `--store-listing`. It writes files into the checkout instead of
guarding behaviour, so `conftest.py` prunes this directory without the flag.

    just e2e-store-listing-screenshots --app windows
    just e2e-store-listing-screenshots --app ios

**iOS — the App Store's two classes, from the store-safe build.** A
`--store-listing` run builds the iOS app store-safe (`conftest._ios_build_variant`:
the store excisions over the `apple-ffi-store-safe-test-sim` FFI), so no tip, zap
or subscription surface can paint. `test_store_listing_app_store` runs once per
display class (`helpers/store_listing.py`: iPhone 6.9-inch and iPad 13-inch, each
on its own simulator device) and writes the shots straight into the directory the
App Store leg reads, `installer/store-texts/app-store/images/<display type>/`,
named `<NN>-<subject>.png` in the listing's subject order —
a public text's draft, reviewed through its request row before anything sends it.
All nine of the listing's subjects are taken, in order: the feed, the feed's
rules (the create-feed form with two rules staged, never submitted), the
conversations list (two one-to-one threads and a group), an open conversation, a
mail thread, the events agenda, the folders page and a backup snapshot opened to
its files (`test_store_listing_app_store`), then the Files app's Fauna location
listing fixture files (`test_store_listing_app_store_files_app`: the system's own
app over the File Provider extension, on a seat that installs the app embedding
it).

**Android — Google Play's phone and tablet types, from the store-no-payments
build.** A `--store-listing --app android` run builds the drivable twin of the
Play upload (`conftest._android_store_listing_run`: the `storeNoPaymentsDebug`
build type over the `store-safe,p2p-share,test-helpers` FFI — the shipped
`storeNoPayments` is minified and not debuggable, so no harness can drive it),
so no tip, zap or subscription surface can paint. `test_store_listing_play`
runs once per Play type (`helpers/store_listing.PLAY_CLASSES`: the one emulator
presented through `wm size` / `wm density` as a phone, a 7-inch and a 10-inch
tablet) and writes the eight in-app subjects of the iOS walk into
`installer/store-texts/play/images/<type>/`, the directory the Play leg reads.

    just e2e-store-listing-screenshots --app android

**What a shot may show.** The harness drives the Debug build, which carries
every feature plane, while a store package may leave some out — the Microsoft
Store package has no payments, zaps or device-to-device sharing (the flavour
paragraph of the same section). So the fixture content sets nothing that paints
those planes: no tips, no prices, no paid tiers, and no folders page, whose
offline-share section paints whenever that plane is compiled in.

Each PNG is checked against Microsoft's desktop limits: at least 1366 × 768,
at most 3840 × 2160, under 50 MB.

**A blank window is never kept.** On windows the run needs an attached desktop:
a disconnected session (`query session` shows it `Disc`) renders the title bar
and nothing under it. Such a run skips with that reason before seeding
anything, and the bridge refuses a capture whose client area is one flat colour
in any case, so a blank shot can never be written over a kept one.
"""

from __future__ import annotations

import secrets
import shutil
import time
from datetime import datetime, timedelta
from pathlib import Path

import pytest

from drivers.base import PlatformDriver
from helpers import app_surface, budgets, store_listing
from helpers.waiting import wait_until

pytestmark = pytest.mark.tier_3

_windows = pytest.mark.windows
_ios = pytest.mark.ios
_android = pytest.mark.android

REPO = Path(__file__).resolve().parents[4]
DEFAULT_OUT = REPO / "tests" / "e2e-unified" / "screenshots" / "store-listing"  # git-ignored

# The window's size in device-independent pixels: 1440 × 900 is 1440 × 900 px at
# 100 % and 2880 × 1800 at 200 %, so the visible frame (the window less its
# invisible resize border) clears 1366 × 768 and stays under 3840 × 2160 at
# every scale up to 240 %.
WINDOW_DIP = (1440, 900)
MIN_PX = (1366, 768)
MAX_PX = (3840, 2160)
MAX_BYTES = 50 * 1024 * 1024

_MINUTE_MS = 60_000


def _hex_id(n: int) -> str:
    """A fixed 32-byte hex id (author or post) — stable across runs."""
    return f"{n:064x}"


def _feed_posts(now_ms: int) -> list[dict]:
    """Posts by invented authors at reserved domains, one per network first.

    The first four are a post of the user's own nest (`fauna`), then one each
    bridged from Bluesky, the Fediverse and Nostr — the networks the listing's
    feed bullet names — so the first screenful of the feed shows every one of
    them; two more follow. Every bridge delivers its author's face today
    (`docs/guides/bridges-bluesky-nostr.md`: a Bluesky post shows its author
    the way Bluesky knows them), and the iOS capture reads each card's painted
    author back before it keeps the image, so a listing image never shows the
    app doing more than it does. Bodies are one line, so four cards fit the
    smallest class's screen."""
    people = [
        ("Maren Lindqvist", "maren@nest.example.org", "fauna",
         "Bread from the new oven on Saturday. Come by the harbour.",
         12, 2),
        ("Sigrid Fjellheim", "sigrid.example.com", "bluesky",
         "The northern lights were out again last night.",
         27, 4),
        ("Robin Ashgrove", "@robin@garden.example.org", "activitypub",
         "Garden clean-up on Saturday. Bring gloves, we have coffee.",
         14, 3),
        ("Kit Marlow", "kit@example.net", "nostr",
         "Reading group picks: two short novels and one long poem.",
         9, 4),
        ("Ola Brennvik", "@ola@harbour.example.org", "activitypub",
         "The ferry timetable changes on Monday: the early boat leaves at 06:40.",
         7, 1),
        ("Juniper Holt", "juniper@example.net", "nostr",
         "Third attempt at a rye sourdough. Better crust, the crumb still needs work.",
         22, 5),
    ]
    posts = []
    for i, (name, handle, source, body, likes, replies) in enumerate(people):
        posts.append({
            "post_id": _hex_id(0x5100 + i),
            "author": _hex_id(0xA100 + i),
            "author_display": {"display_name": name, "handle": handle, "avatar_url": None},
            "body": body,
            "verification": "Verified",
            "timestamp": now_ms - (i * 47 + 12) * _MINUTE_MS,
            "source": source,
            "like_count": likes,
            "reply_count": replies,
        })
    return posts


def _capture(driver, out_dir: Path, name: str) -> Path:
    """Capture the app's window as `<out_dir>/<name>.png`, checked against the
    desktop limits; returns the kept file."""
    shot = driver.capture_window(f"store-listing-{name}", *WINDOW_DIP)
    width, height = shot["width"], shot["height"]
    assert shot["settled"], (
        f"{name}: the window never rendered the same frame twice within the bridge's "
        f"deadline (an animation or a caret still running) — not keeping a mid-reflow image"
    )
    assert width >= MIN_PX[0] and height >= MIN_PX[1], (
        f"{name}: {width}x{height} px is under the store's {MIN_PX[0]}x{MIN_PX[1]} minimum "
        f"(scale {shot['scale']})"
    )
    assert width <= MAX_PX[0] and height <= MAX_PX[1], (
        f"{name}: {width}x{height} px is over the store's {MAX_PX[0]}x{MAX_PX[1]} maximum "
        f"(scale {shot['scale']})"
    )
    out_dir.mkdir(parents=True, exist_ok=True)
    kept = out_dir / f"{name}.png"
    shutil.copyfile(shot["path"], kept)
    assert kept.stat().st_size < MAX_BYTES, f"{name}: {kept.stat().st_size} bytes is over 50 MB"
    return kept


@pytest.fixture
def listing_dir(request, logged_in_app) -> Path:
    root = request.config.getoption("--store-listing-out")
    return (Path(root) if root else DEFAULT_OUT) / app_surface.app_name(logged_in_app.driver)


def _require_capture(driver) -> None:
    app_surface.require_surface(driver, "window-capture")
    if app_surface.app_name(driver) == "windows":
        # A session with no attached desktop composes no app content: the capture
        # is a title bar over a flat client area. The bridge refuses that frame
        # (`CaptureContent.RegionIsUniform`); this declares the cause up front,
        # before any fixture is seeded and before a file could be written.
        from helpers.windows_session import skip_unless_attached_desktop
        skip_unless_attached_desktop(
            "the window renders no app content, so a listing shot would be blank",
            input_desktop=False,
        )


@_windows
def test_store_listing_feed(logged_in_app, listing_dir):
    """The feed: posts from the user's own nest, Bluesky, the Fediverse and Nostr."""
    app = logged_in_app
    _require_capture(app.driver)
    posts = _feed_posts(int(time.time() * 1000))
    assert app.feed.seed_posts(posts) == len(posts), (
        f"the feed did not hold the {len(posts)} injected posts: "
        f"{app.driver.diagnose('post-card')}"
    )
    _capture(app.driver, listing_dir, "1-feed")


PEER = "lena@example.com"


@_windows
def test_store_listing_conversation(logged_in_app, listing_dir):
    """Conversations: an open chat, with other chats and an email in the list."""
    app = logged_in_app
    _require_capture(app.driver)
    conv = app.conversations
    conv.inject_inbound_for_test(
        rail="Smtp", sender="events@library.example.org",
        subject="Late opening on Thursdays",
        body="From next week the library stays open until nine on Thursdays.",
    )
    conv.inject_inbound_for_test(
        rail="FaunaMls", sender="olav@example.org",
        body="Chapter four was quite the turn. Save your thoughts for Tuesday!",
    )
    conv.inject_and_open_thread(
        rail="FaunaMls", sender=PEER,
        body="Are we still on for the hike on Saturday?",
    )
    # Inbound only: the seam's forced-own message keeps the peer as its sender
    # (`seed_own_message`'s docstring), so an "own" reply would show the peer's name.
    conv.inject_inbound_for_test(
        rail="FaunaMls", sender=PEER,
        body="I will bring the thermos and the map. Meet at the trailhead at nine?",
    )
    wait_until(
        lambda: app.driver.count("dm-message-text") >= 2,
        budgets.UI_SETTLE_S,
        diagnose=lambda: app.driver.diagnose("dm-message-text"),
    )
    _capture(app.driver, listing_dir, "2-conversation")


# --- iOS: the App Store's two display classes ------------------------------


def _ios_listing_dir(request, display_class) -> Path:
    root = request.config.getoption("--store-listing-out")
    if root:
        return Path(root) / "ios" / display_class.display_type
    return store_listing.APP_STORE_IMAGES / display_class.display_type


def _capture_ios(driver, out_dir: Path, display_class, slug: str) -> Path:
    """The device's screen as `<out_dir>/<NN>-<slug>.png`, checked against the
    pixel sizes App Store Connect accepts for the class."""
    name = store_listing.shot_name(slug)
    shot = driver.capture_window(f"store-listing-{display_class.display_type}-{name}", 0, 0)
    assert shot["settled"], (
        f"{display_class.display_type}/{name}: two consecutive frames never agreed "
        f"within the driver's deadline — not keeping a mid-animation image"
    )
    size = (shot["width"], shot["height"])
    assert size in display_class.accepted_px, (
        f"{display_class.display_type}/{name}: {size[0]}x{size[1]} px is not a size "
        f"App Store Connect takes for the class {display_class.accepted_px} — "
        f"the device {display_class.device_name!r} has another screen"
    )
    out_dir.mkdir(parents=True, exist_ok=True)
    kept = out_dir / f"{name}.png"
    shutil.copyfile(shot["path"], kept)
    return kept


#: The folders the listing's folders and backups shots show, each with the
#: files recorded into it. Invented names and contents only.
_LISTING_FOLDERS = {
    "Photos": ("harbour-at-dawn.jpg", "cabin-roof.jpg", "garden-in-may.jpg"),
    "Recipes": ("rye-sourdough.md", "fish-soup.md", "cardamom-buns.md"),
    "Documents": ("ferry-timetable.pdf", "reading-list.txt"),
}
_BACKUP_FOLDER = "Photos"

#: The events the events shot lists: (summary, days ahead, start hour, end hour).
_LISTING_CALENDAR = "Home"
_LISTING_EVENTS = (
    ("Garden clean-up", 2, 10, 12),
    ("Reading group", 4, 18, 20),
    ("Early ferry to the island", 6, 6, 8),
    ("Cabin weekend", 9, 9, 17),
)


def _seed_folder_files(nest_instance, user, folder: str, names) -> int:
    """Create `folder` owned by `user`, record one byte-servable file per name
    into it from one registered device, snapshot it, and return the snapshot's
    id. Fixture setup (testing convention 8): the shots show what a synced
    folder and its backup look like, not how they were made."""
    from nacl.signing import SigningKey

    from common.auth import (
        _resolve_base,
        create_folder_snapshot,
        mint_token_via_handshake,
        sync_changes_record,
        sync_register,
        upload_single_chunk_manifest,
        user_create_folder,
    )

    port = nest_instance["port"]
    secret_hex = user["signing_key"].encode().hex()
    user_create_folder(port, folder, secret_key=secret_hex)
    base, ssl_ctx = _resolve_base(port, None)
    token = mint_token_via_handshake(base, SigningKey(bytes.fromhex(secret_hex)))
    device_id = secrets.token_hex(32)
    sync_register(port, secret_key=secret_hex, device_id=device_id)
    for name in names:
        data = f"{folder}/{name}: fixture content for the store listing.\n".encode() * 64
        manifest = upload_single_chunk_manifest(base, token, data, ssl_ctx)
        sync_changes_record(
            port, secret_key=secret_hex, folder=folder, device_id=device_id,
            path=name, manifest_hash=manifest, size_bytes=len(data),
        )
    reply = create_folder_snapshot(port, folder, secret_key=secret_hex, device_id=device_id)
    assert reply.get("file_count", 0) == len(names), (
        f"the {folder!r} snapshot captured {reply.get('file_count')} files, "
        f"not the {len(names)} recorded: {reply}"
    )
    return reply["id"]


@pytest.fixture(scope="module")
def listing_folders(nest_instance, test_user) -> dict[str, int]:
    """The listing's folders, seeded once for both display classes (a folder's
    name is unique on the nest): `{folder: snapshot id}`."""
    return {
        folder: _seed_folder_files(nest_instance, test_user, folder, names)
        for folder, names in _LISTING_FOLDERS.items()
    }


def _at(days_ahead: int, hour: int) -> str:
    """`YYYY-MM-DDTHH:MM`, `days_ahead` days from now — never in the past."""
    dt = datetime.now() + timedelta(days=days_ahead)
    return dt.replace(hour=hour, minute=0, second=0, microsecond=0).strftime("%Y-%m-%dT%H:%M")


def _shoot_listing_subjects(app, shoot, listing_folders: dict[str, int]) -> None:
    """Bring the app onto each of the listing's eight in-app subjects in order —
    the feed, its rules, the conversations list, an open conversation, a mail
    thread, the events agenda, the folders page and a backup snapshot's files —
    and call `shoot(slug)` on each. One walk for every store's shots, so the App
    Store and Play listings show the same app the same way."""
    posts = _feed_posts(int(time.time() * 1000))
    assert app.feed.seed_posts(posts) == len(posts), (
        f"the feed did not hold the {len(posts)} injected posts: "
        f"{app.driver.diagnose('post-card')}"
    )
    # The image may not show more than the app does: every card must paint
    # its author's name itself, the bridged Bluesky one included.
    for i, post in enumerate(posts):
        wanted = post["author_display"]["display_name"]
        wait_until(
            lambda i=i, wanted=wanted: wanted in app.feed.post_author(i),
            budgets.UI_SETTLE_S,
            diagnose=lambda i=i: (
                f"card {i} ({posts[i]['source']}) paints author "
                f"{app.feed.post_author(i)!r}: {app.driver.diagnose('post-card')}"),
        )
    # One post per network on screen: the fourth card brought whole above the
    # bottom edge (the composer scrolls up out of the way on the phone class).
    reached = app.driver.scroll_to_bottom_fraction("post-card", 1.0, index=3)
    assert reached >= 0.99, (
        f"the fourth feed card shows {reached:.2f} of itself, not whole: "
        f"{app.driver.diagnose('post-card')}"
    )
    shoot("feed")

    # The feed's rules: the create-feed form with two rules staged. Never
    # submitted — the shot shows the form, and the next display class opens it
    # afresh on its own device.
    feed = app.feed
    app.driver.click("feed-create-feed-button")
    app.driver.wait_for("feed-create-feed-name")
    app.driver.clear_and_type("feed-create-feed-name", "Around the harbour")
    feed._stage_rule("BodyContains", "ferry, harbour, garden")
    feed._stage_rule("LabelBelow", "spam", threshold="3")
    shoot("feed-rules")
    feed.close_create_feed_form()

    conv = app.conversations
    conv.inject_inbound_for_test(
        rail="FaunaMls", sender="olav@example.org",
        body="Chapter four was quite the turn. Save your thoughts for Tuesday!",
    )
    conv.inject_inbound_for_test(
        rail="FaunaMls", sender=PEER,
        body="Are we still on for the hike on Saturday?",
    )
    # A group of people who are in no one-to-one thread here, so no inbound
    # above merges into it.
    group_id = conv.create_mls_group(
        ["tove@example.org", "kit@example.net", "juniper@example.net"])
    assert group_id, (
        f"the group thread was not created: {app.driver.diagnose('conversation-item')}"
    )
    conv.rename_thread("Cabin weekend")
    wait_until(
        lambda: any(t.thread_id == group_id and t.label == "Cabin weekend"
                    for t in conv.list_threads()),
        budgets.UI_SETTLE_S,
        diagnose=lambda: app.driver.diagnose("conversation-item"),
    )
    app.driver.navigate_to("conversations")
    wait_until(
        lambda: len(conv.list_threads()) >= 3,
        budgets.UI_SETTLE_S,
        diagnose=lambda: app.driver.diagnose("conversation-item"),
    )
    shoot("conversations")

    conv.inject_and_open_thread(
        rail="FaunaMls", sender=PEER,
        body="I will bring the thermos and the map. Meet at the trailhead at nine?",
    )
    wait_until(
        lambda: app.driver.count("dm-message-text") >= 2,
        budgets.UI_SETTLE_S,
        diagnose=lambda: app.driver.diagnose("dm-message-text"),
    )
    shoot("conversation")

    conv.inject_and_open_thread(
        rail="Smtp", sender="events@library.example.org",
        subject="Late opening on Thursdays",
        body="From next week the library stays open until nine on Thursdays. "
             "The reading room keeps its usual hours.",
    )
    wait_until(
        lambda: app.driver.count("dm-message-text") >= 1,
        budgets.UI_SETTLE_S,
        diagnose=lambda: app.driver.diagnose("dm-message-text"),
    )
    shoot("mail")

    # Events: the encrypted calendar store needs the actor's mail key (the
    # `calendar_backend` precondition, taken on this device). The calendar and
    # its events live on the nest, so the second display class finds them.
    app.mail_settings.navigate()
    app.mail_settings.ensure_mail_enabled()
    ev = app.events
    ev.navigate()
    if _LISTING_CALENDAR not in ev.calendar_names():
        ev.create_calendar(_LISTING_CALENDAR)
    ev.select_calendar(_LISTING_CALENDAR)
    listed = set(ev.event_summaries())
    for summary, days, start, end in _LISTING_EVENTS:
        if summary not in listed:
            ev.create_event(summary=summary, start=_at(days, start), end=_at(days, end))
    wanted = {summary for summary, *_ in _LISTING_EVENTS}
    shown = ev.wait_for_listed(wanted)
    assert wanted <= set(shown), (
        f"the agenda never listed every fixture event: missing "
        f"{sorted(wanted - set(shown))}, shown {shown}"
    )
    shoot("events")

    backups = app.backups
    backups.navigate_folders()
    for folder in _LISTING_FOLDERS:
        backups.wait_for_folder_row(folder)
    shoot("folders")

    backups.navigate()
    backups.select_folder(_BACKUP_FOLDER)
    row = backups.wait_for_snapshot_row(listing_folders[_BACKUP_FOLDER])
    backups.open_snapshot(index=row)
    backups.wait_for_snapshot_files(min_count=len(_LISTING_FOLDERS[_BACKUP_FOLDER]))
    shoot("backups")


@_ios
@pytest.mark.parametrize(
    "display_class", store_listing.DISPLAY_CLASSES, ids=lambda c: c.display_type)
def test_store_listing_app_store(request, display_class, store_listing_ios_app, listing_folders):
    """The App Store shots of one display class, in subject order: the feed,
    its rules, the conversations list, an open conversation, a mail thread,
    the events agenda, the folders page and a backup snapshot's files."""
    app = store_listing_ios_app
    app_surface.require_surface(app.driver, "window-capture")
    out_dir = _ios_listing_dir(request, display_class)
    _shoot_listing_subjects(
        app, lambda slug: _capture_ios(app.driver, out_dir, display_class, slug),
        listing_folders)


# --- Android: Google Play's phone and tablet types --------------------------


def _play_listing_dir(request, play_class) -> Path:
    root = request.config.getoption("--store-listing-out")
    if root:
        return Path(root) / "android" / play_class.image_type
    return store_listing.PLAY_IMAGES / play_class.image_type


def _capture_play(driver, out_dir: Path, play_class, slug: str) -> Path:
    """The emulator's screen as `<out_dir>/<NN>-<slug>.png`, checked against the
    profile it was taken at and Play's bounds for the type."""
    name = store_listing.shot_name(slug)
    shot = driver.capture_window(f"store-listing-{play_class.image_type}-{name}", 0, 0)
    assert shot["settled"], (
        f"{play_class.image_type}/{name}: two consecutive frames never agreed "
        f"within the driver's deadline — not keeping a mid-animation image"
    )
    size = (shot["width"], shot["height"])
    assert size == (play_class.width_px, play_class.height_px), (
        f"{play_class.image_type}/{name}: the capture is {size[0]}x{size[1]} px, not the "
        f"profile's {play_class.width_px}x{play_class.height_px} — `wm size` did not reach "
        f"the screencap"
    )
    assert store_listing.play_size_ok(play_class, size), (
        f"{play_class.image_type}/{name}: {size[0]}x{size[1]} px is outside Play's bounds"
    )
    out_dir.mkdir(parents=True, exist_ok=True)
    kept = out_dir / f"{name}.png"
    shutil.copyfile(shot["path"], kept)
    assert kept.stat().st_size <= store_listing.PLAY_MAX_BYTES, (
        f"{play_class.image_type}/{name}: {kept.stat().st_size} bytes is over Play's 8 MB")
    return kept


@_android
@pytest.mark.parametrize(
    "play_class", store_listing.PLAY_CLASSES, ids=lambda c: c.image_type)
def test_store_listing_play(request, play_class, logged_in_app, listing_folders):
    """The Play shots of one image type, in subject order — the App Store's
    eight in-app subjects, on the emulator presented as a phone, a 7-inch or a
    10-inch tablet (`helpers/store_listing.PLAY_CLASSES`). The run drives the
    drivable store-no-payments build (`conftest._android_store_listing_run`),
    the Play upload's render conditions over debug plumbing."""
    app = logged_in_app
    app_surface.require_surface(app.driver, "window-capture")
    out_dir = _play_listing_dir(request, play_class)
    app.driver.set_display_profile(play_class.width_px, play_class.height_px, play_class.density)
    try:
        _shoot_listing_subjects(
            app, lambda slug: _capture_play(app.driver, out_dir, play_class, slug),
            listing_folders)
    finally:
        app.driver.reset_display_profile()


#: The folder the Files-app shot opens inside Fauna's location, and the files it
#: lists. Invented names only.
_FILES_APP_SET = "Home"
_FILES_APP_DIR = "Photos"
_FILES_APP_FILES = (
    "harbour-at-dawn.jpg", "cabin-roof.jpg", "garden-in-may.jpg",
    "ferry-timetable.pdf", "reading-list.txt",
)


@_ios
@pytest.mark.ios_file_provider_app
@pytest.mark.parametrize(
    "display_class", store_listing.DISPLAY_CLASSES, ids=lambda c: c.display_type)
def test_store_listing_app_store_files_app(request, display_class, store_listing_ios_app,
                                            nest_instance):
    """The ninth App Store shot: the system Files app open on a folder in
    Fauna's location, listing fixture files that are not downloaded.

    The seat installs the app that embeds the File Provider extension
    (`ios_file_provider_app`): the SPM bundle the other shots run has no appex,
    and the shipping archive embeds it (`test_ios_archive.py`). In a
    `--store-listing` run that app is compiled under the store excisions too
    (`conftest._build_ios_fp_app`). Nothing Fauna draws is in the shot: the Files
    app paints the folder, the names and the location's name.

    The extension is provisioned and a set's domain registered always-enabled
    through the DEBUG `FileProviderTestCLI`, as the File Provider suites do
    (fixture setup, convention 8). The Files app is brought onto the folder by
    opening the folder's replica path as a `shareddocuments://` URL, with the
    app already running. Measured 2026-11-23: on an app that is not running the
    URL only launches it onto its own landing page; a FILE's URL may open the
    file in a preview instead of its folder; the domain root's path lands on
    "On My iPhone". So the shot is kept only once the settled screen has left
    the landing frame, and every fixture file is checked still dataless after
    it: a preview would have downloaded the one it showed."""
    import blake3

    import fauna_ffi
    from clients.ws_rpc_admin_client import WsRpcAdminClient
    from common.auth import create_actor_and_register
    from tests.platform.ios.test_file_provider_eviction import (
        _dataless,
        _extension_diagnostics,
        _fauna,
        _register,
        _replica,
        _sim,
    )
    from tests.platform.macos.test_file_provider_read_path import (
        _BACKUP_KEY_CONTEXT,
        _CONVERGENT_CHUNK_CONTEXT,
        _post_bytes,
    )

    app = store_listing_ios_app
    app_surface.require_surface(app.driver, "window-capture")
    out_dir = _ios_listing_dir(request, display_class)
    udid = app.driver._launch_config["udid"]
    url, port = nest_instance["url"], nest_instance["port"]
    rels = [f"{_FILES_APP_DIR}/{name}" for name in _FILES_APP_FILES]

    owner = create_actor_and_register(
        port, admin_signing_key=nest_instance["admin"]["signing_key"])
    seed = bytes(owner["signing_key"])
    backup_key = blake3.blake3(seed, derive_key_context=_BACKUP_KEY_CONTEXT).digest()
    content_key = blake3.blake3(backup_key, derive_key_context=_CONVERGENT_CHUNK_CONTEXT).digest()
    device_id = secrets.token_bytes(32)
    # The extension keys the set's custody as the enrolled machine it is a
    # process of, so the principal is enrolled before the set is born.
    writer_secret, device_authorization = fauna_ffi.harness_machine_principal(url, seed)
    with WsRpcAdminClient(url, actor_id=owner["actor_id_bytes"], signing_key=seed) as ws:
        created = fauna_ffi.harness_create_set(url, seed, {"name": _FILES_APP_SET})
        folder_ref = f"local:{created['id']}"
        ws.call("fauna.sync.register",
                {"device_id": device_id.hex(), "label": "fp-ext", "capabilities": "read,write"})
    for rel in rels:
        data = f"{rel}: fixture content for the store listing.\n".encode() * 64
        manifest_bytes, chunks = fauna_ffi.seal_folder_file(data, content_key)
        for store_key, body in chunks:
            assert _post_bytes(port, "/api/v1/chunks", owner["token"], body) == store_key.hex()
        manifest_hash = _post_bytes(port, "/api/v1/manifests", owner["token"], manifest_bytes)
        fauna_ffi.harness_record_change(url, seed, {
            "folder": _FILES_APP_SET, "device_id": device_id.hex(), "path": rel,
            "path_sealed": fauna_ffi.seal_path(seed, rel), "manifest_hash": manifest_hash,
            "size_bytes": len(data), "change_type": "create",
        })

    assert "provision OK" in _fauna(
        udid, "provision", url, owner["actor_id_bytes"].hex(), device_id.hex(),
        "fp-ext", backup_key.hex(), owner["token"],
        writer_secret.hex(), device_authorization.hex(),
    )
    _register(udid, folder_ref, _FILES_APP_SET)
    try:
        cloud = (Path.home() / "Library/Developer/CoreSimulator/Devices" / udid
                 / "data/Library/CloudStorage")
        roots = sorted(cloud.glob("*")) if cloud.exists() else []
        assert len(roots) == 1, (
            f"expected the one registered domain's replica under {cloud}, found {roots}\n"
            f"{_extension_diagnostics(udid)}"
        )
        launched = _sim("launch", udid, "com.apple.DocumentsApp")
        assert launched.returncode == 0, f"simctl launch of the Files app failed: {launched.stderr}"

        def settled_frame(tag: str) -> bytes | None:
            shot = app.driver.capture_window(f"files-app-{tag}", 0, 0)
            return Path(shot["path"]).read_bytes() if shot["settled"] else None

        frames: list[bytes | None] = []
        wait_until(lambda: frames.append(settled_frame("landing")) or frames[-1] is not None,
                   budgets.UI_SETTLE_S, diagnose=lambda: "the Files app never settled")
        landing = frames[-1]
        opened = _sim("openurl", udid, f"shareddocuments://{roots[0] / _FILES_APP_DIR}")
        assert opened.returncode == 0, f"simctl openurl failed: {opened.stderr}"

        def present() -> list[str]:
            return [rel for rel in rels if _replica(udid, rel) is not None]

        # Listed: the screen left the landing frame, and every fixture file has
        # its replica entry (a dataless placeholder).
        wait_until(
            lambda: len(present()) == len(rels)
            and (frame := settled_frame("location")) is not None and frame != landing,
            budgets.FILES_APP_LISTING_S,
            diagnose=lambda: (
                f"the Files app did not reach the folder: replica entries {present()} of "
                f"{rels}, screen still the landing frame or unsettled\n"
                f"{_extension_diagnostics(udid)}"
            ),
        )
        _capture_ios(app.driver, out_dir, display_class, "files-app")
        opened_bodies = [rel for rel in rels if not _dataless(_replica(udid, rel))]
        assert not opened_bodies, (
            f"{opened_bodies} were downloaded: the Files app opened a file instead of "
            f"listing the folder, and the kept shot shows that"
        )
    finally:
        _fauna(udid, "remove", folder_ref, _FILES_APP_SET)
        _fauna(udid, "revoke")
