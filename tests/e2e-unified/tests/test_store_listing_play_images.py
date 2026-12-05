"""The Play screenshots in the tree fit what the Play leg sends them as.

`installer/store-texts/play/images/<type>/` is read by the Play leg's public arm
(`docs/goal/architecture/installers/store-review.md` § The store legs, *Google
Play's public arm*; `scripts/store-leg-play.py`'s `IMAGE_TYPES` and
`IMAGE_COUNTS`): each directory an image type, its images sent in file-name
order. Play refuses an image outside its pixel bounds or with an alpha channel,
so a wrong image fails the release's leg, late; this pin fails it at once. The
images are written by `just e2e-store-listing-screenshots --app android`
(`tests/store_listing/test_store_listing_screenshots.py::test_store_listing_play`).

Also pinned here, with no device: the capture's profiles lay the app out as the
type they stand for, and the driver's re-encoding of a raw `screencap` frame is
a 24-bit PNG of the frame's own size.
"""
from __future__ import annotations

import importlib.util
import re
import struct
import sys
import zlib
from pathlib import Path

import pytest

from helpers import store_listing

pytestmark = pytest.mark.tier_1

_NAME = re.compile(r"^(\d\d)-([a-z-]+)\.png$")
_SCREENSHOT_TYPES = tuple(c.image_type for c in store_listing.PLAY_CLASSES)


