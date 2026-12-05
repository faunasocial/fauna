"""The App Store listing's screenshot classes — one table, read by the capture
(`tests/store_listing/test_store_listing_screenshots.py`) and by the tier_1 pin
on the kept images (`tests/test_store_listing_image_sizes.py`).

The leg that sends the images takes one directory per App Store Connect display
type under `installer/store-texts/app-store/images/` and needs an iPhone and an
iPad set (`docs/goal/architecture/installers/store-review.md` § The store legs,
*The App Store's public arm*, item 3; `scripts/asc/store-leg.swift`'s input
check). The listing names the two classes the console requires for an app that
runs on both: iPhone 6.9-inch and iPad 13-inch.

Google Play's three screenshot types live here too (`PLAY_CLASSES`), read by the
Android capture and by its tier_1 pin (`tests/test_store_listing_play_images.py`).

Pure: no harness imports, so a tier_1 test reads it with no driver.
"""
from __future__ import annotations

import struct
from dataclasses import dataclass
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]

#: Where the App Store leg reads the screenshots from — one sub-directory per
#: display type, the files sent in file-name order.
APP_STORE_IMAGES = REPO / "installer" / "store-texts" / "app-store" / "images"


@dataclass(frozen=True)
class DisplayClass:
    #: App Store Connect's `screenshotDisplayType` — the directory's name.
    display_type: str
    #: The simulator device type the class is captured on.
    device_name: str
    #: The portrait pixel sizes App Store Connect accepts for the class (Apple's
    #: "Screenshot specifications"); the device's own screen is one of them.
    accepted_px: tuple[tuple[int, int], ...]


#: iPhone 6.9-inch is App Store Connect's `APP_IPHONE_67` set (it takes the
#: 6.9-inch sizes); iPad 13-inch is `APP_IPAD_PRO_3GEN_129`. The devices: the
#: 6.9-inch iPhone and the 13-inch iPad Pro of the pinned simulator runtime, whose
#: screens are 1320 × 2868 and 2064 × 2752.
DISPLAY_CLASSES = (
    DisplayClass("APP_IPHONE_67", "iPhone 17 Pro Max",
                 ((1320, 2868), (1290, 2796), (1260, 2736))),
    DisplayClass("APP_IPAD_PRO_3GEN_129", "iPad Pro 13-inch (M5)",
                 ((2064, 2752), (2048, 2732))),
)

BY_DISPLAY_TYPE = {c.display_type: c for c in DISPLAY_CLASSES}

#: App Store Connect takes one to ten screenshots per set.
MAX_PER_SET = 10

#: The listing's subjects, in order — the file-name stem of each shot is
#: `<NN>-<slug>` (`01-feed`), so file-name order is subject order.
SUBJECTS = (
    "feed", "feed-rules", "conversations", "conversation", "mail",
    "events", "folders", "backups", "files-app",
)


def shot_name(slug: str) -> str:
    """`01-feed` for `feed` — the subject's number in the listing's order."""
    return f"{SUBJECTS.index(slug) + 1:02d}-{slug}"


def png_size(path: Path) -> tuple[int, int]:
    """The (width, height) of a PNG, read from its IHDR chunk."""
    head = path.read_bytes()[:24]
    if head[:8] != b"\x89PNG\r\n\x1a\n" or head[12:16] != b"IHDR":
        raise ValueError(f"{path} is not a PNG")
    return struct.unpack(">II", head[16:24])


def png_color_type(path: Path) -> int:
    """The PNG's IHDR colour type (2 is RGB, 6 is RGBA)."""
    head = path.read_bytes()[:26]
    if head[:8] != b"\x89PNG\r\n\x1a\n" or head[12:16] != b"IHDR":
        raise ValueError(f"{path} is not a PNG")
    return head[25]


# --- Google Play -----------------------------------------------------------

#: Where the Play leg reads the screenshots from — one sub-directory per image
#: type (`scripts/store-leg-play.py`'s `IMAGE_TYPES`), sent in file-name order.
PLAY_IMAGES = REPO / "installer" / "store-texts" / "play" / "images"

#: The Play listing's subjects, in order: the App Store's less the Files app,
#: an iOS system app. Named as the App Store's (`shot_name`), so one
#: subject carries one name in both stores.
PLAY_SUBJECTS = SUBJECTS[:8]

#: Play takes two to eight phone screenshots and up to eight per tablet type
#: (`scripts/store-leg-play.py`'s `IMAGE_COUNTS`).
PLAY_COUNTS = {"phoneScreenshots": (2, 8), "sevenInchScreenshots": (0, 8),
               "tenInchScreenshots": (0, 8)}

#: The long side at most twice the short — the older and stricter of the two
#: ratios Play's help has stated (the current text says 2.3), so a kept image
#: passes either.
PLAY_MAX_ASPECT = 2.0
#: A 24-bit PNG (no alpha) or a JPEG, at most 8 MB.
PLAY_MAX_BYTES = 8 * 1024 * 1024


@dataclass(frozen=True)
class PlayClass:
    #: The Play image type — the directory's name.
    image_type: str
    #: The emulator display the class is captured on: portrait pixels and the
    #: density, set with `wm size` / `wm density` on the one AVD. The smallest
    #: width in dp (`min(px) * 160 / density`) is what lays the app out as a
    #: phone, a 7-inch tablet (sw600dp and up) or a 10-inch one (sw720dp and up).
    width_px: int
    height_px: int
    density: int
    #: Play's shortest accepted side for the type, read 2026-11-22 from Play
    #: Console Help (the preview-assets answer): 320 px for a phone screenshot,
    #: 1080 px for a tablet one; every side at most 3840 px.
    min_side: int
    max_side: int = 3840

    @property
    def smallest_width_dp(self) -> float:
        return min(self.width_px, self.height_px) * 160 / self.density


PLAY_CLASSES = (
    PlayClass("phoneScreenshots", 1080, 1920, 420, min_side=320),
    PlayClass("sevenInchScreenshots", 1080, 1920, 280, min_side=1080),
    PlayClass("tenInchScreenshots", 1440, 2560, 320, min_side=1080),
)

PLAY_BY_TYPE = {c.image_type: c for c in PLAY_CLASSES}


def play_size_ok(cls: PlayClass, size: tuple[int, int]) -> bool:
    """Whether a `size` (width, height) is one Play takes for `cls`."""
    short, long_ = sorted(size)
    return cls.min_side <= short and long_ <= cls.max_side and long_ <= PLAY_MAX_ASPECT * short