def _load_play_leg():
    # The leg imports its siblings (`_play_api`, …): `scripts/` is on the path for
    # the load only, so no later `import conftest` resolves to that directory's own.
    scripts = str(store_listing.REPO / "scripts")
    added = scripts not in sys.path
    if added:
        sys.path.insert(0, scripts)
    try:
        spec = importlib.util.spec_from_file_location(
            "store_leg_play_row_pin", Path(scripts) / "store-leg-play.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
    finally:
        if added:
            sys.path.remove(scripts)
    return module


def _sets() -> dict[str, list[Path]]:
    root = store_listing.PLAY_IMAGES
    return {
        kind: sorted(p for p in (root / kind).iterdir() if not p.name.startswith("."))
        for kind in _SCREENSHOT_TYPES if (root / kind).is_dir()
    }


def test_the_classes_and_counts_are_the_play_legs():
    """The capture writes exactly the leg's three screenshot types, under the
    counts the leg checks."""
    try:
        leg = _load_play_leg()
    except ImportError as exc:  # the leg's own third-party imports
        pytest.skip(f"scripts/store-leg-play.py does not import here: {exc}")
    assert set(_SCREENSHOT_TYPES) == set(leg.IMAGE_TYPES) - {"icon", "featureGraphic"}
    for kind in _SCREENSHOT_TYPES:
        assert store_listing.PLAY_COUNTS[kind] == leg.IMAGE_COUNTS[kind], kind
    assert len(store_listing.PLAY_SUBJECTS) <= min(
        most for _least, most in store_listing.PLAY_COUNTS.values())


def test_each_profile_lays_the_app_out_as_its_type():
    """A phone is under sw600dp, a 7-inch tablet at sw600dp or more, a 10-inch
    one at sw720dp or more — Android's own size buckets — and every profile's
    own pixel size is one Play takes for its type."""
    by = store_listing.PLAY_BY_TYPE
    assert by["phoneScreenshots"].smallest_width_dp < 600
    assert 600 <= by["sevenInchScreenshots"].smallest_width_dp < 720
    assert by["tenInchScreenshots"].smallest_width_dp >= 720
    for cls in store_listing.PLAY_CLASSES:
        assert store_listing.play_size_ok(cls, (cls.width_px, cls.height_px)), cls
        assert cls.height_px > cls.width_px, f"{cls.image_type}: Play's tablet shots are portrait"


def test_every_image_is_named_by_its_subject_sized_and_without_alpha():
    for kind, files in _sets().items():
        cls = store_listing.PLAY_BY_TYPE[kind]
        least, most = store_listing.PLAY_COUNTS[kind]
        assert least <= len(files) <= most, (kind, len(files))
        for f in files:
            m = _NAME.match(f.name)
            assert m, f"{kind}/{f.name} is not named <NN>-<subject>.png"
            assert m.group(2) in store_listing.PLAY_SUBJECTS, (
                f"{kind}/{f.name}: not a subject of the Play listing {store_listing.PLAY_SUBJECTS}")
            assert f.name == store_listing.shot_name(m.group(2)) + ".png", (
                f"{kind}/{f.name}: the number is not the subject's place in the listing's order")
            size = store_listing.png_size(f)
            assert store_listing.play_size_ok(cls, size), (
                f"{kind}/{f.name} is {size[0]}x{size[1]} px, outside Play's bounds for the type")
            assert store_listing.png_color_type(f) == 2, (
                f"{kind}/{f.name} is not a 24-bit RGB PNG: Play refuses an alpha channel")
            assert f.stat().st_size <= store_listing.PLAY_MAX_BYTES, f"{kind}/{f.name} is over 8 MB"


def test_the_types_hold_the_same_subjects():
    """One product on every device: the phone and tablet sets show the same
    subjects, so no set's order drifts from another's."""
    names = {k: [f.name for f in files] for k, files in _sets().items()}
    assert len({tuple(v) for v in names.values()}) <= 1, names


def _decode_png(png: bytes) -> tuple[int, int, int, bytes]:
    assert png[:8] == b"\x89PNG\r\n\x1a\n"
    pos, idat, ihdr = 8, b"", None
    while pos < len(png):
        (length,) = struct.unpack(">I", png[pos:pos + 4])
        kind, body = png[pos + 4:pos + 8], png[pos + 8:pos + 8 + length]
        (crc,) = struct.unpack(">I", png[pos + 8 + length:pos + 12 + length])
        assert crc == zlib.crc32(kind + body) & 0xFFFFFFFF, kind
        if kind == b"IHDR":
            ihdr = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
        pos += 12 + length
    width, height, depth, colour = ihdr[0], ihdr[1], ihdr[2], ihdr[3]
    assert depth == 8
    return width, height, colour, zlib.decompress(idat)


@pytest.mark.parametrize("header_len", [12, 16], ids=["pre-p-header", "colourspace-header"])
def test_a_raw_screencap_frame_becomes_an_rgb_png_of_its_size(header_len):
    from drivers.android import screencap_to_png

    width, height = 3, 2
    pixels = bytes(
        v for i in range(width * height) for v in (i * 10, i * 10 + 1, i * 10 + 2, 0x7F))
    header = struct.pack("<III", width, height, 1) + b"\x00" * (header_len - 12)
    png, w, h = screencap_to_png(header + pixels)
    assert (w, h) == (width, height)
    dw, dh, colour, rows = _decode_png(png)
    assert (dw, dh, colour) == (width, height, 2)
    stride = width * 3
    for y in range(height):
        row = rows[y * (stride + 1):(y + 1) * (stride + 1)]
        assert row[0] == 0
        for x in range(width):
            i = y * width + x
            assert tuple(row[1 + x * 3:4 + x * 3]) == (i * 10, i * 10 + 1, i * 10 + 2)


def test_a_frame_that_is_not_rgba_8888_is_refused():
    from drivers.android import screencap_to_png

    with pytest.raises(ValueError, match="not RGBA"):
        screencap_to_png(struct.pack("<III", 2, 2, 4) + b"\x00" * 8)
    with pytest.raises(ValueError, match="not RGBA"):
        screencap_to_png(struct.pack("<III", 2, 2, 1) + b"\x00" * 9)


def test_a_store_listing_run_drives_the_drivable_store_no_payments_build(monkeypatch):
    """`--store-listing --app android` builds, launches and instruments the
    `storeNoPaymentsDebug` twin of the Play upload; the kids column keeps its own."""
    import conftest
    from helpers import android_device

    calls: list[str] = []
    monkeypatch.setattr(conftest, "_build_via_just", lambda recipe, why: calls.append(recipe))
    monkeypatch.setattr(conftest, "_store_listing_run", lambda: True)
    monkeypatch.setattr(conftest, "get_available_apps", lambda: ["android"])
    conftest._build_app_via_just("android")
    assert calls == ["android-store-no-payments-debug"]
    assert conftest._android_apk_path("android") == android_device.STORE_LISTING_APK
    facts = android_device.run_launch_facts("/repo", "android", store_listing=True)
    assert facts["test_apk"] == "/repo/" + android_device.STORE_LISTING_TEST_APK

    monkeypatch.setattr(conftest, "get_available_apps", lambda: ["android-kids"])
    assert conftest._android_recipe("android-kids") == "android-kids-debug"
    assert conftest._android_apk_path("android-kids") == conftest.APP_PATHS["android-kids"]

    monkeypatch.setattr(conftest, "_store_listing_run", lambda: False)
    monkeypatch.setattr(conftest, "get_available_apps", lambda: ["android"])
    assert conftest._android_recipe("android") == "android-debug"
    assert conftest._android_apk_path("android") == conftest.APP_PATHS["android"]


def test_the_drivable_build_type_has_the_play_builds_render_conditions():
    """`storeNoPaymentsDebug` is debug's plumbing with `storeNoPayments`'s
    conditions: no payments, the ceremony kept — so a listing image can never
    show a surface the Play upload does not have."""
    gradle = (store_listing.REPO / "apps" / "fauna-android" / "app" / "build.gradle.kts").read_text()

    def block(name: str) -> str:
        start = gradle.index(f'create("{name}") {{')
        return gradle[start:gradle.index("\n        }", start)]

    twin, shipped = block("storeNoPaymentsDebug"), block("storeNoPayments")
    assert 'initWith(getByName("debug"))' in twin
    for field in ("PAYMENTS", "P2P_SHARE", "KIDS"):
        want = re.search(rf'buildConfigField\("boolean", "{field}", "(\w+)"\)', shipped).group(1)
        got = re.search(rf'buildConfigField\("boolean", "{field}", "(\w+)"\)', twin).group(1)
        assert got == want, f"{field}: the twin says {got}, the Play upload {want}"
