"""Python ctypes wrapper around the native fauna_ffi library.

Provides the BARE-signed payload builders test helpers need to produce the
opaque payloads the nest's WS-RPC `fauna.posts.create` kind carries —
`build_post` and its siblings — matching what native apps build.

The cdylib is built on demand. linux/mac route every call through `just
e2e-ffi` (build-if-stale-gated — a ~50ms no-op on a warm tree, a real rebuild
only when `libs/` sources actually changed), which copies its
`--no-default-features --features labeler,e2e-harness` build into a harness-PRIVATE slot
(`target/<profile>/e2e-ffi/harness/`, the justfile's `e2e-ffi-slot`) rather
than the shared `target/<profile>/libfauna_ffi.*` every other host build of
fauna-ffi writes — reading that shared slot directly is how a `just
mail-bridge-ffi` build left behind was silently served stale after a
`libs/fauna-ffi/src/cabi.rs` change (measured 2026-09-25). Windows routes the same way through `just windows-ffi-test dev`
instead, loading the flavor-private slot `_windows-ffi-flavor` copies into —
the very build the `app[windows]` prebuild takes, so one build serves both.

Each builder wraps a C-ABI export in `libs/fauna-ffi/src/cabi.rs`. The whole
`cabi` module — the pure builders and the networked seed exports
(`harness_create_set`, `harness_record_change`, `harness_report_conflict`, and
the file writer `harness_sync_pass` — `src/cabi/harness.rs`) — exists only
under fauna-ffi's `e2e-harness` feature (test surface, e2e convention 15),
which the private slots above are built with. The matching
`argtypes` registrations live alongside the function below.
"""

from __future__ import annotations

import base64
import ctypes
import json
import os
import platform
import subprocess
import sys
from pathlib import Path

import cbor2


class _FfiBuffer(ctypes.Structure):
    _fields_ = [("data", ctypes.POINTER(ctypes.c_uint8)),
                ("len", ctypes.c_uint32)]


def _find_repo_root() -> Path:
    here = Path(__file__).resolve()
    for p in [here, *here.parents]:
        if (p / "Cargo.toml").exists() and (p / "libs" / "fauna-ffi").exists():
            return p
    raise RuntimeError("fauna repo root not found from " + str(here))


# The profile + private-slot path `just e2e-ffi` copies its cdylib into
# (`e2e-ffi-slot` in the justfile — the single source of truth; spelled here
# to match it, the same way the win branch below hardcodes
# `_windows-ffi-flavor`'s slot segments rather than shelling out to ask for
# them on every call). linux/mac only — win keeps its own scan below.
_E2E_FFI_PROFILE = "release"
_E2E_FFI_SLOT = f"{_E2E_FFI_PROFILE}/e2e-ffi/harness"


def _e2e_ffi_target_root(root: Path) -> Path:
    env_target = os.environ.get("CARGO_TARGET_DIR")
    return Path(env_target) if env_target else root / "target"


def _build_via_just_e2e_ffi(root: Path, fname: str) -> Path:
    """Route every linux/mac call through `just e2e-ffi` — build-if-stale
    gated (a ~50ms no-op on a warm tree, a real rebuild only when `libs/`
    sources actually changed) — instead of building once-if-absent and
    otherwise trusting whatever sits in the shared `target/<profile>/`
    fauna-ffi slot, the way `static_dir` calls `just web` on every call
    rather than only when the SPA bundle happens to be missing
    (build-system.md § Test fixtures).

    The shared slot is the ONE `target/<profile>/libfauna_ffi.*` every host
    build of fauna-ffi in the workspace writes (`mail-bridge-ffi`,
    `apple-ffi-host`, a bare `cargo build -p fauna-ffi`/`--workspace`), so
    reading it directly means whichever build ran last owns the file this
    loader serves — measured stale 2026-09-25: a
    `just mail-bridge-ffi` build left behind predated a
    `libs/fauna-ffi/src/cabi.rs` change, and four folder e2e tests silently
    ran the OLD fixture code against the NEW nest. `just e2e-ffi` copies its
    build into its OWN private slot instead (`e2e-ffi-slot`), which nothing
    else ever writes.
    """
    rc, tail = _run_build_recipe(["just", "e2e-ffi", _E2E_FFI_PROFILE], root)
    lib = _e2e_ffi_target_root(root) / _E2E_FFI_SLOT / fname
    if rc != 0 or not lib.exists():
        raise RuntimeError(
            f"`just e2e-ffi {_E2E_FFI_PROFILE}` (exit {rc}) did "
            f"not produce {lib}. Run it by hand and re-run.{tail}"
        )
    return lib


_BUILD_TAIL_LINES = 25


def _run_build_recipe(cmd: list[str], root: Path) -> tuple[int, str]:
    """Run a cdylib build recipe, echo its output, and return (exit code, its
    last `_BUILD_TAIL_LINES` lines formatted as a RuntimeError suffix).

    The first build happens when this module is IMPORTED — at module top of a
    dozen test files, so inside pytest's collection capture, which discards
    the output of an import that succeeds. A failed build still imports (the
    module falls back to `_UnavailableLib`), so a streamed recipe's own
    diagnosis vanished and the run log kept only "exit 1 … did not produce":
    measured on a whole tier_2/3 linux run, where one silent prebuild failure
    turned ~46 fauna-ffi tests red with its cause lost. The tail rides the
    exception instead, its lines kept at column 0 so a `[build-slot] ERROR: …
    slot freed within` or disk-exhaustion line still matches the merge-gate
    check's line-anchored INFRA_RE — the nightly parity gate classifies such a
    run INFRA, not RED (`merge-gate-catalog.md`, the 29th gate).
    """
    proc = subprocess.run(
        cmd, cwd=str(root), check=False,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        text=True, errors="replace",
    )
    out = proc.stdout or ""
    if out:
        sys.stdout.write(out)
        sys.stdout.flush()
    lines = out.rstrip("\n").splitlines()[-_BUILD_TAIL_LINES:]
    tail = ("\nIts output ends:\n" + "\n".join(lines)) if lines else ""
    return proc.returncode, tail


# The windows leg's flavor + profile: the SAME test-helpers debug build
# `windows-debug` (the `app[windows]` prebuild) takes as its prerequisite, so
# one build serves both and the prebuild of a run finds the gate fresh. Spelled
# to match `_windows-ffi-flavor`'s slot `target/<profile>/windows-ffi/<rid>/<flavor>/`.
_WINDOWS_FFI_PROFILE = "dev"
_WINDOWS_FFI_PROFILE_DIR = "debug"
_WINDOWS_FFI_FLAVOR = "test-helpers"


def _build_via_just_windows_ffi_test(root: Path) -> Path:
    """The windows twin of `_build_via_just_e2e_ffi`: route every call through
    `just windows-ffi-test dev` (build-if-stale gated — ~3 s warm, taking no
    build slot) and load the flavor-private slot it copies into.

    The loader used to scan for whatever dll sat in the slot and load it
    without a word — never building, never checking staleness — and that
    load happens at COLLECTION, because a dozen test modules import this one
    at module top. Two consequences: a stale dll silently ran old fixture
    code against a new nest, and the run's own `app[windows]` prebuild then
    had to copy the rebuilt dll over the one this process had mapped —
    `Device or resource busy`, every windows test errored (measured). Building first makes the mapped dll the fresh one,
    so the prebuild after it copies nothing (`scripts/win-stage-dll.sh`
    covers any other holder).

    The RID is the HOST's: a dll only loads into a process of its own
    architecture, so an arm64 python gets the default (arm64) build and an
    emulated x64 one the recipe's `x86_64-pc-windows-msvc` leg.
    """
    if platform.machine().lower() in ("arm64", "aarch64"):
        rid, target = "win-arm64", ""
    else:
        rid, target = "win-x64", "x86_64-pc-windows-msvc"
    cmd = ["just", "windows-ffi-test", _WINDOWS_FFI_PROFILE]
    if target:
        cmd.append(target)
    rc, tail = _run_build_recipe(cmd, root)
    lib = (root / "target" / _WINDOWS_FFI_PROFILE_DIR / "windows-ffi" / rid
           / _WINDOWS_FFI_FLAVOR / "fauna_ffi.dll")
    if rc != 0 or not lib.exists():
        raise RuntimeError(
            f"`{' '.join(cmd)}` (exit {rc}) did not produce {lib}. "
            f"Run it by hand (from Git Bash — `just` needs `sh`) and re-run.{tail}"
        )
    return lib


# A caller that only IMPORTS this module — the publish gate's
# `suite_collect_check`, collecting a fresh scratch copy where every build is
# cold (935 s on Windows, past that gate's 900 s ceiling) — sets this to skip the
# import-time build. The library then loads as `_UnavailableLib`, exactly the
# absent-cdylib path `_load_lib` already tolerates; it is opt-IN, so every
# ordinary run keeps the build-at-import the stale-dll fixes rely on.
_NO_BUILD_ENV = "FAUNA_E2E_FFI_NO_BUILD"

# A plan-only preflight (`just e2e-preflight --plan`, conftest's
# `PLAN_ONLY_ENV`) runs no test and must compile nothing and take no slot
# (e2e-warm-pass.md § The preflight). Its collection still imports this module,
# so it skips the import-time build exactly as `_NO_BUILD_ENV` does; the plan
# header reads the cdylib job's warmth through its own probe
# (`_ensure_fauna_ffi_built` under the probe marker). Measured 2026-11-08: the
# import-time build of a plan run took a real `build` grant and compiled the
# release cdylib for over an hour.
_PLAN_ONLY_ENV = "FAUNA_E2E_PLAN_ONLY"

# A process the test itself starts where no build tool is reachable — a
# docker box a `tests/platform/docker/` witness runs this module in, the
# host's interpreter borrowed through its loader — loads the library the
# host test already built, at the path this names, and builds nothing. The
# host test passes `LIBRARY_PATH` below, the library it loaded itself.
_LIBRARY_ENV = "FAUNA_E2E_FFI_LIBRARY"


def _find_cdylib() -> Path:
    if os.environ.get(_LIBRARY_ENV):
        return Path(os.environ[_LIBRARY_ENV])
    if os.environ.get(_NO_BUILD_ENV) == "1":
        raise RuntimeError(
            f"the fauna_ffi cdylib build is skipped ({_NO_BUILD_ENV}=1, a "
            f"collect-only caller) — unset it and run `just e2e-ffi` (linux/mac) "
            f"or `just windows-ffi-test dev` (windows) to build the library"
        )
    if os.environ.get(_PLAN_ONLY_ENV) == "1":
        raise RuntimeError(
            f"the fauna_ffi cdylib build is skipped ({_PLAN_ONLY_ENV}=1, a "
            f"plan-only preflight, which compiles nothing)"
        )
    root = _find_repo_root()
    if sys.platform.startswith("linux"):
        return _build_via_just_e2e_ffi(root, "libfauna_ffi.so")
    if sys.platform == "darwin":
        return _build_via_just_e2e_ffi(root, "libfauna_ffi.dylib")
    if sys.platform != "win32":
        raise RuntimeError(f"unsupported platform: {sys.platform}")
    # A hosted runner's run builds nothing: it maps the cdylib built on Windows
    # and handed over (delayed-testing.md § The verify queue, *A request that
    # needs administrator rights*).
    from helpers.windows_installer import HANDOVER_FFI, handed

    lib = handed(HANDOVER_FFI)
    if lib is not None:
        return Path(lib)
    return _build_via_just_windows_ffi_test(root)


class _UnavailableSymbol:
    """One export of a cdylib that could not be loaded.

    Tolerates the `argtypes`/`restype` registrations below — with no library
    behind them they are bookkeeping on a throwaway — and raises the loader's
    own error the moment a test calls through it.
    """

    def __init__(self, error: BaseException, name: str) -> None:
        self._error = error
        self._name = name

    def __call__(self, *args: object, **kwargs: object) -> int:
        raise RuntimeError(
            f"fauna_ffi.{self._name} needs the native fauna-ffi library, which "
            f"is not loaded: {self._error}"
        ) from self._error


class _UnavailableLib:
    """Stand-in for a cdylib that could not be found, built, or loaded.

    Every export resolves — so the `hasattr` probes and the registrations
    below run unchanged — and every one of them raises when called.
    """

    def __init__(self, error: BaseException) -> None:
        self._error = error

    def __getattr__(self, name: str) -> _UnavailableSymbol:
        return _UnavailableSymbol(self._error, name)


def _load_lib() -> "ctypes.CDLL | _UnavailableLib":
    """Load the cdylib, or defer the failure to first use.

    Importing this module must never be able to take a whole collection down.
    It is a module-level import in ten shipped test modules, so the bare
    `ctypes.CDLL(str(_find_cdylib()))` this replaces turned any tree without a
    built fauna-ffi into `Interrupted: 10 errors during collection` — exit 2,
    ZERO of ~3100 tests run. A fresh clone of the public repository is exactly
    such a tree, which is how `publish-heavy-checks`' `suite_collect_check`
    caught it — on windows, whose
    loader then never built.

    This is the per-symbol deferral below, one level up: that one turns a
    STALE library into one actionable error in the one test needing the
    missing symbol; this turns an ABSENT one into the same, in each test that
    actually calls a builder. The auto-build stays at import time, where a
    build and its machine-wide slot wait belong (e2e-conventions.md § The
    conventions, point 9's bound-inversion rule) — only its failure stops being fatal to collection.
    """
    global LIBRARY_PATH
    try:
        path = _find_cdylib()
        lib = ctypes.CDLL(str(path))
    except Exception as exc:  # absent, unbuildable, or unloadable
        return _UnavailableLib(exc)
    LIBRARY_PATH = path
    return lib


#: The library this process loaded — what a box this test starts is handed
#: (`_LIBRARY_ENV`) — or None when none loaded.
LIBRARY_PATH: Path | None = None

_lib = _load_lib()

_lib.fauna_post_build.argtypes = [
    ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,  # secret, secret_len
    ctypes.c_char_p,                                   # body
    ctypes.c_char_p,                                   # tags_json (null or JSON array)
    ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,  # reply_to, reply_to_len
    ctypes.POINTER(_FfiBuffer),
]
_lib.fauna_post_build.restype = ctypes.c_int32

# Bound defensively rather than eagerly: this module is imported at the TOP of
# many tests, while the release `libfauna_ffi.so` it loads is (re)built later by
# whichever `just` recipe the test shells out to. Touching a missing symbol here
# would raise at IMPORT time and take down every unrelated test in the process;
# deferring turns a stale library into one actionable error, in the one test
# that actually needs the symbol.
_HAS_POST_BUILD_WITH_MEDIA = hasattr(_lib, "fauna_post_build_with_media")
if _HAS_POST_BUILD_WITH_MEDIA:
    _lib.fauna_post_build_with_media.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,  # secret, secret_len
        ctypes.c_char_p,                                   # body
        ctypes.c_char_p,                                   # media_json
        ctypes.POINTER(_FfiBuffer),
    ]
    _lib.fauna_post_build_with_media.restype = ctypes.c_int32

# Same deferred binding as above, for the same reason.
_HAS_POST_BUILD_VIDEO = hasattr(_lib, "fauna_post_build_video")
if _HAS_POST_BUILD_VIDEO:
    _lib.fauna_post_build_video.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,  # secret, secret_len
        ctypes.c_char_p,                                   # video_json
        ctypes.POINTER(_FfiBuffer),
    ]
    _lib.fauna_post_build_video.restype = ctypes.c_int32

# Same deferred binding as above, for the same reason.
_HAS_PROFILE_BUILD_WITH_PICTURES = hasattr(_lib, "fauna_profile_build_with_pictures")
if _HAS_PROFILE_BUILD_WITH_PICTURES:
    _lib.fauna_profile_build_with_pictures.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,  # secret, secret_len
        ctypes.c_char_p,                                   # display_name
        ctypes.c_char_p,                                   # bio
        ctypes.c_char_p,                                   # avatar_cid
        ctypes.c_char_p,                                   # banner_cid
        ctypes.POINTER(_FfiBuffer),
    ]
    _lib.fauna_profile_build_with_pictures.restype = ctypes.c_int32

# Same deferred binding as above, for the same reason.
_HAS_ATPROTO_DELEGATION_CERT = hasattr(_lib, "fauna_atproto_delegation_cert_build")
if _HAS_ATPROTO_DELEGATION_CERT:
    _lib.fauna_atproto_delegation_cert_build.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,  # identity secret, len
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,  # k_pub, len
        ctypes.c_char_p,                                   # capabilities_json
        ctypes.c_uint64,                                   # created_at_micros
        ctypes.c_uint64,                                   # expires_at_micros (0 = never)
        ctypes.POINTER(_FfiBuffer),
    ]
    _lib.fauna_atproto_delegation_cert_build.restype = ctypes.c_int32

_lib.fauna_post_build_gated.argtypes = [
    ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret, secret_len
    ctypes.c_char_p,                                   # preview
    ctypes.c_char_p,                                   # full_body
    ctypes.c_char_p,                                   # tier
    ctypes.c_uint32,                                   # tier_rank
    ctypes.POINTER(ctypes.c_uint8),                    # key_blob_ref (32)
    ctypes.POINTER(ctypes.c_uint8),                    # period_key (32)
    ctypes.POINTER(_FfiBuffer),                        # out_post
    ctypes.POINTER(_FfiBuffer),                        # out_blob
]
_lib.fauna_post_build_gated.restype = ctypes.c_int32

# The community-room fixtures (room birth, generation mint, room post, labeler
# set) — deferred like the bindings above, so a library built before they
# landed still loads for every other test.
_HAS_ROOM_FIXTURES = all(
    hasattr(_lib, name)
    for name in (
        "fauna_room_build_birth",
        "fauna_room_build_generation_mint",
        "fauna_post_build_room",
        "fauna_room_sign_labelers",
    )
)
if _HAS_ROOM_FIXTURES:
    _lib.fauna_room_build_birth.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret, secret_len
        ctypes.c_char_p,                                   # name
        ctypes.POINTER(ctypes.c_uint8),                    # out_salt (32)
        ctypes.POINTER(_FfiBuffer),                        # out_policy
        ctypes.POINTER(_FfiBuffer),                        # out_reception_pubkey
    ]
    _lib.fauna_room_build_birth.restype = ctypes.c_int32
    _lib.fauna_room_build_generation_mint.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret, secret_len
        ctypes.c_uint32,                                   # count
        ctypes.POINTER(ctypes.c_uint8),                    # entry_ids (count*32)
        ctypes.POINTER(ctypes.c_uint8),                    # actors (count*32)
        ctypes.POINTER(ctypes.c_uint32),                   # reception_lens (count)
        ctypes.POINTER(ctypes.c_uint8),                    # reception_pubkeys
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # parents, parents_count
        ctypes.c_int64,                                    # minted_at_ms
        ctypes.POINTER(_FfiBuffer),                        # out_mint
        ctypes.POINTER(ctypes.c_uint8),                    # out_gen_key (32)
        ctypes.POINTER(ctypes.c_uint8),                    # out_generation_id (32)
    ]
    _lib.fauna_room_build_generation_mint.restype = ctypes.c_int32
    _lib.fauna_post_build_room.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret, secret_len
        ctypes.c_char_p,                                   # preview
        ctypes.c_char_p,                                   # full_body
        ctypes.POINTER(ctypes.c_uint8),                    # room (32)
        ctypes.POINTER(ctypes.c_uint8),                    # generation (32)
        ctypes.POINTER(ctypes.c_uint8),                    # gen_key (32)
        ctypes.POINTER(_FfiBuffer),                        # out_post
        ctypes.POINTER(_FfiBuffer),                        # out_blob
    ]
    _lib.fauna_post_build_room.restype = ctypes.c_int32
    _lib.fauna_room_sign_labelers.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret, secret_len
        ctypes.POINTER(ctypes.c_uint8),                    # room (32)
        ctypes.c_uint64,                                   # version
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # labelers, count
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_room_sign_labelers.restype = ctypes.c_int32

# The joiner's half of the room fixtures (a signed member invitation, a fresh
# wrap target) — deferred on their own, so a library built before they landed
# still serves the founder's half.
_HAS_ROOM_JOIN_FIXTURES = all(
    hasattr(_lib, name)
    for name in ("fauna_room_sign_member_invite", "fauna_room_mint_reception_pubkey")
)
if _HAS_ROOM_JOIN_FIXTURES:
    _lib.fauna_room_sign_member_invite.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret, secret_len
        ctypes.POINTER(ctypes.c_uint8),                    # room (32)
        ctypes.POINTER(ctypes.c_uint8),                    # invitee (32)
        ctypes.c_uint64,                                   # policy_version
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_room_sign_member_invite.restype = ctypes.c_int32
    _lib.fauna_room_mint_reception_pubkey.argtypes = [ctypes.POINTER(_FfiBuffer)]
    _lib.fauna_room_mint_reception_pubkey.restype = ctypes.c_int32

# A member's sent message — deferred on its own, so a library built before it
# landed still serves the founder's and the joiner's halves.
_HAS_ROOM_MESSAGE_FIXTURE = hasattr(_lib, "fauna_room_build_message_envelope")
if _HAS_ROOM_MESSAGE_FIXTURE:
    _lib.fauna_room_build_message_envelope.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret, secret_len
        ctypes.POINTER(ctypes.c_uint8),                    # room (32)
        ctypes.POINTER(ctypes.c_uint8),                    # generation (32)
        ctypes.POINTER(ctypes.c_uint8),                    # gen_key (32)
        ctypes.c_char_p,                                   # text
        ctypes.c_int64,                                    # sent_at_ms
        ctypes.POINTER(ctypes.c_uint8),                    # claimed_author (32) or NULL
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_room_build_message_envelope.restype = ctypes.c_int32

_lib.fauna_capability_build_post_grant.argtypes = [
    ctypes.POINTER(ctypes.c_uint8),                    # owner (32)
    ctypes.POINTER(ctypes.c_uint8),                    # grant_id (16)
    ctypes.POINTER(ctypes.c_uint8),                    # holder_pubkey (32)
    ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # holder_mlkem_ek, len (null+0 = classical)
    ctypes.c_uint64,                                   # epoch_start
    ctypes.c_uint64,                                   # epoch_end
    ctypes.c_char_p,                                   # tier
    ctypes.POINTER(ctypes.c_uint8),                    # period_key (32)
    ctypes.POINTER(_FfiBuffer),                        # out
]
_lib.fauna_capability_build_post_grant.restype = ctypes.c_int32

_lib.fauna_folder_seal_file.argtypes = [
    ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # content, content_len
    ctypes.POINTER(ctypes.c_uint8),                    # content_key (null = plaintext, else 32)
    ctypes.POINTER(_FfiBuffer),                        # out
]
_lib.fauna_folder_seal_file.restype = ctypes.c_int32

# Bound defensively: a stale library without it fails only the test that seals
# an owner-only file.
if hasattr(_lib, "fauna_folder_seal_owner_file"):
    _lib.fauna_folder_seal_owner_file.argtypes = [
        ctypes.POINTER(ctypes.c_uint8),                    # secret (32-byte Ed25519 seed)
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # content, content_len
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_folder_seal_owner_file.restype = ctypes.c_int32

# Bound defensively (the `fauna_device_label_seal` convention below): a stale
# `libfauna_ffi.so` without it must fail only the test that unframes.
if hasattr(_lib, "fauna_chunk_unframe"):
    _lib.fauna_chunk_unframe.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # body, body_len
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_chunk_unframe.restype = ctypes.c_int32

_lib.fauna_capability_build_folder_grant.argtypes = [
    ctypes.POINTER(ctypes.c_uint8),                    # owner (32)
    ctypes.POINTER(ctypes.c_uint8),                    # grant_id (16)
    ctypes.POINTER(ctypes.c_uint8),                    # holder_pubkey (32)
    ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # holder_mlkem_ek, len (null+0 = classical)
    ctypes.c_uint64,                                   # epoch_start
    ctypes.c_uint64,                                   # epoch_end
    ctypes.c_char_p,                                   # set_name
    ctypes.c_uint64,                                   # version (content-key generation)
    ctypes.POINTER(ctypes.c_uint8),                    # content_key (32)
    ctypes.POINTER(_FfiBuffer),                        # out
]
_lib.fauna_capability_build_folder_grant.restype = ctypes.c_int32

_lib.fauna_capability_build_folder_scope_wrap.argtypes = [
    ctypes.POINTER(ctypes.c_uint8),                    # owner (32)
    ctypes.POINTER(ctypes.c_uint8),                    # holder_pubkey (32)
    ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # holder_mlkem_ek, len (null+0 = classical)
    ctypes.c_char_p,                                   # set_name
    ctypes.c_uint64,                                   # version (content-key generation)
    ctypes.POINTER(ctypes.c_uint8),                    # content_key (32)
    ctypes.POINTER(_FfiBuffer),                        # out
]
_lib.fauna_capability_build_folder_scope_wrap.restype = ctypes.c_int32

# The third-party `ext.*` pair (`third-party-kinds.md` § The record doors):
# the owner's consent-time grant and the principal's row sealer. Bound
# defensively, like `fauna_chunk_unframe` above.
if hasattr(_lib, "fauna_capability_build_ext_kinds_grant"):
    _lib.fauna_capability_build_ext_kinds_grant.argtypes = [
        ctypes.POINTER(ctypes.c_uint8),                # identity_seed (32)
        ctypes.POINTER(ctypes.c_uint8),                # grant_id (16)
        ctypes.POINTER(ctypes.c_uint8),                # holder_x25519 (32)
        ctypes.c_uint64,                               # epoch_start
        ctypes.c_uint64,                               # epoch_end
        ctypes.c_char_p,                               # kinds, newline-separated
        ctypes.POINTER(ctypes.c_uint8),                # writer (32) or null
        ctypes.POINTER(_FfiBuffer),                    # out
    ]
    _lib.fauna_capability_build_ext_kinds_grant.restype = ctypes.c_int32
# The third-party folder deposit grant (`file-sync.md` § Third-party deposit
# ingress) — keyless, one tuple per folder the consent's scopes name.
if hasattr(_lib, "fauna_capability_build_consent_deposit_grant"):
    _lib.fauna_capability_build_consent_deposit_grant.argtypes = [
        ctypes.POINTER(ctypes.c_uint8),                # identity_seed (32)
        ctypes.POINTER(ctypes.c_uint8),                # grant_id (16)
        ctypes.POINTER(ctypes.c_uint8),                # holder_x25519 (32)
        ctypes.POINTER(ctypes.c_uint8),                # writer_ed25519 (32)
        ctypes.c_uint64,                               # epoch_start
        ctypes.c_uint64,                               # epoch_end
        ctypes.c_char_p,                               # scopes, newline-separated
        ctypes.c_int64,                                # folder (0 = no choice)
        ctypes.POINTER(_FfiBuffer),                    # out
    ]
    _lib.fauna_capability_build_consent_deposit_grant.restype = ctypes.c_int32
# The oracle's keyless `identity.op` grant (`key-material-hierarchy.md` § The
# oracle) — one operation class, no key.
if hasattr(_lib, "fauna_capability_build_identity_op_grant"):
    _lib.fauna_capability_build_identity_op_grant.argtypes = [
        ctypes.POINTER(ctypes.c_uint8),                # identity_seed (32)
        ctypes.POINTER(ctypes.c_uint8),                # grant_id (16)
        ctypes.POINTER(ctypes.c_uint8),                # holder_x25519 (32)
        ctypes.c_uint64,                               # epoch_start
        ctypes.c_uint64,                               # epoch_end
        ctypes.c_char_p,                               # class_name
        ctypes.POINTER(_FfiBuffer),                    # out
    ]
    _lib.fauna_capability_build_identity_op_grant.restype = ctypes.c_int32
if hasattr(_lib, "fauna_ext_kind_seal_row"):
    _lib.fauna_ext_kind_seal_row.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # grant_blob, len
        ctypes.POINTER(ctypes.c_uint8),                    # holder_secret (32)
        ctypes.POINTER(ctypes.c_uint8),                    # writer_secret (32)
        ctypes.c_char_p,                                   # kind
        ctypes.c_char_p,                                   # key
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # value, len
        ctypes.c_uint64,                                   # writer_seq
        ctypes.c_int64,                                    # at_ms
        ctypes.c_uint8,                                    # tombstone
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_ext_kind_seal_row.restype = ctypes.c_int32
if hasattr(_lib, "fauna_ext_kind_open_row"):
    _lib.fauna_ext_kind_open_row.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # grant_blob, len
        ctypes.POINTER(ctypes.c_uint8),                    # holder_secret (32)
        ctypes.c_char_p,                                   # kind
        ctypes.POINTER(ctypes.c_uint8),                    # writer_id (32)
        ctypes.c_uint64,                                   # writer_seq
        ctypes.POINTER(ctypes.c_uint8),                    # item_key (32)
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # envelope, len
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_ext_kind_open_row.restype = ctypes.c_int32
# The `fauna:personalization:rw` twin (`authorization-server.md` § Scope
# grammar → *The fifth arm*): the owner's grant and `state` row, the
# principal's open.
if hasattr(_lib, "fauna_capability_build_personalization_grant"):
    _lib.fauna_capability_build_personalization_grant.argtypes = [
        ctypes.POINTER(ctypes.c_uint8),                # identity_seed (32)
        ctypes.POINTER(ctypes.c_uint8),                # grant_id (16)
        ctypes.POINTER(ctypes.c_uint8),                # holder_x25519 (32)
        ctypes.c_uint64,                               # epoch_start
        ctypes.c_uint64,                               # epoch_end
        ctypes.POINTER(_FfiBuffer),                    # out
    ]
    _lib.fauna_capability_build_personalization_grant.restype = ctypes.c_int32
    _lib.fauna_account_state_seal_delegable_row.argtypes = [
        ctypes.POINTER(ctypes.c_uint8),                    # identity_seed (32)
        ctypes.POINTER(ctypes.c_uint8),                    # writer_secret (32)
        ctypes.c_char_p,                                   # kind
        ctypes.c_char_p,                                   # key
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # value, len
        ctypes.c_uint64,                                   # writer_seq
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_account_state_seal_delegable_row.restype = ctypes.c_int32
    _lib.fauna_personalization_open_state_row.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # grant_blob, len
        ctypes.POINTER(ctypes.c_uint8),                    # holder_secret (32)
        ctypes.POINTER(ctypes.c_uint8),                    # writer_id (32)
        ctypes.c_uint64,                                   # writer_seq
        ctypes.POINTER(ctypes.c_uint8),                    # item_key (32)
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # envelope, len
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_personalization_open_state_row.restype = ctypes.c_int32
for _name in ("fauna_personalization_open_topic_model", "fauna_personalization_open_cue_rollup"):
    if hasattr(_lib, _name):
        _fn = getattr(_lib, _name)
        _fn.argtypes = [
            ctypes.POINTER(ctypes.c_uint8),                    # owner secret (32-byte seed)
            ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # sealed blob, len
            ctypes.POINTER(_FfiBuffer),                        # out
        ]
        _fn.restype = ctypes.c_int32
if hasattr(_lib, "fauna_bridged_seal_for_user"):
    _lib.fauna_bridged_seal_for_user.argtypes = [
        ctypes.POINTER(ctypes.c_uint8),                    # recipient_x25519 (32)
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # mlkem_ek, len (0 = classical)
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # plaintext, len
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_bridged_seal_for_user.restype = ctypes.c_int32
    _lib.fauna_bridged_open_as_bridge.argtypes = [
        ctypes.POINTER(ctypes.c_uint8),                    # bridge_secret (32)
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # sealed, len
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_bridged_open_as_bridge.restype = ctypes.c_int32

_lib.fauna_path_seal.argtypes = [
    ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
    ctypes.c_char_p,                                   # path
    ctypes.POINTER(_FfiBuffer),                        # out
]
_lib.fauna_path_seal.restype = ctypes.c_int32

# Bound DEFENSIVELY, per the convention documented at `fauna_post_build_with_media`
# below — and here it matters more than anywhere else in this module: the device
# seal rides `common.auth.sync_register`, which nearly every seeding fixture calls,
# so an eager bind against a stale `libfauna_ffi.so` would raise at IMPORT time and
# take down the whole run instead of one test.
_HAS_DEVICE_LABEL_SEAL = hasattr(_lib, "fauna_device_label_seal")
if _HAS_DEVICE_LABEL_SEAL:
    _lib.fauna_device_label_seal.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # device_id (raw 32 bytes, the salt), len
        ctypes.c_char_p,                                   # label
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_device_label_seal.restype = ctypes.c_int32

# Same deferred binding as above, for the same reason.
_HAS_DEVICE_LABEL_OPEN = hasattr(_lib, "fauna_device_label_open")
if _HAS_DEVICE_LABEL_OPEN:
    _lib.fauna_device_label_open.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # device_id (raw 32 bytes, the salt), len
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # sealed envelope off the wire row, len
        ctypes.c_char_p,                                   # plaintext `label` column
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_device_label_open.restype = ctypes.c_int32

# Same deferred binding as above, for the same reason.
_HAS_DEVICE_GRANT_BUILD = hasattr(_lib, "fauna_device_grant_build")
if _HAS_DEVICE_GRANT_BUILD:
    _lib.fauna_device_grant_build.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # device_key (32-byte public key), len
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_device_grant_build.restype = ctypes.c_int32

# Same deferred binding as above, for the same reason.
_HAS_MANAGE_SUBSCRIBERS_DELEGATION_BUILD = hasattr(
    _lib, "fauna_manage_subscribers_delegation_build")
if _HAS_MANAGE_SUBSCRIBERS_DELEGATION_BUILD:
    _lib.fauna_manage_subscribers_delegation_build.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # device_key (32-byte public key), len
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_manage_subscribers_delegation_build.restype = ctypes.c_int32

# Same deferred binding as above, for the same reason.
_HAS_KEYBLOB_OPEN = hasattr(_lib, "fauna_keyblob_open")
if _HAS_KEYBLOB_OPEN:
    _lib.fauna_keyblob_open.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # subscriber secret (32-byte seed), len
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # key_blob.get's blob_data, len
        ctypes.POINTER(_FfiBuffer),                        # out: 32-byte key || 32-byte author
    ]
    _lib.fauna_keyblob_open.restype = ctypes.c_int32

# Same deferred binding as above, for the same reason.
_HAS_BIRTH_UPLOAD = hasattr(_lib, "fauna_subscriptions_build_birth_upload")
if _HAS_BIRTH_UPLOAD:
    _lib.fauna_subscriptions_build_birth_upload.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # author secret (32-byte seed), len
        ctypes.c_char_p,                                   # tier name
        ctypes.POINTER(ctypes.c_uint8),                    # period key (32 bytes)
        ctypes.POINTER(_FfiBuffer),                        # out: dag-cbor EncryptedKeyBlobUpload
    ]
    _lib.fauna_subscriptions_build_birth_upload.restype = ctypes.c_int32

# Same deferred binding as above, for the same reason.
_HAS_ROSTER_UPLOAD = hasattr(_lib, "fauna_subscriptions_build_roster_upload")
if _HAS_ROSTER_UPLOAD:
    _lib.fauna_subscriptions_build_roster_upload.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # author secret (32-byte seed), len
        ctypes.c_char_p,                                   # tier name
        ctypes.POINTER(ctypes.c_uint8),                    # period key (32 bytes)
        ctypes.c_uint64,                                   # rotated_at (microseconds)
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # packed 32-byte actor ids, count
        ctypes.POINTER(ctypes.c_uint8),                    # packed 1184-byte ML-KEM eks (or null)
        ctypes.POINTER(ctypes.c_uint8),                    # per-entry ek present flags (or null)
        ctypes.POINTER(_FfiBuffer),                        # out: dag-cbor EncryptedKeyBlobUpload
    ]
    _lib.fauna_subscriptions_build_roster_upload.restype = ctypes.c_int32

# Same deferred binding as above, for the same reason.
_HAS_ENCAPS_KEY_PUBLISH = hasattr(_lib, "fauna_subscriptions_build_encaps_key_publish")
if _HAS_ENCAPS_KEY_PUBLISH:
    _lib.fauna_subscriptions_build_encaps_key_publish.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # account secret (32-byte seed), len
        ctypes.POINTER(_FfiBuffer),                        # out: dag-cbor EncapsKeyPublishRequest
    ]
    _lib.fauna_subscriptions_build_encaps_key_publish.restype = ctypes.c_int32

_HAS_TLS_PUBLISH_CERT = hasattr(_lib, "fauna_tls_build_publish_cert")
if _HAS_TLS_PUBLISH_CERT:
    _lib.fauna_tls_build_publish_cert.argtypes = [
        ctypes.c_char_p,                                   # cert chain PEM
        ctypes.c_char_p,                                   # private key PEM
        ctypes.c_char_p,                                   # domain
        ctypes.POINTER(ctypes.c_uint8),                    # target nest id (32 bytes)
        ctypes.POINTER(ctypes.c_uint8),                    # signer secret (32-byte seed)
        ctypes.POINTER(_FfiBuffer),                        # out: dag-cbor PublishCertRequest
    ]
    _lib.fauna_tls_build_publish_cert.restype = ctypes.c_int32

_lib.fauna_ffi_last_error.argtypes = []
_lib.fauna_ffi_last_error.restype = ctypes.c_char_p

_lib.fauna_ffi_free_buffer.argtypes = [_FfiBuffer]
_lib.fauna_ffi_free_buffer.restype = None


def _take_buffer(rc: int, out: _FfiBuffer, fn_name: str) -> bytes:
    """Copy the FFI buffer to Python bytes, free it, and raise on error."""
    if rc != 0:
        err = _lib.fauna_ffi_last_error()
        msg = err.decode("utf-8", "replace") if err else "unknown FFI error"
        raise RuntimeError(f"{fn_name}: {msg}")
    try:
        return bytes(ctypes.cast(out.data, ctypes.POINTER(ctypes.c_uint8 * out.len))[0])
    finally:
        _lib.fauna_ffi_free_buffer(out)


def seal_path(secret: bytes, path: str) -> bytes:
    """Seal a folder-relative ``path`` under the **owner root**, the way an
    unbound set's writer does — returns the canonical dag-cbor ``SealedLabel``
    envelope to put in a ``fauna.sync.changes.record``'s ``path_sealed``.

    **Use this, not a hand-rolled envelope, for any seed whose rows an app must
    render.** Since the S9 flip the nest rests no plaintext ``path``, so a reader
    that cannot open the seal has nothing to fall back on and the row degrades to
    ``Omit`` — which *drops the item*, not renders it nameless. A synthetic blob
    therefore seeds rows no app can ever see, and every UI assertion over them
    fails for reasons unrelated to what it tests.

    The bytes come from the real ``fauna_core::label_custody::seal_path`` funnel
    via ``fauna_path_seal`` (``libs/fauna-ffi/src/cabi.rs``), so a seed cannot
    drift from what a client writes — a drifted seal fails **silently**, as
    ``Omit``.

    ``secret``: the actor's 32-byte Ed25519 seed (``SigningKey.encode()``).

    ⚠ **Owner root, no generation** — correct for a set created and never bound
    to a folder (no M2 content keys), which is what the raw-RPC seeding fixtures
    make. A *bound* set seals under its content-key generation instead; an
    owner-rooted blob there opens for nobody.
    """
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    out = _FfiBuffer()
    rc = _lib.fauna_path_seal(
        sec_arr, 32,
        path.encode("utf-8"),
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_path_seal")


def seal_device_label(secret: bytes, device_id: bytes, label: str) -> bytes | None:
    """Seal a user-chosen ``label`` under the **registering owner's root**, the
    way a client's sync daemon does — returns the canonical dag-cbor
    ``SealedLabel`` envelope to put in a ``fauna.sync.register``'s
    ``label_sealed``, or ``None`` for a machine-authored label that must not seal.

    **Use this for any device seed whose name an app must render.** The S9 flip
    scrubs the plaintext ``sync_devices.label`` for every user-chosen label
    (``register_sync_device``, ``bins/fauna-nest/src/db/sync_storage.rs``), so a
    *sealless* register rests no label at all and the row comes back nameless
    forever. Every device-name assertion over such a seed then fails for a reason
    unrelated to what it tests.

    ⚠ **This plane's degrade differs from the path plane's — do not carry a
    conclusion across.** ``DevicesMachine::render_devices`` maps ``Omit`` to an
    **empty label on a KEPT row** (a device stays actionable by ``device_id``, and
    hiding one the user may need to revoke is the worse outcome), where
    :func:`seal_path`'s plane *drops* the item. So a missing device seal breaks
    only *name* assertions; ``device-card`` counts stay correct.

    The bytes come from the real ``fauna_core::label_custody::seal_device_label``
    funnel via ``fauna_device_label_seal`` (``libs/fauna-ffi/src/cabi.rs``) — a
    reimplementation here would be a second writer of a one-funnel plane, and a
    drifted seal fails **silently**, as ``Omit``.

    ``secret``: the actor's 32-byte Ed25519 seed (``SigningKey.encode()``).
    ``device_id``: the **raw** 32-byte device id — the seal's salt, so it must be
    the same bytes whose hex the register payload carries.

    Returns ``None`` when ``label`` is one of the three machine-authored constants
    (``is_synthetic_device_label``: the WebDAV pseudo-device, the backup
    coordinator, the self-register placeholder), which rest plaintext by ratified
    design. Registering those sealless is correct, not a fallback.
    """
    if not _HAS_DEVICE_LABEL_SEAL:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_device_label_seal`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    if len(device_id) != 32:
        raise ValueError("device_id must be the raw 32 bytes, not its hex")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    dev_arr = (ctypes.c_uint8 * 32)(*device_id)
    out = _FfiBuffer()
    rc = _lib.fauna_device_label_seal(
        sec_arr, 32,
        dev_arr, 32,
        label.encode("utf-8"),
        ctypes.byref(out),
    )
    sealed = _take_buffer(rc, out, "fauna_device_label_seal")
    # An empty buffer is the `Ok(None)` arm (a synthetic label), not a failure —
    # see the cabi doc. Surfaced as `None` so a caller passes no `label_sealed`.
    return sealed or None


def build_device_grant(secret: bytes, device_key: bytes) -> dict:
    """Sign the root-signed, ``RenewBearer``-scoped ``DeviceAuthorization`` over
    ``device_key`` — a device's enrollment grant — and return it in the
    ``{envelope, bytes}`` embed-as-bytes shape a
    ``fauna.sync.device_grant.register``'s ``authorization`` field carries.

    The bytes come from the one real minter
    (``fauna_client_sync::build_principal_grant``) via ``fauna_device_grant_build``
    (``libs/fauna-ffi/src/cabi.rs``); a fixture must never re-derive a signed
    envelope. Registering it gives the row a granted ``principal`` — the key
    every principal-keyed Devices-page rule reads.
    """
    if not _HAS_DEVICE_GRANT_BUILD:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_device_grant_build`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    if len(device_key) != 32:
        raise ValueError("device_key must be the raw 32-byte public key")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    key_arr = (ctypes.c_uint8 * 32)(*device_key)
    out = _FfiBuffer()
    rc = _lib.fauna_device_grant_build(sec_arr, 32, key_arr, 32, ctypes.byref(out))
    return cbor2.loads(_take_buffer(rc, out, "fauna_device_grant_build"))


def build_manage_subscribers_delegation(secret: bytes, device_key: bytes) -> dict:
    """Sign the ``ManageSubscribers`` ``DeviceAuthorization`` the author whose
    seed is ``secret`` grants ``device_key`` — given the nest's own public key,
    the delegation ``fauna.subscriptions.delegate.upload`` stores — and return
    it in the ``{envelope, bytes}`` embed-as-bytes shape that kind's
    ``authorization`` field carries.

    The bytes come from the one minter
    (``fauna_core::subscription::crypto::build_manage_subscribers_delegation``)
    via ``fauna_manage_subscribers_delegation_build``; a fixture never
    re-derives a signed envelope.
    """
    if not _HAS_MANAGE_SUBSCRIBERS_DELEGATION_BUILD:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_manage_subscribers_delegation_build`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    if len(device_key) != 32:
        raise ValueError("device_key must be the raw 32-byte public key")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    key_arr = (ctypes.c_uint8 * 32)(*device_key)
    out = _FfiBuffer()
    rc = _lib.fauna_manage_subscribers_delegation_build(
        sec_arr, 32, key_arr, 32, ctypes.byref(out))
    return cbor2.loads(
        _take_buffer(rc, out, "fauna_manage_subscribers_delegation_build"))


def open_device_label(secret: bytes, device_id: bytes,
                      sealed: bytes | None, plaintext: str = "") -> str | None:
    """Render one device label sealed-first, the way an app's device list does —
    returns the label, or ``None`` for the ``Omit`` degrade (this reader cannot
    render it).

    **This is the read-side seam for driver-less assertions on the device plane.**
    :func:`seal_path`'s plane is convergent, so a test asserts on it by re-sealing
    the path it expects; a device label uses a **random nonce** (it is mutable and
    the salt does not determine it), so its envelope is not reproducible and
    byte-comparison is unavailable. Opening is the only way to assert what a
    register actually stored without a client driver.

    Post-flip the wire row's plaintext ``label`` is ``''`` for any user-chosen
    label, so ``fauna.sync.devices.list``'s ``label`` field alone can no longer be
    asserted on — pass the row's ``label`` and ``label_sealed`` here instead::

        row = next(d for d in reply["devices"] if d["device_id"] == dev_hex)
        assert open_device_label(seed, bytes.fromhex(dev_hex),
                                 row.get("label_sealed"), row.get("label", "")) == "my-linux-box"

    Same ``fauna_core::label_custody::render_device_label`` seam under the same
    owner-only custody as ``DevicesMachine::render_devices``, so what this renders
    is by construction what the owner's app renders.
    """
    if not _HAS_DEVICE_LABEL_OPEN:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_device_label_open`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    if len(device_id) != 32:
        raise ValueError("device_id must be the raw 32 bytes, not its hex")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    dev_arr = (ctypes.c_uint8 * 32)(*device_id)
    blob = bytes(sealed or b"")
    blob_arr = (ctypes.c_uint8 * len(blob))(*blob) if blob else None
    out = _FfiBuffer()
    rc = _lib.fauna_device_label_open(
        sec_arr, 32,
        dev_arr, 32,
        blob_arr, len(blob),
        plaintext.encode("utf-8"),
        ctypes.byref(out),
    )
    rendered = _take_buffer(rc, out, "fauna_device_label_open")
    # Empty buffer == `SealedLabelRender::Omit`, the plane's ratified degrade
    # (the app keeps the row and shows no name) — surfaced as `None` so a caller
    # cannot mistake it for a successfully-rendered empty string.
    return rendered.decode("utf-8") if rendered else None


def build_encaps_key_publish(secret: bytes) -> dict:
    """The ``fauna.subscriptions.encaps_key.publish`` request an account's app
    sends at session start — its identity-seed-derived ML-KEM-768 encapsulation
    key (``post-quantum.md`` § surface B) — built by the one shared
    ``encaps_key_publish_request`` every app's publish rides, for
    :func:`build_tier_birth_upload`'s stated reason."""
    if not _HAS_ENCAPS_KEY_PUBLISH:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_subscriptions_build_encaps_key_publish`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    out = _FfiBuffer()
    rc = _lib.fauna_subscriptions_build_encaps_key_publish(sec_arr, 32, ctypes.byref(out))
    return cbor2.loads(_take_buffer(rc, out, "fauna_subscriptions_build_encaps_key_publish"))


def build_publish_cert(cert_chain_pem: str, privkey_pem: str, domain: str,
                       target_nest_id: bytes, signer_secret: bytes) -> dict:
    """The ``fauna.tls.publish_cert`` request an admin's app sends once a DNS-01
    order finishes: the issued cert sealed to ``target_nest_id`` (the installing
    nest's Ed25519 node id) and signed by the 32-byte seed ``signer_secret`` —
    built by the one shared ``seal_issued_cert_for_nest`` the admin-dns
    machine's delivery calls, for :func:`build_tier_birth_upload`'s stated
    reason. Returns the decoded request map to send as the kind's payload."""
    if not _HAS_TLS_PUBLISH_CERT:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_tls_build_publish_cert`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(target_nest_id) != 32 or len(signer_secret) != 32:
        raise ValueError("target_nest_id and signer_secret must be 32 bytes")
    nest_arr = (ctypes.c_uint8 * 32)(*target_nest_id)
    sec_arr = (ctypes.c_uint8 * 32)(*signer_secret)
    out = _FfiBuffer()
    rc = _lib.fauna_tls_build_publish_cert(
        cert_chain_pem.encode(), privkey_pem.encode(), domain.encode(),
        nest_arr, sec_arr, ctypes.byref(out))
    return cbor2.loads(_take_buffer(rc, out, "fauna_tls_build_publish_cert"))


def build_tier_birth_upload(secret: bytes, tier: str, period_key: bytes) -> dict:
    """The birth ``KeyBlob`` envelope ``fauna.subscriptions.tiers.create``
    requires, as the decoded ``encrypted_upload`` map to drop into the request
    payload: an empty-roster blob for ``tier`` under ``period_key``,
    self-signed by the author whose 32-byte Ed25519 seed is ``secret``.

    Rides the same shared ``mint_self_delegated_upload`` every app's create
    rides, for :func:`build_authoring_delegation_cert`'s stated reason — a
    test-only reimplementation would agree with itself about an envelope the
    nest refuses.
    """
    if not _HAS_BIRTH_UPLOAD:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_subscriptions_build_birth_upload`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32 or len(period_key) != 32:
        raise ValueError("secret and period_key must be 32 bytes")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    pk_arr = (ctypes.c_uint8 * 32)(*period_key)
    out = _FfiBuffer()
    rc = _lib.fauna_subscriptions_build_birth_upload(
        sec_arr, 32,
        tier.encode("utf-8"),
        pk_arr,
        ctypes.byref(out),
    )
    return cbor2.loads(_take_buffer(rc, out, "fauna_subscriptions_build_birth_upload"))


def build_tier_roster_upload(
    secret: bytes, tier: str, period_key: bytes, rotated_at: int,
    roster: list[bytes], mlkem_eks: dict[bytes, bytes] | None = None,
) -> dict:
    """The ``encrypted_upload`` an author's ``fauna.subscriptions.requests.approve``
    carries: a ``KeyBlob`` for ``tier`` under ``period_key`` covering exactly
    ``roster`` (32-byte actor ids — the tier's current subscribers plus the one
    being approved), at ``rotated_at`` microseconds, which must exceed every
    blob the tier already published.

    The roster-bearing sibling of :func:`build_tier_birth_upload`, riding the
    same shared ``mint_self_delegated_upload``: a witness that KEEPS the period
    key it created the tier under (see
    :meth:`ApiActor.subscription_create_tier_with_key`) completes a grant
    through the real approve door exactly as an app's drain pump does, with no
    app — the nest only ever enqueues one (``monetization.md`` § Pillar 1 → the
    headless-author corollary).

    ``mlkem_eks`` maps a roster actor id to the 1184-byte ML-KEM encapsulation
    key that subscriber published (the ``mlkem_encaps_key`` a pending request
    or roster row carries): its entry is wrapped hybrid (X-Wing), as an app's
    drain pump wraps; every other entry is classical.
    """
    if not _HAS_ROSTER_UPLOAD:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_subscriptions_build_roster_upload`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32 or len(period_key) != 32:
        raise ValueError("secret and period_key must be 32 bytes")
    ids = [bytes(a) for a in roster]
    if any(len(a) != 32 for a in ids):
        raise ValueError("every roster entry must be a 32-byte actor id")
    packed = b"".join(ids)
    eks = {bytes(k): bytes(v) for k, v in (mlkem_eks or {}).items()}
    if any(len(v) != 1184 for v in eks.values()):
        raise ValueError("every ML-KEM encapsulation key must be 1184 bytes")
    packed_eks = b"".join(eks.get(a, bytes(1184)) for a in ids)
    present = bytes(1 if a in eks else 0 for a in ids)
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    pk_arr = (ctypes.c_uint8 * 32)(*period_key)
    ids_arr = (ctypes.c_uint8 * max(len(packed), 1))(*packed)
    eks_arr = (ctypes.c_uint8 * max(len(packed_eks), 1))(*packed_eks)
    present_arr = (ctypes.c_uint8 * max(len(present), 1))(*present)
    out = _FfiBuffer()
    rc = _lib.fauna_subscriptions_build_roster_upload(
        sec_arr, 32,
        tier.encode("utf-8"),
        pk_arr,
        rotated_at,
        ids_arr, len(ids),
        eks_arr, present_arr,
        ctypes.byref(out),
    )
    return cbor2.loads(_take_buffer(rc, out, "fauna_subscriptions_build_roster_upload"))


def open_key_blob(secret: bytes, blob_data: bytes) -> tuple[bytes, bytes]:
    """Unwrap a tier's period key from a stored broadcast ``KeyBlob``, as the
    subscriber whose 32-byte Ed25519 seed is ``secret``.

    Returns ``(period_key, blob_author)`` — the 32-byte key this subscriber can
    actually open, and the 32-byte actor id of whoever minted the blob.

    ``blob_data`` is ``fauna.subscriptions.key_blob.get``'s ``blob_data`` field
    verbatim (see :meth:`ApiActor.subscription_key_blob`).

    **The read-side seam for asserting a tier really re-keyed.** After an
    identity succession the aftermath's tier leg mints a fresh period key and
    republishes the covering blob, so "what you publish afterwards cannot be read
    by whoever held the old key" is observable only by unwrapping before and
    after and comparing the KEYS — a changed blob, a bumped version or a new hash
    prove nothing about the key inside. The author comes back too because it is
    the era stamp the leg derives from: a blob published before the ceremony
    still names the predecessor even after the succession moved the row, so the
    flip is directly assertable::

        before, _ = open_key_blob(sub_seed, api.subscription_key_blob(a, t)["blob_data"])
        ...  # ceremony + the successor's first session
        after, author = open_key_blob(sub_seed, api.subscription_key_blob(heir, t)["blob_data"])
        assert after != before and author.hex() == successor_id

    Rides the same ``fauna_core::subscription::crypto`` unwrap every app rides,
    for :func:`build_authoring_delegation_cert`'s stated reason: the bug class
    here is a client and a nest disagreeing about the envelope, which a
    test-only reimplementation would agree with itself about.

    Raises if the blob does not decode, or carries no entry for this subscriber
    — the latter is a real finding (a rotation that dropped a paying member),
    never a quiet ``None``.
    """
    if not _HAS_KEYBLOB_OPEN:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_keyblob_open`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    blob = bytes(blob_data)
    if not blob:
        raise ValueError("blob_data is empty — key_blob.get returned no blob")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    blob_arr = (ctypes.c_uint8 * len(blob))(*blob)
    out = _FfiBuffer()
    rc = _lib.fauna_keyblob_open(
        sec_arr, 32,
        blob_arr, len(blob),
        ctypes.byref(out),
    )
    packed = _take_buffer(rc, out, "fauna_keyblob_open")
    if len(packed) != 64:
        raise RuntimeError(
            f"fauna_keyblob_open returned {len(packed)} bytes, expected 64 "
            f"(32-byte period key || 32-byte blob author)"
        )
    return packed[:32], packed[32:]


def cid_of_post_id(post_id_hex: str) -> bytes:
    """The 36-byte IPLD CID of a post, from the 32-byte content-row id hex that
    ``fauna.posts.create`` returns.

    A post's row id IS its record CID's digest (``post_id == record_cid.digest()``
    — ``bins/fauna-nest/src/segments/post.rs``), so the CID is just that digest
    behind the standard ``v1 + dag-cbor + blake3-256 + len 32`` prefix. Use it to
    turn a created post's id into the ``reply_to`` :func:`build_post` wants.
    """
    digest = bytes.fromhex(post_id_hex)
    if len(digest) != 32:
        raise ValueError(f"post id must be a 32-byte hex digest, got {len(digest)}")
    return bytes([0x01, 0x71, 0x1E, 0x20]) + digest


def build_authoring_delegation_cert(
    identity_secret: bytes,
    k_pub: bytes,
    capabilities: list[str] | None = None,
    created_at_micros: int = 0,
    expires_at_micros: int = 0,
) -> bytes:
    """Mint a D10 delegated-authoring cert (``atproto-pds-full.md`` § D10).

    The bytes go straight into
    ``fauna.bridges.atproto.provision_authoring_delegation``'s ``cert`` field.
    This wraps the SAME shared-Rust minter all 7 apps use
    (``fauna_client_bridges::atproto_delegation``), so the cert a test provisions
    is byte-identical to one a real client mints — a tier_3 write test proves
    nothing if the authorization on the path is a test-only reimplementation.

    identity_secret: the account's 32-byte Ed25519 identity seed (it signs the
        cert; its public half is the grantor).
    k_pub: the 32-byte authoring sub-key from
        ``fauna.bridges.atproto.fetch_authoring_key`` — fetch it FIRST, the nest
        checks the cert names that exact key.
    capabilities: subset of ``["Post", "UpdateProfile"]``; ``None`` ⇒ ``["Post"]``.
    created_at_micros / expires_at_micros: epoch MICROSECONDS —
        ``fauna_core::data::Timestamp``'s unit. Milliseconds here would mint a
        cert the ingest gate reads as decades expired (its step-5 check compares
        the cert against the signed post's own microsecond ``created_at``), so
        every post it authorizes would be rejected. ``expires_at_micros=0``
        mints a non-expiring delegation, still revocable from the client.
    """
    if not _HAS_ATPROTO_DELEGATION_CERT:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_atproto_delegation_cert_build`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(identity_secret) != 32:
        raise ValueError("identity_secret must be 32 bytes")
    if len(k_pub) != 32:
        raise ValueError("k_pub must be 32 bytes")

    sec_arr = (ctypes.c_uint8 * 32)(*identity_secret)
    k_arr = (ctypes.c_uint8 * 32)(*k_pub)
    caps_json = json.dumps(capabilities).encode("utf-8") if capabilities else None
    out = _FfiBuffer()
    rc = _lib.fauna_atproto_delegation_cert_build(
        sec_arr, 32,
        k_arr, 32,
        caps_json,
        ctypes.c_uint64(created_at_micros),
        ctypes.c_uint64(expires_at_micros),
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_atproto_delegation_cert_build")


def build_post(
    secret: bytes,
    body: str,
    tags: list[str] | None = None,
    reply_to: bytes | None = None,
) -> bytes:
    """Build + sign a feed Post, return BARE bytes.

    The result is the raw signed-post body carried by the
    ``fauna.posts.create`` WS-RPC kind (formerly the body of the deleted
    ``POST /api/v1/feeds/{id}/posts`` / ``POST /api/v1/posts`` REST twins).
    The nest's ingest pipeline auto-indexes the post into matching feeds.

    secret: 32-byte Ed25519 seed.
    tags: optional list of tag strings (without the ``#`` prefix).
    reply_to: optional 36-byte post CID — makes the post a reply (adds a
        ``Reference::Reply``). Build it from a created post's id with
        :func:`cid_of_post_id`.
    """
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    if reply_to is not None and len(reply_to) != 36:
        raise ValueError("reply_to must be a 36-byte CID")

    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    tags_json = json.dumps(tags).encode("utf-8") if tags else None
    reply_arr = None
    reply_len = 0
    if reply_to is not None:
        reply_arr = (ctypes.c_uint8 * 36)(*reply_to)
        reply_len = 36
    out = _FfiBuffer()
    rc = _lib.fauna_post_build(
        sec_arr, 32,
        body.encode("utf-8"),
        tags_json,
        reply_arr, reply_len,
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_post_build")


def content_cid(data: bytes) -> str:
    """Fauna content CID of ``data``, base32 — the ``{cid_b32}`` path segment of
    ``PUT|GET /api/v1/blob/{cid_b32}``.

    CIDv1 + raw codec (``0x55``) + blake3-256 multihash, the shape
    ``fauna_cbor::Cid::of_raw`` produces (the twin of :func:`cid_of_post_id`,
    which uses the dag-cbor codec ``0x71`` because a post id names an encoded
    value rather than opaque bytes).
    """
    import blake3

    raw = bytes([0x01, 0x55, 0x1E, 0x20]) + blake3.blake3(data).digest()
    return "b" + base64.b32encode(raw).decode("ascii").lower().rstrip("=")


def build_post_with_media(
    secret: bytes,
    body: str,
    media: list[dict],
) -> bytes:
    """Build + sign a feed Post with image attachments, return BARE bytes.

    ``media`` is a list of descriptors ``{"blob_cid", "mime", "size_bytes"}``
    plus optional ``"width"``/``"height"``. Each ``blob_cid`` must name bytes
    already uploaded to the nest (``PUT /api/v1/blob/{cid_b32}``): the post is a
    signed claim about those bytes, so building one for a blob the nest does not
    hold would be a lie the signature carries. Get the CID with
    :func:`content_cid`.
    """
    if not _HAS_POST_BUILD_WITH_MEDIA:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_post_build_with_media`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    out = _FfiBuffer()
    rc = _lib.fauna_post_build_with_media(
        sec_arr, 32,
        body.encode("utf-8"),
        json.dumps(media).encode("utf-8"),
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_post_build_with_media")


def build_video_post(
    secret: bytes,
    manifest_cid: str,
    thumbnail_cid: str,
    segments: list[dict],
    duration_ms: int = 3000,
    aspect: tuple[int, int] = (16, 9),
) -> bytes:
    """Build + sign a video Post (``PostBody::Video``), return BARE bytes.

    ``segments`` is a list of ``{"blob_cid", "resolution", "byte_size"}`` plus
    optional ``"codec"``/``"bitrate"``, **in playback order within each
    resolution** — that order is what the ATProto projection concatenates. Every
    ``blob_cid`` must name bytes already uploaded to the nest
    (``PUT /api/v1/blob/{cid_b32}``): same signed-claim rule as
    :func:`build_post_with_media`. Get CIDs with :func:`content_cid`.

    A video post carries no text of its own — that is what makes the projection's
    "never commit a blank record" rule reachable.
    """
    if not _HAS_POST_BUILD_VIDEO:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_post_build_video`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    out = _FfiBuffer()
    payload = {
        "manifest_cid": manifest_cid,
        "thumbnail_cid": thumbnail_cid,
        "duration_ms": duration_ms,
        "aspect_width": aspect[0],
        "aspect_height": aspect[1],
        "segments": segments,
    }
    rc = _lib.fauna_post_build_video(
        sec_arr, 32,
        json.dumps(payload).encode("utf-8"),
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_post_build_video")


def build_profile_with_pictures(
    secret: bytes,
    display_name: str | None = None,
    bio: str | None = None,
    avatar_cid: str | None = None,
    banner_cid: str | None = None,
) -> bytes:
    """Build + sign a ``Profile``, return the ``fauna.profile.set`` body.

    ``avatar_cid`` / ``banner_cid`` name bytes already uploaded to the nest
    (``PUT /api/v1/blob/{cid_b32}``) — same rule as
    :func:`build_post_with_media`: the profile is a signed claim about those
    bytes. Get the CID with :func:`content_cid`. Passing ``None`` for a picture
    is how a profile with no picture — or a *cleared* one — is expressed.
    """
    if not _HAS_PROFILE_BUILD_WITH_PICTURES:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_profile_build_with_pictures`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    out = _FfiBuffer()

    def _c(s: str | None) -> bytes | None:
        return None if s is None else s.encode("utf-8")

    rc = _lib.fauna_profile_build_with_pictures(
        sec_arr, 32,
        _c(display_name), _c(bio), _c(avatar_cid), _c(banner_cid),
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_profile_build_with_pictures")


def build_gated_post(
    secret: bytes,
    preview: str,
    full_body: str,
    tier: str,
    tier_rank: int,
    key_blob_ref: bytes,
    period_key: bytes,
) -> tuple[bytes, bytes]:
    """Build + sign a tier-gated Post (web paywall / gated-content fixtures).

    Returns ``(post_bytes, encrypted_blob)``: the ``fauna.posts.create`` body
    (whose ``GatedInfo`` carries ``encrypted_ref`` = BLAKE3 of the blob, the
    tier, and the random ``seal_id`` derive input) plus the sealed full-body
    blob to upload to the nest blob store. Wraps the shared
    ``fauna_client_core::post::build_gated_post`` seal helper.
    """
    if len(secret) != 32 or len(key_blob_ref) != 32 or len(period_key) != 32:
        raise ValueError("secret, key_blob_ref, and period_key must be 32 bytes")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    kbr_arr = (ctypes.c_uint8 * 32)(*key_blob_ref)
    pk_arr = (ctypes.c_uint8 * 32)(*period_key)
    out_post = _FfiBuffer()
    out_blob = _FfiBuffer()
    rc = _lib.fauna_post_build_gated(
        sec_arr, 32,
        preview.encode("utf-8"),
        full_body.encode("utf-8"),
        tier.encode("utf-8"),
        tier_rank,
        kbr_arr,
        pk_arr,
        ctypes.byref(out_post),
        ctypes.byref(out_blob),
    )
    post_bytes = _take_buffer(rc, out_post, "fauna_post_build_gated")
    blob_bytes = _take_buffer(rc, out_blob, "fauna_post_build_gated")
    return post_bytes, blob_bytes


def _require_room_fixtures() -> None:
    if not _HAS_ROOM_FIXTURES:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no community-room fixtures "
            "(`fauna_room_build_birth` and siblings). Run `just e2e-ffi` to rebuild it."
        )


def _u8(data: bytes):
    return (ctypes.c_uint8 * max(len(data), 1))(*data)


def build_room_birth(secret: bytes, name: str) -> tuple[bytes, bytes, bytes]:
    """A community room's birth record for its founder: ``(salt, policy,
    reception_pubkey)`` — a fresh binding birth salt, the signed initial
    ``RoomPolicy`` and a fresh group-reception public key, everything
    ``fauna.conversations.room.create`` carries. Wraps
    ``fauna_mls::room_policy``."""
    _require_room_fixtures()
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    salt = (ctypes.c_uint8 * 32)()
    out_policy = _FfiBuffer()
    out_key = _FfiBuffer()
    rc = _lib.fauna_room_build_birth(
        _u8(secret), 32, name.encode("utf-8"),
        salt, ctypes.byref(out_policy), ctypes.byref(out_key),
    )
    policy = _take_buffer(rc, out_policy, "fauna_room_build_birth")
    key = _take_buffer(rc, out_key, "fauna_room_build_birth")
    return bytes(salt), policy, key


def build_room_generation_mint(
    secret: bytes,
    targets: list[tuple[bytes, bytes, bytes]],
    parents: list[bytes],
    minted_at_ms: int,
) -> tuple[bytes, bytes, bytes]:
    """One community-room generation mint over ``targets`` — each
    ``(entry_id, actor, reception_pubkey)`` as ``room.list_roster`` reads them
    back — parented on ``parents`` (empty for the first mint). Returns
    ``(mint, gen_key, generation_id)``: the ``room.publish_generation`` record,
    the 32-byte key the room's posts seal under, and its id. Wraps the shared
    ``build_group_mint``."""
    _require_room_fixtures()
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    entry_ids = b"".join(t[0] for t in targets)
    actors = b"".join(t[1] for t in targets)
    keys = b"".join(t[2] for t in targets)
    lens = (ctypes.c_uint32 * max(len(targets), 1))(*[len(t[2]) for t in targets])
    parent_bytes = b"".join(parents)
    out_mint = _FfiBuffer()
    gen_key = (ctypes.c_uint8 * 32)()
    gen_id = (ctypes.c_uint8 * 32)()
    rc = _lib.fauna_room_build_generation_mint(
        _u8(secret), 32,
        len(targets), _u8(entry_ids), _u8(actors), lens, _u8(keys),
        _u8(parent_bytes), len(parents),
        minted_at_ms,
        ctypes.byref(out_mint), gen_key, gen_id,
    )
    mint = _take_buffer(rc, out_mint, "fauna_room_build_generation_mint")
    return mint, bytes(gen_key), bytes(gen_id)


def build_room_post(
    secret: bytes,
    preview: str,
    full_body: str,
    room: bytes,
    generation: bytes,
    gen_key: bytes,
) -> tuple[bytes, bytes]:
    """Build + sign a room-restricted Post addressed to a community room:
    ``(post_bytes, encrypted_blob)``, as :func:`build_gated_post` returns them
    — the teaser in the clear, ``full_body`` sealed under the room's generation
    key. Wraps ``fauna_client_core::post::build_room_post_at``."""
    _require_room_fixtures()
    if len(secret) != 32 or len(room) != 32 or len(generation) != 32 or len(gen_key) != 32:
        raise ValueError("secret, room, generation and gen_key must be 32 bytes")
    out_post = _FfiBuffer()
    out_blob = _FfiBuffer()
    rc = _lib.fauna_post_build_room(
        _u8(secret), 32,
        preview.encode("utf-8"), full_body.encode("utf-8"),
        _u8(room), _u8(generation), _u8(gen_key),
        ctypes.byref(out_post), ctypes.byref(out_blob),
    )
    post = _take_buffer(rc, out_post, "fauna_post_build_room")
    blob = _take_buffer(rc, out_blob, "fauna_post_build_room")
    return post, blob


def sign_room_labelers(secret: bytes, room: bytes, version: int, labelers: list[bytes]) -> bytes:
    """The owner's signed labeler set for ``room`` at ``version`` — the
    ``labelers`` bytes of ``fauna.conversations.room.set_labelers``."""
    _require_room_fixtures()
    if len(secret) != 32 or len(room) != 32:
        raise ValueError("secret and room must be 32 bytes")
    out = _FfiBuffer()
    ids = b"".join(labelers)
    rc = _lib.fauna_room_sign_labelers(
        _u8(secret), 32, _u8(room), version, _u8(ids), len(labelers), ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_room_sign_labelers")


def _require_room_join_fixtures() -> None:
    if not _HAS_ROOM_JOIN_FIXTURES:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no room-join fixtures "
            "(`fauna_room_sign_member_invite` and its sibling). Run `just e2e-ffi` to rebuild it."
        )


def sign_room_member_invite(secret: bytes, room: bytes, invitee: bytes, policy_version: int) -> bytes:
    """The inviter's signed invitation of ``invitee`` into ``room`` as a member,
    read under policy ``policy_version`` — the ``invite`` bytes of
    ``fauna.conversations.room.invite``. Wraps ``fauna_mls::room_policy::RoomInvite``."""
    _require_room_join_fixtures()
    if len(secret) != 32 or len(room) != 32 or len(invitee) != 32:
        raise ValueError("secret, room and invitee must be 32 bytes")
    out = _FfiBuffer()
    rc = _lib.fauna_room_sign_member_invite(
        _u8(secret), 32, _u8(room), _u8(invitee), policy_version, ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_room_sign_member_invite")


def mint_room_reception_pubkey() -> bytes:
    """A fresh group-reception public key — the wrap target a joiner names in
    ``fauna.conversations.room.accept_invite`` (its secret half is dropped)."""
    _require_room_join_fixtures()
    out = _FfiBuffer()
    rc = _lib.fauna_room_mint_reception_pubkey(ctypes.byref(out))
    return _take_buffer(rc, out, "fauna_room_mint_reception_pubkey")


def build_room_message_envelope(
    secret: bytes,
    room: bytes,
    generation: bytes,
    gen_key: bytes,
    text: str,
    sent_at_ms: int,
    *,
    claimed_author: bytes | None = None,
) -> bytes:
    """One community-room text message as a member's engine sends it: the
    signer signs the ``(room, generation, author, sent_at_ms, body)`` core and
    it is sealed under the generation key into the ``RoomSealed`` envelope —
    the ``envelope`` bytes of ``fauna.conversations.channel.send``.
    ``claimed_author`` relabels the signed core to another author (a message
    sealed in another member's name, the attribution rule's negative). Wraps
    ``fauna_mls::room_message``."""
    if not _HAS_ROOM_MESSAGE_FIXTURE:
        raise RuntimeError(
            "libfauna_ffi is stale: it has no `fauna_room_build_message_envelope`. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32 or len(room) != 32 or len(generation) != 32 or len(gen_key) != 32:
        raise ValueError("secret, room, generation and gen_key must be 32 bytes")
    if claimed_author is not None and len(claimed_author) != 32:
        raise ValueError("claimed_author must be 32 bytes")
    out = _FfiBuffer()
    rc = _lib.fauna_room_build_message_envelope(
        _u8(secret), 32, _u8(room), _u8(generation), _u8(gen_key),
        text.encode("utf-8"), sent_at_ms,
        _u8(claimed_author) if claimed_author is not None else None,
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_room_build_message_envelope")


def build_post_grant(
    owner: bytes,
    grant_id: bytes,
    holder_pubkey: bytes,
    holder_mlkem_ek: bytes | None,
    epoch_start: int,
    epoch_end: int,
    tier: str,
    period_key: bytes,
) -> bytes:
    """Build the canonical-CBOR capability GrantBlob wrapping a tier period
    key to the web-serve holder — the ``fauna.capabilities.mint`` grant_blob
    for a ``content.read{post:tier}`` scope. ``holder_mlkem_ek`` selects the
    X-Wing hybrid wrap when the holder published one (None = classical)."""
    if len(owner) != 32 or len(grant_id) != 16 or len(holder_pubkey) != 32 or len(period_key) != 32:
        raise ValueError("owner/holder/period_key must be 32 bytes; grant_id 16")
    owner_arr = (ctypes.c_uint8 * 32)(*owner)
    grant_arr = (ctypes.c_uint8 * 16)(*grant_id)
    holder_arr = (ctypes.c_uint8 * 32)(*holder_pubkey)
    pk_arr = (ctypes.c_uint8 * 32)(*period_key)
    if holder_mlkem_ek:
        ek_arr = (ctypes.c_uint8 * len(holder_mlkem_ek))(*holder_mlkem_ek)
        ek_len = len(holder_mlkem_ek)
    else:
        ek_arr = None
        ek_len = 0
    out = _FfiBuffer()
    rc = _lib.fauna_capability_build_post_grant(
        owner_arr,
        grant_arr,
        holder_arr,
        ek_arr,
        ek_len,
        epoch_start,
        epoch_end,
        tier.encode("utf-8"),
        pk_arr,
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_capability_build_post_grant")


def seal_folder_file(
    content: bytes, content_key: bytes | None
) -> tuple[bytes, list[tuple[bytes, bytes]]]:
    """Chunk (and, when ``content_key`` is given, content-key-seal) a
    ``web``-mode folder file, returning ``(manifest_bytes, [(store_key, body),
    …])`` — the folder analogue of ``build_gated_post``.

    Upload each ``body`` to ``POST /api/v1/chunks`` with ``X-Content-Hash:
    store_key`` (the upload reply's ``hash`` must echo it: a sealed body is
    keyed by its own ``blake3``, a plaintext body is FRAMED and keyed by the
    plaintext hash it unframes to); upload ``manifest_bytes`` to ``POST /api/v1/manifests`` and
    record the returned manifest hash via ``fauna.sync.changes.record``.

    ``content_key``: ``None`` = a plaintext (public) set — store key == plaintext
    chunk hash. 32 bytes = a paywalled sealed set — chunks are ``chunk_crypto``
    AEAD ciphertext addressed by ciphertext hash via ``manifest.stored_hashes``
    (the M2 shape). Wraps the shared ``fauna_core`` chunk+seal path (the same
    code the nest's ``seed_synced_file`` test helper runs), so the harness never
    reimplements the chunk KDF.
    """
    if content_key is not None and len(content_key) != 32:
        raise ValueError("content_key must be 32 bytes or None")
    content_arr = (ctypes.c_uint8 * len(content))(*content)
    key_arr = (ctypes.c_uint8 * 32)(*content_key) if content_key is not None else None
    out = _FfiBuffer()
    rc = _lib.fauna_folder_seal_file(
        content_arr,
        len(content),
        key_arr,
        ctypes.byref(out),
    )
    bundle = _take_buffer(rc, out, "fauna_folder_seal_file")
    manifest_bytes, chunks = cbor2.loads(bundle)
    return manifest_bytes, [(bytes(store_key), bytes(body)) for store_key, body in chunks]


def seal_owner_file(
    secret: bytes, content: bytes
) -> tuple[bytes, list[tuple[bytes, bytes]]]:
    """``seal_folder_file`` for a file in an **owner-only** set: every chunk
    sealed under the owner root the actor's seed ``secret`` derives — the root
    an unbound set's writer seals under, and the one a private share link opens
    the manifest's hashes with. Same return shape; the root never leaves Rust."""
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    if not hasattr(_lib, "fauna_folder_seal_owner_file"):
        raise RuntimeError(
            "libfauna_ffi has no `fauna_folder_seal_owner_file` — it is stale. "
            "Run `just e2e-ffi` to rebuild it."
        )
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    content_arr = (ctypes.c_uint8 * len(content))(*content)
    out = _FfiBuffer()
    rc = _lib.fauna_folder_seal_owner_file(
        sec_arr, content_arr, len(content), ctypes.byref(out)
    )
    bundle = _take_buffer(rc, out, "fauna_folder_seal_owner_file")
    manifest_bytes, chunks = cbor2.loads(bundle)
    return manifest_bytes, [(bytes(store_key), bytes(body)) for store_key, body in chunks]


def unframe_chunk(body: bytes) -> bytes:
    """Strip one stored chunk body's frame through the shared strict unframe
    (``fauna_core::compress::unframe_strict_bounded``) — the framed half of
    what every file-sync reader runs before reassembly. Raises on a body with
    no frame prefix."""
    if not hasattr(_lib, "fauna_chunk_unframe"):
        raise RuntimeError(
            "libfauna_ffi lacks fauna_chunk_unframe — run `just e2e-ffi` to "
            "rebuild it"
        )
    body_arr = (ctypes.c_uint8 * len(body))(*body)
    out = _FfiBuffer()
    rc = _lib.fauna_chunk_unframe(body_arr, len(body), ctypes.byref(out))
    return _take_buffer(rc, out, "fauna_chunk_unframe")


def _folder_set_qualifier(set_name: str) -> str:
    """The `content.read{folder}` scope's `set` qualifier: the lowercase hex of the
    set's `set_name_hash`, never the plaintext name
    (`ScopeTuple::folder_set_qualifier`). The C-ABI takes the qualifier verbatim."""
    from helpers.set_names import set_name_hash

    return set_name_hash(set_name).hex()


def build_folder_grant(
    owner: bytes,
    grant_id: bytes,
    holder_pubkey: bytes,
    holder_mlkem_ek: bytes | None,
    epoch_start: int,
    epoch_end: int,
    set_name: str,
    version: int,
    content_key: bytes,
) -> bytes:
    """Build the canonical-CBOR capability GrantBlob wrapping a ``web``-mode file
    set's content key (one generation, ``epoch = version``) to the web-serve
    holder — the ``fauna.capabilities.mint`` grant_blob for a
    ``content.read{folder:set}`` scope. The folder twin of ``build_post_grant``
    and the Python analogue of the production ``mint_folder_grant``.
    ``holder_mlkem_ek`` selects the X-Wing hybrid wrap when the holder published
    one (None = classical)."""
    if (
        len(owner) != 32
        or len(grant_id) != 16
        or len(holder_pubkey) != 32
        or len(content_key) != 32
    ):
        raise ValueError("owner/holder/content_key must be 32 bytes; grant_id 16")
    owner_arr = (ctypes.c_uint8 * 32)(*owner)
    grant_arr = (ctypes.c_uint8 * 16)(*grant_id)
    holder_arr = (ctypes.c_uint8 * 32)(*holder_pubkey)
    ck_arr = (ctypes.c_uint8 * 32)(*content_key)
    if holder_mlkem_ek:
        ek_arr = (ctypes.c_uint8 * len(holder_mlkem_ek))(*holder_mlkem_ek)
        ek_len = len(holder_mlkem_ek)
    else:
        ek_arr = None
        ek_len = 0
    out = _FfiBuffer()
    rc = _lib.fauna_capability_build_folder_grant(
        owner_arr,
        grant_arr,
        holder_arr,
        ek_arr,
        ek_len,
        epoch_start,
        epoch_end,
        _folder_set_qualifier(set_name).encode("utf-8"),
        version,
        ck_arr,
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_capability_build_folder_grant")


def _u8(raw: bytes):
    return (ctypes.c_uint8 * len(raw))(*raw) if raw else None


def build_ext_kinds_grant(
    identity_seed: bytes,
    grant_id: bytes,
    holder_x25519: bytes,
    epoch_start: int,
    epoch_end: int,
    kinds: list[str],
    writer: bytes | None,
) -> bytes:
    """The owner's consent-time grant to a third-party principal over
    ``kinds`` (full ``ext.*`` strings) — the production
    ``mint_ext_kinds_grant`` over the delegable branch of ``identity_seed``
    (the owner's 32-byte Ed25519 seed). ``writer`` is the principal's attested
    Ed25519 key (a keyless ``content.write`` tuple per kind), None for a
    read-only grant. Returns the ``fauna.capabilities.mint`` grant_blob."""
    if len(identity_seed) != 32 or len(grant_id) != 16 or len(holder_x25519) != 32:
        raise ValueError("identity_seed/holder_x25519 must be 32 bytes; grant_id 16")
    if writer is not None and len(writer) != 32:
        raise ValueError("writer must be 32 bytes")
    out = _FfiBuffer()
    rc = _lib.fauna_capability_build_ext_kinds_grant(
        _u8(identity_seed),
        _u8(grant_id),
        _u8(holder_x25519),
        epoch_start,
        epoch_end,
        "\n".join(kinds).encode("utf-8"),
        _u8(writer) if writer is not None else None,
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_capability_build_ext_kinds_grant")


def build_consent_deposit_grant(
    identity_seed: bytes,
    grant_id: bytes,
    holder_x25519: bytes,
    writer_ed25519: bytes,
    epoch_start: int,
    epoch_end: int,
    scopes: list[str],
    folder: int | None,
) -> bytes:
    """The owner's consent-time keyless ``deposit`` grant to a third-party
    principal — the deposit arm of the production consent-time mint
    (``ext_consent::prepare_ext_consent_grant``) over the consent row's own
    ``scopes``, its bare folder-plane scopes qualified by the card's
    ``folder`` choice (``None`` for a qualified row), owned by the actor
    ``identity_seed`` (the owner's 32-byte Ed25519 seed) derives, each
    ``deposit`` tuple confined to the principal's attested ``writer_ed25519``.
    Returns the ``fauna.capabilities.mint`` grant_blob."""
    if (
        len(identity_seed) != 32
        or len(grant_id) != 16
        or len(holder_x25519) != 32
        or len(writer_ed25519) != 32
    ):
        raise ValueError(
            "identity_seed/holder_x25519/writer_ed25519 must be 32 bytes; grant_id 16"
        )
    if folder is not None and folder <= 0:
        raise ValueError("folder must be a positive row id")
    out = _FfiBuffer()
    rc = _lib.fauna_capability_build_consent_deposit_grant(
        _u8(identity_seed),
        _u8(grant_id),
        _u8(holder_x25519),
        _u8(writer_ed25519),
        epoch_start,
        epoch_end,
        "\n".join(scopes).encode("utf-8"),
        folder or 0,
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_capability_build_consent_deposit_grant")


def build_identity_op_grant(
    identity_seed: bytes,
    grant_id: bytes,
    holder_x25519: bytes,
    epoch_start: int,
    epoch_end: int,
    class_name: str,
) -> bytes:
    """The owner's keyless ``identity.op`` grant to a third-party principal
    naming one oracle operation class (``atproto.service_auth``, …), owned by
    the actor ``identity_seed`` (the owner's 32-byte Ed25519 seed) derives. A
    sovereign or unknown class is refused. Returns the
    ``fauna.capabilities.mint`` grant_blob."""
    if len(identity_seed) != 32 or len(grant_id) != 16 or len(holder_x25519) != 32:
        raise ValueError("identity_seed/holder_x25519 must be 32 bytes; grant_id 16")
    out = _FfiBuffer()
    rc = _lib.fauna_capability_build_identity_op_grant(
        _u8(identity_seed),
        _u8(grant_id),
        _u8(holder_x25519),
        epoch_start,
        epoch_end,
        class_name.encode("utf-8"),
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_capability_build_identity_op_grant")


def ext_kind_seal_row(
    grant_blob: bytes,
    holder_secret: bytes,
    writer_secret: bytes,
    kind: str,
    key: str,
    value: bytes,
    writer_seq: int,
    at_ms: int,
    tombstone: bool = False,
) -> tuple[bytes, bytes]:
    """Seal one ``latest-wins`` row of ``kind`` as the principal: open the
    kind's pair from ``grant_blob`` with the holder's X25519 secret, seal under
    ``ext:<kind>`` signed by the writer's Ed25519 seed. Returns
    ``(item_key, envelope)`` — the two sealed fields of a
    ``fauna.account.state.put``. ``tombstone`` seals the deletion of ``key``
    instead (the payload's tombstone marker; ``value`` is then ignored)."""
    if len(holder_secret) != 32 or len(writer_secret) != 32:
        raise ValueError("holder_secret/writer_secret must be 32 bytes")
    out = _FfiBuffer()
    rc = _lib.fauna_ext_kind_seal_row(
        _u8(grant_blob),
        len(grant_blob),
        _u8(holder_secret),
        _u8(writer_secret),
        kind.encode("utf-8"),
        key.encode("utf-8"),
        _u8(value),
        len(value),
        writer_seq,
        at_ms,
        1 if tombstone else 0,
        ctypes.byref(out),
    )
    sealed = cbor2.loads(_take_buffer(rc, out, "fauna_ext_kind_seal_row"))
    return bytes(sealed["item_key"]), bytes(sealed["envelope"])


def ext_kind_open_row(
    grant_blob: bytes,
    holder_secret: bytes,
    kind: str,
    writer_id: bytes,
    writer_seq: int,
    item_key: bytes,
    envelope: bytes,
) -> tuple[str, bytes]:
    """Open one ``ext:<kind>`` row as the principal: the kind's pair out of
    ``grant_blob`` with the holder's X25519 secret, the envelope at its
    coordinates (``writer_id``, ``writer_seq``). Returns ``(key, value)``;
    raises when the grant's pair does not open the row."""
    if not hasattr(_lib, "fauna_ext_kind_open_row"):
        raise RuntimeError(
            "libfauna_ffi has no `fauna_ext_kind_open_row` — it is stale. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(holder_secret) != 32 or len(writer_id) != 32 or len(item_key) != 32:
        raise ValueError("holder_secret/writer_id/item_key must be 32 bytes")
    out = _FfiBuffer()
    rc = _lib.fauna_ext_kind_open_row(
        _u8(grant_blob),
        len(grant_blob),
        _u8(holder_secret),
        kind.encode("utf-8"),
        _u8(writer_id),
        writer_seq,
        _u8(item_key),
        _u8(envelope),
        len(envelope),
        ctypes.byref(out),
    )
    opened = cbor2.loads(_take_buffer(rc, out, "fauna_ext_kind_open_row"))
    return bytes(opened["key"]).decode("utf-8"), bytes(opened["value"])


def build_personalization_grant(
    identity_seed: bytes,
    grant_id: bytes,
    holder_x25519: bytes,
    epoch_start: int,
    epoch_end: int,
) -> bytes:
    """The owner's ``fauna:personalization:rw`` grant twin to a third-party
    principal — the production ``mint_personalization_grant`` over the
    delegable branch of ``identity_seed`` (the owner's 32-byte Ed25519 seed):
    the registry kind's and the model kind's pairs. Returns the
    ``fauna.capabilities.mint`` grant_blob."""
    if len(identity_seed) != 32 or len(grant_id) != 16 or len(holder_x25519) != 32:
        raise ValueError("identity_seed/holder_x25519 must be 32 bytes; grant_id 16")
    out = _FfiBuffer()
    rc = _lib.fauna_capability_build_personalization_grant(
        _u8(identity_seed),
        _u8(grant_id),
        _u8(holder_x25519),
        epoch_start,
        epoch_end,
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_capability_build_personalization_grant")


def account_state_seal_delegable_row(
    identity_seed: bytes,
    writer_secret: bytes,
    kind: str,
    key: str,
    value: bytes,
    writer_seq: int,
) -> tuple[bytes, bytes]:
    """Seal one row of a delegable ``kind`` under ``state`` as the owner: the
    pair of the owner's delegable branch, signed by ``writer_secret``.
    Returns ``(item_key, envelope)`` — the sealed fields of the owner's
    ``fauna.account.state.put``."""
    if len(identity_seed) != 32 or len(writer_secret) != 32:
        raise ValueError("identity_seed/writer_secret must be 32 bytes")
    out = _FfiBuffer()
    rc = _lib.fauna_account_state_seal_delegable_row(
        _u8(identity_seed),
        _u8(writer_secret),
        kind.encode("utf-8"),
        key.encode("utf-8"),
        _u8(value),
        len(value),
        writer_seq,
        ctypes.byref(out),
    )
    sealed = cbor2.loads(_take_buffer(rc, out, "fauna_account_state_seal_delegable_row"))
    return bytes(sealed["item_key"]), bytes(sealed["envelope"])


def personalization_open_state_row(
    grant_blob: bytes,
    holder_secret: bytes,
    writer_id: bytes,
    writer_seq: int,
    item_key: bytes,
    envelope: bytes,
) -> dict:
    """Open one listed ``state`` row as a ``fauna:personalization:rw``
    principal, with the pairs its grant twin wraps to ``holder_secret``.
    Returns ``{"kind", "key", "value"}``; raises when no granted pair opens
    it — the delegable scope is kind-blinded, so every other kind's row."""
    if len(holder_secret) != 32 or len(writer_id) != 32 or len(item_key) != 32:
        raise ValueError("holder_secret/writer_id/item_key must be 32 bytes")
    out = _FfiBuffer()
    rc = _lib.fauna_personalization_open_state_row(
        _u8(grant_blob),
        len(grant_blob),
        _u8(holder_secret),
        _u8(writer_id),
        writer_seq,
        _u8(item_key),
        _u8(envelope),
        len(envelope),
        ctypes.byref(out),
    )
    opened = cbor2.loads(_take_buffer(rc, out, "fauna_personalization_open_state_row"))
    return {
        "kind": bytes(opened["kind"]).decode("utf-8"),
        "key": bytes(opened["key"]).decode("utf-8"),
        "value": bytes(opened["value"]),
    }


def _open_owner_blob(fn_name: str, secret: bytes, blob: bytes):
    if not hasattr(_lib, fn_name):
        raise RuntimeError(
            f"libfauna_ffi has no `{fn_name}` — it is stale, or not the "
            "`e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    out = _FfiBuffer()
    rc = getattr(_lib, fn_name)(_u8(secret), _u8(blob), len(blob), ctypes.byref(out))
    return cbor2.loads(_take_buffer(rc, out, fn_name))


def personalization_open_topic_model(secret: bytes, blob: bytes) -> dict:
    """Open a sealed trained-topic model blob as its owner (seed ``secret``),
    through the production ``unseal_topic_model`` under the keys
    ``FeedManager`` seals with. Returns ``{"markers": {post_id_hex: verb},
    "example_count": n, "engagement_count": m}`` (explicit, then
    engagement-taught documents), ``verb`` ``"more-like-this"`` / ``"less-like-this"``;
    raises when the seed does not open it."""
    return _open_owner_blob("fauna_personalization_open_topic_model", secret, blob)


def personalization_open_cue_rollup(secret: bytes, blob: bytes) -> dict:
    """Open a sealed ``cues:v1`` engagement rollup as its owner (seed
    ``secret``), through the production ``unseal_cue_rollup``. Returns
    ``{content_id: verdict}``, ``verdict`` ``"watch-complete"`` / ``"skip"``."""
    return _open_owner_blob("fauna_personalization_open_cue_rollup", secret, blob)


def bridged_seal_for_user(
    recipient_x25519: bytes, mlkem_ek: bytes | None, plaintext: bytes
) -> bytes:
    """Seal one bridged message as a bridge principal does — to the user's
    registered recipient key (``fauna.bridges.fetch_recipient_mls_pubkey``'s
    ``key``: its ``mls_pubkey`` and ``mlkem_ek``). The bytes a
    ``fauna.bridges.conversation.deposit`` carries as ``sealed_content``."""
    if len(recipient_x25519) != 32:
        raise ValueError("recipient_x25519 must be 32 bytes")
    ek = mlkem_ek or b""
    out = _FfiBuffer()
    rc = _lib.fauna_bridged_seal_for_user(
        _u8(recipient_x25519), _u8(ek), len(ek), _u8(plaintext), len(plaintext),
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_bridged_seal_for_user")


def bridged_open_as_bridge(bridge_secret: bytes, sealed: bytes) -> bytes:
    """Open one outbound bridged item with the bridge principal's X25519
    holder secret — what a bridge does with an item it drained through
    ``fauna.bridges.conversation.outbox.fetch``. Raises when the item does not
    open under that key."""
    if len(bridge_secret) != 32:
        raise ValueError("bridge_secret must be 32 bytes")
    out = _FfiBuffer()
    rc = _lib.fauna_bridged_open_as_bridge(
        _u8(bridge_secret), _u8(sealed), len(sealed), ctypes.byref(out)
    )
    return _take_buffer(rc, out, "fauna_bridged_open_as_bridge")


def build_folder_scope_wrap(
    owner: bytes,
    holder_pubkey: bytes,
    holder_mlkem_ek: bytes | None,
    set_name: str,
    version: int,
    content_key: bytes,
) -> bytes:
    """Build the canonical-CBOR ``WrappedScopeKey`` for ONE content-key generation
    of a ``content.read{folder:set}`` grant — the wire form each ``appended_keys``
    entry a ``fauna.capabilities.renew`` carries. Used to append a NEW generation's
    key to a standing grant (the rotation leg): the Python twin of the per-
    generation wrap the production ``rotate_paywall_grant`` re-provisions. The AAD
    binds ``(owner, content.read, folder, set, version)`` but not the grant id, so
    the wrap is valid appended to the live grant."""
    if len(owner) != 32 or len(holder_pubkey) != 32 or len(content_key) != 32:
        raise ValueError("owner/holder/content_key must be 32 bytes")
    owner_arr = (ctypes.c_uint8 * 32)(*owner)
    holder_arr = (ctypes.c_uint8 * 32)(*holder_pubkey)
    ck_arr = (ctypes.c_uint8 * 32)(*content_key)
    if holder_mlkem_ek:
        ek_arr = (ctypes.c_uint8 * len(holder_mlkem_ek))(*holder_mlkem_ek)
        ek_len = len(holder_mlkem_ek)
    else:
        ek_arr = None
        ek_len = 0
    out = _FfiBuffer()
    rc = _lib.fauna_capability_build_folder_scope_wrap(
        owner_arr,
        holder_arr,
        ek_arr,
        ek_len,
        _folder_set_qualifier(set_name).encode("utf-8"),
        version,
        ck_arr,
        ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_capability_build_folder_scope_wrap")


# ── The harness's networked seed exports (`libs/fauna-ffi/src/cabi/harness.rs`) ──
#
# Since writer-signed change records (`mls-group-key-material.md` § M2 →
# *Multi-writer* → *Writer-signed change records*, ruling (4)) the nest refuses
# an unsigned change record `signature_required`, so a fixture that seeds
# `sync_changes` rows over RPC sends them through these: the set born
# custody-first by the shared `create_set`, each record signed by the shared
# `RecordSigning` under the nonce the recorder's own custody holds. Python
# builds only the unsigned request; the statement and the signature are never
# re-derived here. Gated on fauna-ffi's `e2e-harness` feature (test surface,
# e2e convention 15) — bound defensively, like the seals above, so a library
# without them fails the one test that needs them.

_HARNESS_EXPORTS = (
    "fauna_harness_create_set",
    "fauna_harness_record_change",
    "fauna_harness_report_conflict",
    "fauna_harness_create_private_link",
    "fauna_harness_create_link",
)
_HAS_HARNESS = all(hasattr(_lib, name) for name in _HARNESS_EXPORTS)
if _HAS_HARNESS:
    for _name in _HARNESS_EXPORTS:
        _fn = getattr(_lib, _name)
        _fn.argtypes = [
            ctypes.c_char_p,                                   # nest base URL
            ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
            ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # dag-cbor request, len
            ctypes.POINTER(_FfiBuffer),                        # out: {"ok": reply} | {"err": RpcError}
        ]
        _fn.restype = ctypes.c_int32


def _harness_call(fn_name: str, nest_url: str, secret: bytes, request: dict):
    """Run one harness export and return the nest's decoded reply, or raise the
    nest's refusal as the same ``RpcCallError`` the harness's WS client raises
    (so a test asserts on the wire ``code`` whichever path sent the call)."""
    if not _HAS_HARNESS:
        raise RuntimeError(
            f"libfauna_ffi has no `{fn_name}` — it is stale, or not the "
            "`e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    body = cbor2.dumps(request, canonical=True)
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    req_arr = (ctypes.c_uint8 * len(body)).from_buffer_copy(body)
    out = _FfiBuffer()
    rc = getattr(_lib, fn_name)(
        nest_url.encode("utf-8"), sec_arr, 32, req_arr, len(body), ctypes.byref(out),
    )
    reply = cbor2.loads(_take_buffer(rc, out, fn_name))
    if "err" in reply:
        from clients._ws_rpc_core import _build_rpc_call_error

        raise _build_rpc_call_error(reply["err"])
    return reply["ok"]


def harness_create_set(nest_url: str, secret: bytes, request: dict) -> dict:
    """Create a set **custody-first** as the actor whose seed is ``secret``: the
    shared ``fauna_client_folders::create_set`` mints the set nonce into that
    actor's custody, then sends ``fauna.folders.create`` carrying it.
    ``request`` is the ``FolderCreateRequest`` map (no ``set_nonce`` — the
    helper mints it). Returns the ``FolderCreateReply``.

    A set born through a raw ``fauna.folders.create`` has no custody entry, so
    the owner app's launch reconcile mints a new nonce over the nest's copy and
    every row signed under the old one stops verifying — so every set a signed
    seed records into must be born here.

    Custody is the account plane's, so the call hosts the account store for its
    own length, as an app does, and fails unless the nonce reads back off the
    nest afterwards. **Side effect on the account:** each call enrolls one more
    fleet device, and the account gains one self-registered ``sync_devices``
    row (the same id every call). A test that counts the account's devices, or
    runs it at its device cap, creates its sets through the app instead."""
    return _harness_call("fauna_harness_create_set", nest_url, secret, request)


def harness_record_change(nest_url: str, secret: bytes, request: dict) -> dict:
    """Send ``fauna.sync.changes.record`` **signed**, as the actor whose seed is
    ``secret``: the set nonce resolved from that actor's roster + custody, the
    request signed by the shared ``RecordSigning`` with the identity key.
    ``request`` is the unsigned ``SyncChangeRecordRequest`` map. Returns the
    ``SyncChangeRecordReply`` (``{seq}``). Raises locally, before sending, when
    the recorder's custody holds no nonce for the set."""
    return _harness_call("fauna_harness_record_change", nest_url, secret, request)


def harness_create_private_link(
    nest_url: str,
    secret: bytes,
    manifest: bytes,
    filename: str,
    lifetime_secs: int,
    *,
    names: bytes | None = None,
) -> tuple[dict, str]:
    """Make a **private (fragment-keyed) share link** to a file, as the actor
    whose seed is ``secret``, through the shared
    ``ShareClient::create_private_link`` (``share-links.md`` § The private-file
    extension): the token minted, the key envelope sealed under a fresh link
    key, ``fauna.share.create`` sent, and the URL — ``<nest>/share/<token>#<key>``
    — revealed only against the nest's reply. ``manifest`` is the sealed wire
    manifest ``seal_owner_file`` returned (already uploaded). Returns
    ``(ShareRecord, url)``; the key exists only in that url.

    ``names`` (a 32-byte manifest hash) makes the token name a different
    manifest than the envelope was built over — the non-conforming shape a
    witness of the nest's own refusal needs; never set it otherwise."""
    record, url = _harness_call(
        "fauna_harness_create_private_link",
        nest_url,
        secret,
        [manifest, filename, lifetime_secs, None if names is None else bytes(names)],
    )
    return record, url


def harness_create_link(
    nest_url: str, secret: bytes, manifest_hash: bytes, filename: str, lifetime_secs: int
) -> tuple[dict, str]:
    """Make an ordinary (not fragment-keyed) **share link** to a file, as the
    actor whose seed is ``secret``, through the shared
    ``ShareClient::create_link``: the token minted, ``fauna.share.create``
    sent, and the URL revealed only against the nest's reply.
    ``manifest_hash`` is the 32-byte hash of the uploaded manifest. Returns
    ``(ShareRecord, url)``; a refusal raises the nest's ``RpcCallError``."""
    record, url = _harness_call(
        "fauna_harness_create_link",
        nest_url,
        secret,
        [bytes(manifest_hash), filename, lifetime_secs],
    )
    return record, url


def harness_mint_unregistered_link(
    nest_url: str, secret: bytes, manifest_hash: bytes, filename: str, lifetime_secs: int
) -> str:
    """Mint an ordinary public **share link that is never registered**, as the
    actor whose seed is ``secret`` — the token signed, the URL built, nothing
    sent (a client that crashed short of ``fauna.share.create``, or a seed
    holder keeping a link to itself). Only a witness of the nest's serve-side
    succession gate needs this; every other test makes links through
    :func:`harness_create_link`. Returns the URL."""
    return _harness_call(
        "fauna_harness_mint_unregistered_link",
        nest_url,
        secret,
        [bytes(manifest_hash), filename, lifetime_secs],
    )


def harness_report_conflict(nest_url: str, secret: bytes, request: dict) -> dict:
    """Send ``fauna.sync.conflicts.report`` as the actor whose seed is
    ``secret``, a pre-resolved report's winner head row **signed** by the shared
    ``RecordSigning::sign_report`` (an unresolved report goes out as is).
    ``request`` is the ``ConflictReportRequest`` map. Returns the
    ``ConflictReportReply``."""
    return _harness_call("fauna_harness_report_conflict", nest_url, secret, request)


_HAS_SHARE_VIEWER_OPEN = hasattr(_lib, "fauna_harness_share_viewer_open")
if _HAS_SHARE_VIEWER_OPEN:
    _lib.fauna_harness_share_viewer_open.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # dag-cbor request, len
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_harness_share_viewer_open.restype = ctypes.c_int32


def _share_viewer_open(url: str, manifest_reply: bytes, chunks):
    if not _HAS_SHARE_VIEWER_OPEN:
        raise RuntimeError(
            "libfauna_ffi has no `fauna_harness_share_viewer_open` — it is stale, "
            "or not the `e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    body = cbor2.dumps([url, manifest_reply, chunks], canonical=True)
    req_arr = (ctypes.c_uint8 * len(body)).from_buffer_copy(body)
    out = _FfiBuffer()
    rc = _lib.fauna_harness_share_viewer_open(req_arr, len(body), ctypes.byref(out))
    filename, chunk_count, plaintext = cbor2.loads(
        _take_buffer(rc, out, "fauna_harness_share_viewer_open")
    )
    return filename, chunk_count, plaintext


def share_viewer_open(url: str, fetch) -> tuple[str, bytes]:
    """Open a **private share link as its viewer page does**, with no browser:
    the shared ``fauna_client_share::viewer`` open (token signature, the
    manifest the token names, the envelope under the fragment's key) and
    assemble (each chunk against its plaintext hash, the whole against the
    file hash) — the functions the viewer's wasm runs. ``fetch(path_url)``
    performs each GET a stranger's browser would make (``<link>/manifest``,
    then ``<link>/chunk/<i>``) and returns the body; it never sees the
    fragment. Returns ``(filename, plaintext)``; raises on a link that does
    not open."""
    base = url.split("#", 1)[0]
    manifest_reply = fetch(f"{base}/manifest")
    _, count, _ = _share_viewer_open(url, manifest_reply, None)
    chunks = [fetch(f"{base}/chunk/{i}") for i in range(count)]
    filename, _, plaintext = _share_viewer_open(url, manifest_reply, chunks)
    return filename, bytes(plaintext)


_HAS_NOSTR_GIFT_WRAP = hasattr(_lib, "fauna_harness_nostr_gift_wrap_dm")
if _HAS_NOSTR_GIFT_WRAP:
    _lib.fauna_harness_nostr_gift_wrap_dm.argtypes = [
        ctypes.POINTER(ctypes.c_uint8),                    # sender_secret (32, secp256k1)
        ctypes.c_char_p,                                   # recipient (npub1… or 64 hex)
        ctypes.c_char_p,                                   # content
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_harness_nostr_gift_wrap_dm.restype = ctypes.c_int32


def nostr_gift_wrap_dm(sender_secret: bytes, recipient: str, content: str) -> dict:
    """Build a NIP-17 gift-wrapped DM as a far Nostr user would — ``content``
    from the holder of ``sender_secret`` (a secp256k1 secret) to ``recipient``
    (an ``npub1…`` or 64 hex) — through the shared ``nip17::wrap_dm``. Returns the
    kind-1059 event as the NIP-01 dict a relay ``EVENT`` frame carries."""
    if not _HAS_NOSTR_GIFT_WRAP:
        raise RuntimeError(
            "libfauna_ffi has no `fauna_harness_nostr_gift_wrap_dm` — it is stale, or "
            "not built with the `e2e-harness` feature (`just e2e-ffi`)"
        )
    if len(sender_secret) != 32:
        raise ValueError("sender_secret must be 32 bytes")
    out = _FfiBuffer()
    rc = _lib.fauna_harness_nostr_gift_wrap_dm(
        _u8(sender_secret), recipient.encode(), content.encode(), ctypes.byref(out)
    )
    return json.loads(_take_buffer(rc, out, "fauna_harness_nostr_gift_wrap_dm"))


# The outside-held Nostr key: sign, verify and the NIP-19 faces, all through
# the in-tree `fauna_bridge_nostr` (`src/cabi/harness.rs`). One availability
# flag for the four, since one `just e2e-ffi` build ships them together.
_HAS_NOSTR_KEYS = hasattr(_lib, "fauna_harness_nostr_sign_event")
if _HAS_NOSTR_KEYS:
    _lib.fauna_harness_nostr_sign_event.argtypes = [
        ctypes.POINTER(ctypes.c_uint8),                    # secret (32, secp256k1)
        ctypes.c_char_p,                                   # template (NIP-01 JSON, unsigned)
        ctypes.POINTER(_FfiBuffer),                        # out
    ]
    _lib.fauna_harness_nostr_sign_event.restype = ctypes.c_int32
    _lib.fauna_harness_nostr_verify_event.argtypes = [
        ctypes.c_char_p,                                   # event (NIP-01 JSON)
        ctypes.POINTER(_FfiBuffer),                        # out: true | false
    ]
    _lib.fauna_harness_nostr_verify_event.restype = ctypes.c_int32
    _lib.fauna_harness_nostr_keys.argtypes = [
        ctypes.POINTER(ctypes.c_uint8),                    # secret (32, secp256k1)
        ctypes.POINTER(_FfiBuffer),                        # out: {pubkey, npub, nsec}
    ]
    _lib.fauna_harness_nostr_keys.restype = ctypes.c_int32
    _lib.fauna_harness_nostr_npub_to_hex.argtypes = [
        ctypes.c_char_p,                                   # npub1…
        ctypes.POINTER(_FfiBuffer),                        # out: "<64 hex>"
    ]
    _lib.fauna_harness_nostr_npub_to_hex.restype = ctypes.c_int32


def _require_nostr_keys(name: str) -> None:
    if not _HAS_NOSTR_KEYS:
        raise RuntimeError(
            f"libfauna_ffi has no `{name}` — it is stale, or not built with the "
            "`e2e-harness` feature (`just e2e-ffi`)"
        )


def nostr_sign_event(secret: bytes, template: dict) -> dict:
    """Sign ``template`` (``kind``, ``created_at``, ``tags``, ``content`` — the
    shape NIP-07's ``signEvent`` takes and ``fauna.bridges.link_challenge``
    hands out) as the holder of ``secret``, a key held outside any nest. Returns
    the signed NIP-01 event dict."""
    _require_nostr_keys("fauna_harness_nostr_sign_event")
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    out = _FfiBuffer()
    rc = _lib.fauna_harness_nostr_sign_event(
        _u8(secret), json.dumps(template).encode(), ctypes.byref(out)
    )
    return json.loads(_take_buffer(rc, out, "fauna_harness_nostr_sign_event"))


def nostr_verify_event(event: dict) -> bool:
    """Whether ``event``'s id and schnorr signature check out, as any Nostr
    client checks an event before trusting it."""
    _require_nostr_keys("fauna_harness_nostr_verify_event")
    out = _FfiBuffer()
    rc = _lib.fauna_harness_nostr_verify_event(json.dumps(event).encode(), ctypes.byref(out))
    return json.loads(_take_buffer(rc, out, "fauna_harness_nostr_verify_event"))


def nostr_keys(secret: bytes) -> dict:
    """The NIP-19 faces of ``secret``'s key: ``{"pubkey": <64 hex>, "npub",
    "nsec"}``."""
    _require_nostr_keys("fauna_harness_nostr_keys")
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    out = _FfiBuffer()
    rc = _lib.fauna_harness_nostr_keys(_u8(secret), ctypes.byref(out))
    return json.loads(_take_buffer(rc, out, "fauna_harness_nostr_keys"))


def nostr_npub_to_hex(npub: str) -> str:
    """The 64-hex public key ``npub`` names — a linked identity, as
    ``fauna.bridges.list`` shows it, turned into a relay filter's ``authors``."""
    _require_nostr_keys("fauna_harness_nostr_npub_to_hex")
    out = _FfiBuffer()
    rc = _lib.fauna_harness_nostr_npub_to_hex(npub.encode(), ctypes.byref(out))
    return json.loads(_take_buffer(rc, out, "fauna_harness_nostr_npub_to_hex"))


# The user's held ATProto rotation key and the PLC tombstone it signs, through
# the in-tree `fauna_client_atproto` (`src/cabi/harness.rs`).
_HAS_ATPROTO_ROTATION = hasattr(_lib, "fauna_harness_atproto_retire")
if _HAS_ATPROTO_ROTATION:
    _lib.fauna_harness_atproto_rotation_key.argtypes = [
        ctypes.POINTER(_FfiBuffer),                        # out: {secret, did_key}
    ]
    _lib.fauna_harness_atproto_rotation_key.restype = ctypes.c_int32
    _lib.fauna_harness_atproto_retire.argtypes = [
        ctypes.c_char_p,                                   # directory base URL
        ctypes.c_char_p,                                   # did:plc:…
        ctypes.POINTER(ctypes.c_uint8),                    # secret (32, P-256 scalar)
        ctypes.c_char_p,                                   # its did:key:zDn…
        ctypes.POINTER(_FfiBuffer),                        # out: {prev_cid}
    ]
    _lib.fauna_harness_atproto_retire.restype = ctypes.c_int32


def _require_atproto_rotation(name: str) -> None:
    if not _HAS_ATPROTO_ROTATION:
        raise RuntimeError(
            f"libfauna_ffi has no `{name}` — it is stale, or not built with the "
            "`e2e-harness` feature (`just e2e-ffi`)"
        )


def atproto_rotation_key() -> dict:
    """A fresh ATProto user rotation key the caller HOLDS, generated by the
    apps' own keygen: ``{"secret": <64 hex>, "did_key": "did:key:zDn…"}``."""
    _require_atproto_rotation("fauna_harness_atproto_rotation_key")
    out = _FfiBuffer()
    rc = _lib.fauna_harness_atproto_rotation_key(ctypes.byref(out))
    return json.loads(_take_buffer(rc, out, "fauna_harness_atproto_rotation_key"))


def atproto_retire(directory_url: str, did: str, key: dict) -> str:
    """Publish ``did``'s PLC tombstone at ``directory_url``, signed with the
    held ``key`` (an :func:`atproto_rotation_key` dict) through the apps' own
    retirement steps — never a Python re-derivation of the signed op. Returns
    the CID the tombstone chained to (``""`` if the log was already retired):
    what ``fauna.bridges.atproto.record_tombstone`` reports. The caller owns
    the sweep-finished ordering (the export's doc says why)."""
    _require_atproto_rotation("fauna_harness_atproto_retire")
    secret = bytes.fromhex(key["secret"])
    out = _FfiBuffer()
    rc = _lib.fauna_harness_atproto_retire(
        directory_url.encode(), did.encode(), _u8(secret), key["did_key"].encode(),
        ctypes.byref(out),
    )
    return json.loads(_take_buffer(rc, out, "fauna_harness_atproto_retire"))["prev_cid"]


_HAS_CUSTODY_WITNESS = hasattr(_lib, "fauna_harness_sign_custody_witness")
if _HAS_CUSTODY_WITNESS:
    _lib.fauna_harness_sign_custody_witness.argtypes = [
        ctypes.POINTER(ctypes.c_uint8),                    # owner secret (32-byte Ed25519 seed)
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # grant_id, len
        ctypes.POINTER(ctypes.c_uint8),                    # custodian_key (32 bytes)
        ctypes.c_uint64,                                   # expires_at (microseconds)
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # removed device keys (32 each), len
        ctypes.POINTER(_FfiBuffer),                        # out: the witness bytes
    ]
    _lib.fauna_harness_sign_custody_witness.restype = ctypes.c_int32


def sign_custody_witness(
    owner_secret: bytes, grant_id: bytes, custodian_key: bytes, expires_at_us: int,
    removed_devices: tuple[bytes, ...] | list[bytes] = (),
) -> bytes:
    """The owner's custody witness for ``grant_id`` naming ``custodian_key``,
    signed by the account whose seed is ``owner_secret`` through the shared
    ``fauna_core::custody_grant::sign_custody_grant`` — never a Python
    re-derivation of the signed statement. Whole-account scope, expiring at
    ``expires_at_us`` (microseconds), naming each 32-byte key in
    ``removed_devices`` as a removed device (the re-minted grant a device
    removal deposits). Returns the canonical bytes a host deposits as
    ``fauna.custody.hosting.register``'s ``witness``."""
    if not _HAS_CUSTODY_WITNESS:
        raise RuntimeError(
            "libfauna_ffi has no `fauna_harness_sign_custody_witness` — it is "
            "stale, or not the `e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    if len(owner_secret) != 32 or len(custodian_key) != 32:
        raise ValueError("owner_secret and custodian_key must be 32 bytes")
    if any(len(k) != 32 for k in removed_devices):
        raise ValueError("every removed device key must be 32 bytes")
    removed = b"".join(bytes(k) for k in removed_devices)
    out = _FfiBuffer()
    rc = _lib.fauna_harness_sign_custody_witness(
        _u8(owner_secret), _u8(grant_id), len(grant_id), _u8(custodian_key),
        expires_at_us, _u8(removed), len(removed), ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_harness_sign_custody_witness")


_SEAT_EXPORTS = (
    "fauna_harness_machine_principal",
    "fauna_harness_mint_custody",
    "fauna_harness_revoke_custody",
    "fauna_harness_custodied_fleet_handshake",
    "fauna_harness_serve_set",
    "fauna_harness_answer_consent",
    "fauna_harness_enable_mail",
    "fauna_harness_calendar_make_event",
    "fauna_harness_topic_create",
    "fauna_harness_topic_train",
    "fauna_harness_cues_record_and_flush",
    "fauna_harness_topic_set_engagement",
    "fauna_harness_topic_train_engagement",
    "fauna_harness_topic_publish_model",
    "fauna_harness_device_removal",
    "fauna_harness_device_removal_linked",
    "fauna_harness_follow",
    "fauna_harness_author_pass",
)
for _name in _SEAT_EXPORTS:
    if hasattr(_lib, _name):
        _fn = getattr(_lib, _name)
        _fn.argtypes = [
            ctypes.c_char_p,                                   # owner's nest base URL
            ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # owner secret (32-byte seed), len
            ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # dag-cbor request, len
            ctypes.POINTER(_FfiBuffer),                        # out: {"ok": reply} | {"err": RpcError}
        ]
        _fn.restype = ctypes.c_int32


def _seat_call(fn_name: str, nest_url: str, secret: bytes, request: list):
    if not hasattr(_lib, fn_name):
        raise RuntimeError(
            f"libfauna_ffi has no `{fn_name}` — it is stale, or not the "
            "`e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    body = cbor2.dumps(request, canonical=True)
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    req_arr = (ctypes.c_uint8 * len(body)).from_buffer_copy(body)
    out = _FfiBuffer()
    rc = getattr(_lib, fn_name)(
        nest_url.encode("utf-8"), sec_arr, 32, req_arr, len(body), ctypes.byref(out),
    )
    reply = cbor2.loads(_take_buffer(rc, out, fn_name))
    if "err" in reply:
        from clients._ws_rpc_core import _build_rpc_call_error

        raise _build_rpc_call_error(reply["err"])
    return reply["ok"]


def harness_machine_principal(nest_url: str, owner_secret: bytes) -> tuple[bytes, bytes]:
    """Enroll one more machine of the account whose seed is ``owner_secret`` and
    return its principal as ``(writer_secret, device_authorization)`` — the
    carriage an app provisions its out-of-process File Provider host with (the
    DEBUG ``provision`` verb's last two arguments). The host keys the account
    plane's folder custody as that enrolled machine, so a headless File Provider
    run needs one before its engine opens a set. Like ``harness_create_set``,
    the account gains one fleet enrollment."""
    writer_secret, device_authorization = _seat_call(
        "fauna_harness_machine_principal", nest_url, owner_secret, [])
    return bytes(writer_secret), bytes(device_authorization)


def harness_mint_custody(
    nest_url: str, owner_secret: bytes, grant_id: bytes, custodian_key: bytes,
    window_start: int, window_end: int,
) -> dict:
    """Mint the owner's **custody capability row** on the owner's nest at
    ``nest_url`` — the half a custodian's handshake redeems the witness
    against — in the ceremony's own order: the signed Mint event recorded and
    published through the account runtime, the keyless blob released only
    against that published log, then ``fauna.capabilities.mint``. Whole-account
    scope, custodian ``custodian_key``, window in seconds. Returns the
    ``MintGrantReply``. Like ``harness_create_set``, the call hosts the account
    store for its length, so the account gains one fleet enrollment."""
    return _seat_call(
        "fauna_harness_mint_custody", nest_url, owner_secret,
        [grant_id, custodian_key, window_start, window_end])


def harness_revoke_custody(
    nest_url: str, owner_secret: bytes, grant_id: bytes, holder: bytes
) -> None:
    """Revoke that custody through the shared ``custody_acts::revoke_custody``:
    ``fauna.capabilities.revoke`` on the owner's nest, then the signed Revoke
    event recorded — the order every app's revoke control takes. Raises on any
    refusal."""
    _seat_call(
        "fauna_harness_revoke_custody", nest_url, owner_secret, [grant_id, holder])


def harness_custodied_fleet_handshake(
    nest_url: str, owner_secret: bytes, device_secret: bytes,
    cert_signer_secret: bytes | None = None,
) -> str:
    """One owner-fleet device's handshake at the CUSTODIAN nest at ``nest_url``
    — the shared ``mint_bearer_over_custodied_fleet_handshake``, claiming the
    account whose seed is ``owner_secret`` as its owner, its root-signed
    ``DeviceAuthorization`` signed by the owner (or by ``cert_signer_secret``,
    another account vouching for the device). Returns the bearer token; raises
    ``RpcCallError`` carrying the nest's code on a refusal."""
    if len(device_secret) != 32 or (cert_signer_secret is not None
                                    and len(cert_signer_secret) != 32):
        raise ValueError("device_secret and cert_signer_secret must be 32 bytes")
    return _seat_call(
        "fauna_harness_custodied_fleet_handshake", nest_url, owner_secret,
        [device_secret, cert_signer_secret])


def harness_serve_set(nest_url: str, owner_secret: bytes, set_name: str, enable: bool) -> None:
    """Serve (``enable``) or unserve one of the owner's **unshared** sets over
    WebDAV, as the owner's per-set toggle does, app-less: the shared
    ``FoldersAuthor::serve_enable`` — a genesis content key and the serve-on
    stamp in custody, then the nest's ``webdav_enabled`` flag — or
    ``serve_disable`` — the flag off, every principal's folder read twin over
    the set revoked, the key rotated, the serve-off stamped — then the
    MSEK-sealed ``WebdavKeysBlob`` re-provision a face runs, when the owner's
    mail custody holds an MSEK (``harness_enable_mail`` first), so a MUA's
    Basic mount sees the flip; without one it is skipped and only a
    principal's bearer read (which lends its own keys) sees the set. Like
    ``harness_create_set``, the call hosts the account store for its length
    (one fleet enrollment). Raises the nest's refusal as ``RpcCallError``."""
    _seat_call("fauna_harness_serve_set", nest_url, owner_secret, [set_name, enable])


def harness_topic_create(nest_url: str, secret: bytes, name: str) -> str:
    """Mint a trained topic named ``name`` as the actor whose seed is
    ``secret``, through the shared ``create_trained_topic`` every app's *New
    topic* runs — the registry entry written to the account store and
    published as the sealed ``fauna.state.personalization`` row. Fails unless a
    second, fresh seat reads the entry back off the nest. Returns the factor's
    composition key (``topic:<hex>``). Like ``harness_create_set``, the call
    hosts the account store (twice), so the account gains fleet enrollments."""
    return _seat_call("fauna_harness_topic_create", nest_url, secret, [name])


def harness_topic_train(
    nest_url: str, secret: bytes, factor_key: str, post_id_hex: str, verb: str
) -> str:
    """Mark the post ``post_id_hex`` ``verb`` (``"more-like-this"`` /
    ``"less-like-this"``) for the topic ``factor_key``, through the shared
    ``FeedManager::train_post``: full text fetched, model unsealed, trained,
    re-sealed and put. Returns ``"trained"``, ``"flipped"`` or
    ``"duplicate-signal"``."""
    return _seat_call(
        "fauna_harness_topic_train", nest_url, secret, [factor_key, post_id_hex, verb])


def harness_cues_record_and_flush(
    nest_url: str, secret: bytes, items: list[tuple[str, str]]
) -> int:
    """Fold one engagement verdict per ``(content_id, verdict)`` item
    (``"watch-complete"`` / ``"skip"``) through the ``FeedManager``'s own cue
    path — hydrate the ``cues:v1`` rollup, record an exposure that derives the
    verdict under the engine's thresholds, flush — sealed and put under
    ``cues:v1``. Returns the number of items recorded."""
    return _seat_call(
        "fauna_harness_cues_record_and_flush", nest_url, secret,
        [[cid, verdict] for cid, verdict in items])


def harness_topic_set_engagement(
    nest_url: str, secret: bytes, factor_key: str, on: bool
) -> bool:
    """Turn the topic ``factor_key``'s *learn from my activity* opt-in on or
    off, through the shared ``set_trained_topic_engagement`` every app's topic
    row runs, over a hosted account store; fails unless a second, fresh seat
    reads the flag back off the nest. Returns ``on``. Two fleet enrollments,
    as ``harness_topic_create``."""
    return _seat_call(
        "fauna_harness_topic_set_engagement", nest_url, secret, [factor_key, on])


def harness_topic_train_engagement(
    nest_url: str, secret: bytes, factor_key: str, post_id_hex: str, verdict: str
) -> int:
    """Teach the topic ``factor_key`` one engagement example: the post's verdict
    moving from none to ``verdict`` (``"watch-complete"`` / ``"skip"``), applied
    by the production ``TopicModel::train_engagement`` to the model fetched off
    the nest, re-sealed and put. Refused for a topic not learning from activity
    or with no model yet. Returns the model's engagement document count after.
    (The manager's cue path teaches no model headlessly — see the export's doc.)"""
    return _seat_call(
        "fauna_harness_topic_train_engagement", nest_url, secret,
        [factor_key, post_id_hex, verdict])


def harness_topic_publish_model(
    nest_url: str, secret: bytes, factor_key: str, public_name: str
) -> dict:
    """Publish the topic ``factor_key`` as a ``text-model`` labeler named
    ``public_name`` — the app's publish gesture with every reviewed n-gram
    kept: the shared ``FeedManager::scrub_corpus_for_factor`` rebuild, then
    ``publish_trained_factor_model``. Returns ``{labeler_id (hex), version,
    ngram_count, more_docs, less_docs, included_examples, marked_examples}``;
    the artifact bytes are the nest's to show (``fauna.labelers.inspect``)."""
    return _seat_call(
        "fauna_harness_topic_publish_model", nest_url, secret, [factor_key, public_name])


def harness_answer_consent(
    nest_url: str, owner_secret: bytes, consent_id: bytes, folder: int | None = None
) -> dict:
    """Approve one pending consent request through the **production approving
    path**, app-less: the consent machine's shared ``answer_consent`` over the
    seams the apps wire (the owner's grant log, kind-manifest rows and folder
    custody, hosted for the call) — every consent-time grant planned, recorded
    and deposited, then ``resolve_consent``. ``folder`` is the card's choice
    for a bare folder-plane scope. Returns ``{"resolved": bool}`` (the
    resolve's own answer) or ``{"refused": "<reason>"}`` when the approve
    refused before depositing anything — the card's error line."""
    return _seat_call(
        "fauna_harness_answer_consent", nest_url, owner_secret, [consent_id, folder])



if hasattr(_lib, "fauna_harness_provision"):
    _lib.fauna_harness_provision.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # dag-cbor request, len
        ctypes.POINTER(_FfiBuffer),                        # out: {"ok": snapshot JSON}
    ]
    _lib.fauna_harness_provision.restype = ctypes.c_int32


def harness_provision(calls: list[list[str]], *, retry_error: str | None = None,
                      max_retries: int = 0) -> dict:
    """Provision a box app-less through the shared onboarding machine every app
    runs: each ``[method, json_arg]`` of ``calls`` goes through the machine's
    bridge dispatcher (the names an app driver's ``call_machine_method`` sends),
    then provisioning runs to its end — blocking, minutes on a real cloud — and
    a run that fails with exactly ``retry_error`` is retried up to
    ``max_retries`` times. Returns the provisioning snapshot (the
    ``provisioning_snapshot`` reader's object), whatever its outcome. Callers
    normally go through ``helpers.live_provision.provision_app_less``."""
    fn_name = "fauna_harness_provision"
    if not hasattr(_lib, fn_name):
        raise RuntimeError(
            f"libfauna_ffi has no `{fn_name}` — it is stale, or not the "
            "`e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    body = cbor2.dumps([[list(c) for c in calls], retry_error, int(max_retries)],
                       canonical=True)
    req_arr = (ctypes.c_uint8 * len(body)).from_buffer_copy(body)
    out = _FfiBuffer()
    rc = _lib.fauna_harness_provision(req_arr, len(body), ctypes.byref(out))
    reply = cbor2.loads(_take_buffer(rc, out, fn_name))
    return json.loads(reply["ok"])


def harness_enable_mail(nest_url: str, owner_secret: bytes, *,
                        epoch_schedule: bool = False) -> str:
    """Enable mail for the account whose seed is ``owner_secret``, app-less: the
    shared ``MailSettingsMachine`` the apps' Mail settings page builds, sent
    ``EnableMail`` with one generated plain credential over the owner's mail
    custody, then published — the MSEK sealed in ``fauna.state.mail`` and the
    recipient seal key on file, as an app's first enable leaves them, with no
    app seat left running (whose capability sweep would judge the grants a
    test mints afterwards). Returns the generated plain credential, which an
    IMAP or DAV client authenticates as the owner with. Like
    ``harness_create_set``, the call hosts the account store for its length
    (one fleet enrollment). Raises on a refusal.

    ``epoch_schedule=True`` also runs the connect-time refresh pass every
    signed-in app runs, publishing the account's content-sealing epoch
    schedule — so the MTA seals inbound mail under per-epoch keys, the state
    every app leaves. Without it the mail is sealed to the standing recipient
    key alone, a state no app produces."""
    return _seat_call("fauna_harness_enable_mail", nest_url, owner_secret,
                      [True] if epoch_schedule else [])


def harness_calendar_make_event(nest_url: str, owner_secret: bytes, *, uid: str,
                                summary: str, dtstart: str = "20361102T100000Z",
                                dtend: str = "20361102T110000Z") -> dict:
    """Make one event in the account's own calendar and read the calendar back
    the way an app's Events page does, app-less: the MSEK read out of the
    sealed mail custody through the shared ``dav_store_context`` (never a key
    the caller hands in), the calendars loaded through the shared
    ``list_calendars_with_personal`` (the lazy ``Personal`` a fresh or
    re-claimed account gets), the event sealed and put, then the ``Personal``
    calendar read back. Needs mail enabled first (``harness_enable_mail``).

    Returns ``{"calendars": <count the load listed>, "events": {uid: summary}}``.
    Raises on a refusal or with no MSEK in custody."""
    calendars, events = _seat_call(
        "fauna_harness_calendar_make_event", nest_url, owner_secret,
        [uid, summary, dtstart, dtend],
    )
    return {"calendars": calendars, "events": dict(events)}


def harness_device_removal(
    nest_url: str,
    owner_secret: bytes,
    *,
    sole: list[str],
    shared: list[str],
    words: list[str],
) -> dict:
    """Remove a lost device of the account whose seed is ``owner_secret``, app-less,
    through the shared runtime every app hosts: two seats on rows of their own
    (``stays``, a member of every channel named, and ``lost``) settle; ``lost``
    raises each ``sole`` channel's read marker to 1 and writes the sync-prefs
    record reading ``words``; ``stays`` raises each ``shared`` channel to 1 and
    ``lost`` raises them to 2. ``lost`` then closes still enrolled, ``stays``
    removes it by its fleet id (the Devices page's member door), runs its passes
    and writes one tip-sealed record; ``stays`` signs out and a ``fresh`` seat
    reads the account back, then signs out. Channels are 32-byte hex ids.

    Returns the report: ``stays`` / ``lost`` / ``fresh`` (fleet ids, hex),
    ``stays_counts_lost``, ``minted_before`` / ``minted_after`` (generation-mint
    keys either side of the post-removal write), ``fresh_markers`` (channel →
    through) and ``fresh_words``. What the nest kept is the caller's to read
    from outside. Leaves three device rows on the account (one still enrolled,
    removed)."""
    return _seat_call(
        "fauna_harness_device_removal",
        nest_url,
        owner_secret,
        {"sole": sole, "shared": shared, "words": words},
    )


def harness_device_removal_linked(
    nest_url: str,
    owner_secret: bytes,
    *,
    other_url: str,
    case: str,
    leaving_at: str,
) -> dict:
    """A device of the account whose seed is ``owner_secret`` leaves, app-less,
    across two nests linked at each other: A (``nest_url``) and B
    (``other_url``), each holding the account and a pairing to the other — the
    caller makes both. Three seats run the shared runtime every app hosts, each
    with its secondary leg on: ``near`` bound to A, ``leaving`` bound to A or B
    (``leaving_at``: ``"a"`` | ``"b"``), ``far`` bound to B. Once every seat
    counts all three, ``case`` ``"sign_out"`` signs ``leaving`` out, and
    ``"remove"`` closes it still enrolled and has ``near`` remove it by its
    fleet id (the Devices page's member door); ``near`` then runs alone, then
    ``near`` and ``far`` in turn, then every seat until neither nest lists a live
    fleet-scope row under the departed device. Every seat signs out at the end.

    Returns the report: ``near`` / ``leaving`` / ``far`` (fleet ids, hex),
    ``near_counts_leaving``, ``far_reads`` (whether ``far`` counted the departed
    device a member after each of its passes), ``far_counts_leaving`` (at the
    end), ``rows_at_a`` / ``rows_at_b`` (live fleet-scope rows each nest lists
    under it, at the end). The nests' grants are the caller's to read."""
    return _seat_call(
        "fauna_harness_device_removal_linked",
        nest_url,
        owner_secret,
        {"other_url": other_url, "case": case, "leaving_at": leaving_at},
    )


def harness_successor_pass(
    nest_url: str, successor_secret: bytes, predecessor_secret: bytes
) -> dict:
    """The successor's device after a succession, app-less: the account
    registry a ceremony leaves (the predecessor's seed and the successor's,
    linked by ``record_succession``) handed to the production runtime as every
    app hands it (``AttestedPredecessors::from_registry``,
    ``SeedHolder::from_registry``), its store-ready ledger pass run as theirs is
    (``run_ledger_aftermath``: the grant log's chain re-pointed, so the
    predecessor's grant events are the account's, then the re-mint), then a
    fixed number of the driver's passes — so each ``ext:<kind>`` plane the account's verified manifests admit is
    walked under the predecessor's delegable schedule, a predecessor row that
    opens is carried as this device's own, and the predecessor's row is retired
    behind the carry. The seat signs out at the end.

    Returns the report: ``attested`` (predecessor ids, hex), ``inherited`` /
    ``retired`` (summed over the passes after the seat's prologue, which may
    already have carried — diagnostics, not the witness), ``rows`` /
    ``unopened`` / ``unmergeable`` (the same walks' counters), ``aftermath``
    (the ledger pass's leg events), ``ext_scopes`` and ``errors``. What the nest rests is the caller's to read from outside."""
    if len(predecessor_secret) != 32:
        raise ValueError("predecessor_secret must be 32 bytes")
    return _seat_call(
        "fauna_harness_successor_pass", nest_url, successor_secret, [predecessor_secret]
    )


def harness_follow(
    nest_url: str,
    subscriber_secret: bytes,
    author_id: bytes,
    tier: str,
    home_nest_url: str | None,
    *,
    leave: bool = False,
) -> dict:
    """The subscriber's follow (or, ``leave=True``, leave) of ``author_id``
    across nests, app-less, as the account whose seed is
    ``subscriber_secret`` on ``nest_url``: the shared
    ``SubscriptionsClient::subscribe_across_nests`` / ``unsubscribe_across_nests``
    every app's follow and leave buttons call — the signed ``FollowIntent``
    minted from the seed, naming the connected nest, carried to
    ``home_nest_url`` (``None`` is the plain local follow). Returns the nest's
    subscribe or unsubscribe reply; raises ``RpcCallError`` on a refusal."""
    return _seat_call(
        "fauna_harness_follow",
        nest_url,
        subscriber_secret,
        [leave, author_id, tier, home_nest_url],
    )


def harness_author_reconcile(nest_url: str, author_secret: bytes) -> dict:
    """One author-pump tick, app-less, as the author whose seed is
    ``author_secret``: the shared ``SubscriptionsAuthor::reconcile_once`` every
    native app's reconcile loop runs — staged removals healed, every queued
    follow of an ``auto_approve`` tier approved (its ``KeyBlob`` minted into the
    account's period-key custody) and every queued leave committed. Returns
    ``{"resumed", "approved", "resume_error", "drain_error"}``. Hosts the
    account store for its length (one fleet enrollment)."""
    return _seat_call("fauna_harness_author_pass", nest_url, author_secret, ["reconcile"])


def harness_author_remove_subscriber(
    nest_url: str, author_secret: bytes, tier: str, subscriber_id_hex: str
) -> dict:
    """The author removes one subscriber from ``tier``, app-less: the shared
    ``SubscriptionsAuthor::remove_subscriber`` the roster's remove door calls
    (the removal rotation, then the nest's removal). Returns
    ``{"removed": True}``; raises on a refusal. Hosts the account store for its
    length (one fleet enrollment)."""
    return _seat_call(
        "fauna_harness_author_pass",
        nest_url,
        author_secret,
        ["remove", tier, subscriber_id_hex],
    )


def harness_author_create_tier(
    nest_url: str,
    author_secret: bytes,
    tier: str,
    rank: int,
    *,
    auto_approve: bool = False,
    unlocks_post: str | None = None,
) -> dict:
    """The author creates an offered tier, app-less: the shared
    ``SubscriptionsAuthor::create_tier`` an app's tier editor calls — the
    period key minted into the account's custody, so the author's pump can
    later approve and remove subscribers of it. ``unlocks_post`` (a hex post
    id) makes it the per-post tier that sells that post. Returns
    ``{"created": bool}``; raises on a refusal. Hosts the account store for
    its length."""
    return _seat_call(
        "fauna_harness_author_pass",
        nest_url,
        author_secret,
        ["create", tier, rank, auto_approve, unlocks_post],
    )


def harness_redeem(
    nest_url: str,
    buyer_secret: bytes,
    code: str,
    author_id: bytes,
    author_home_url: str | None,
) -> dict:
    """The buyer redeems a claim code, app-less, as the account whose seed is
    ``buyer_secret`` on ``nest_url``: the shared
    ``PaymentsClient::claims_redeem_across_nests`` every app's claim-redeem
    button calls — the local redeem when ``author_home_url`` is ``None``, else
    the buyer's own signed ``ClaimRedeemIntent`` naming the connected nest,
    which relays it to the code's home. Returns the ``ClaimRedeemReply``;
    raises ``RpcCallError`` on a refusal."""
    return _seat_call(
        "fauna_harness_redeem", nest_url, buyer_secret, [code, author_id, author_home_url]
    )


def harness_mint_trust(nest_url: str, owner_secret: bytes, use_case: str) -> None:
    """Mint the content trust the Nests page's picker offers for ``use_case``
    (``"mail"``, ``"calendar"`` or ``"materialize_mail"`` — the latter held by
    the nest's own materializer), app-less, as the account whose seed is
    ``owner_secret``: the shared ``LinkedNestsMachine`` every native app's Nests
    page builds, hydrated so its home row carries the derived mint options, then
    sent ``Mint`` with that option's scope and first holder candidate — record
    the signed Mint event, publish, then deposit, the order an app's confirm
    runs. Needs mail enabled (``harness_enable_mail``) and a holder of the
    option's role. Like ``harness_create_set``, the call hosts the account store
    for its length (one fleet enrollment). Raises on a refusal."""
    _seat_call("fauna_harness_mint_trust", nest_url, owner_secret, [use_case])


# The backup legs (`cabi/harness/backup.rs`): an owner's nest-to-nest backup
# driven app-less through the very shared sequences the backups page runs, so a
# `[nest]` outcome whose promise shared client code keeps is witnessed through
# this library, never a Python re-implementation of a leg
# (`feature-catalog.md` § The two surfaces). Each call hosts the account store
# for its length, like ``harness_create_set`` (one fleet enrollment, the same
# device id every call — the id the legs record under).
_BACKUP_EXPORTS = (
    "fauna_harness_backup_enroll",
    "fauna_harness_backup_audit_pass",
    "fauna_harness_backup_recover",
    "fauna_harness_backup_pull_back",
)
for _name in _BACKUP_EXPORTS:
    if hasattr(_lib, _name):
        _fn = getattr(_lib, _name)
        _fn.argtypes = [
            ctypes.c_char_p,                                   # owner's nest base URL
            ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # owner secret (32-byte seed), len
            ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # dag-cbor request, len
            ctypes.POINTER(_FfiBuffer),                        # out: {"ok": reply}
        ]
        _fn.restype = ctypes.c_int32


def harness_backup_enroll(
    nest_url: str, owner_secret: bytes, destination_url: str, name: str = ""
) -> str:
    """Add the nest at ``destination_url`` as a backup destination of the
    owner whose seed is ``owner_secret`` on the owner's nest at ``nest_url`` —
    the shared ``enroll_backup_destination`` over the destination's connected
    resolve, the sequence the backups page's *Add destination* runs (the
    source granted the owner's ``NestBackupKey``, the writer grant registered
    at the destination, the destination registered with the source, the row
    recorded and published). The owner must already be a user of the
    destination nest. Returns ``(destination_id, rows)``: the new row's id, and
    the owner's whole destination list after the enroll as opaque bytes — what
    the owner's device store holds, which a test hands
    ``harness_backup_pull_back`` after losing the box (an app's surviving store
    carries it there; an app-less seat has none). Raises ``RuntimeError``
    carrying the enroll's text on a refusal."""
    destination_id, rows = _seat_call(
        "fauna_harness_backup_enroll", nest_url, owner_secret, [destination_url, name])
    return destination_id, bytes(rows)


def harness_backup_audit_pass(
    nest_url: str, owner_secret: bytes, state_path: str, clock_offset_secs: int = 0
) -> list[dict]:
    """Run one client backup audit pass for the owner over their pinned
    destination list — the shared ``run_audit_pass`` with the native seams the
    apps build, its ``now`` the wall clock plus ``clock_offset_secs`` — into
    the audit store at ``state_path`` (the test's own file; hand the same path
    to ``harness_backup_recover`` / ``harness_backup_pull_back``). Returns one
    dict per destination: ``destination_id``, ``last_passed_at`` (seconds or
    None), ``alert_reasons`` (each the reason's dag-cbor form) and
    ``recover_offered``."""
    rows = _seat_call(
        "fauna_harness_backup_audit_pass", nest_url, owner_secret,
        [state_path, clock_offset_secs])
    return [
        {
            "destination_id": d,
            "last_passed_at": passed,
            "alert_reasons": reasons,
            "recover_offered": offered,
        }
        for d, passed, reasons, offered in rows
    ]


def harness_backup_recover(
    nest_url: str, owner_secret: bytes, destination_id: str, state_path: str
) -> dict:
    """The lived-in recovery from the nest destination ``destination_id`` into
    the owner's own regressed nest — the shared ``recover_from_destination``,
    reading the sets to recover off the audit store at ``state_path`` (a pass
    must have accepted the regression there first). Returns ``{"whole":
    bool, "lines": [str]}`` — the outcome's own verdict and its result lines.
    A run the shared driver never reached, or stopped, raises
    ``RuntimeError``."""
    whole, lines = _seat_call(
        "fauna_harness_backup_recover", nest_url, owner_secret,
        [destination_id, state_path])
    return {"whole": whole, "lines": lines}


def harness_backup_pull_back(
    nest_url: str, owner_secret: bytes, destination_id: str, state_path: str,
    carried_rows: bytes | None = None,
) -> dict:
    """The after-loss re-seed from the surviving nest destination
    ``destination_id`` into the rebuilt nest at ``nest_url`` — the shared
    preflight, then ``pull_back_from_destination`` carrying it as accepted, the
    composition every app's confirmed re-seed gesture runs (delivery, each
    set's ``fauna.backup.custody.materialize``, the re-enrollment). The audit
    store at ``state_path`` supplies this device's pins and may be empty.
    ``carried_rows`` is the list ``harness_backup_enroll`` returned: a box
    rebuilt from nothing holds no destination list, so the rows it lacks are
    written into it first, as an app's surviving store re-publishes them. A
    torn restore (``/api/v1/test/backup/materialize_tear``) is retried by
    calling again. Returns ``{"whole", "lines", "reenroll_error", "sets"}`` —
    ``sets`` maps each delivered set name to its outcome's text
    (``Materialized …``, ``AlreadyLive``, ``Refused …``)."""
    whole, lines, reenroll_error, sets = _seat_call(
        "fauna_harness_backup_pull_back", nest_url, owner_secret,
        [destination_id, state_path, carried_rows])
    return {
        "whole": whole,
        "lines": lines,
        "reenroll_error": reenroll_error,
        "sets": dict(sets),
    }

if hasattr(_lib, "fauna_folder_read_keys_header"):
    _lib.fauna_folder_read_keys_header.argtypes = [
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # grant_blob, len
        ctypes.POINTER(ctypes.c_uint8),                    # holder_secret (32)
        ctypes.POINTER(_FfiBuffer),                        # out: the header value
    ]
    _lib.fauna_folder_read_keys_header.restype = ctypes.c_int32


def folder_read_keys_header(grant_blob: bytes, holder_secret: bytes) -> str:
    """The value of the ``Fauna-Folder-Keys`` header a principal's WebDAV bearer
    request carries: its folder read twin (a ``fauna.capabilities.fetch`` blob)
    opened with its X25519 ``holder_secret`` by the production
    ``open_folder_read_keys``, encoded by ``FolderContentKeys::to_header_value``
    (``webdav-server.md`` § Key model → *A principal's read* (3)). Raises on a
    blob that is no folder twin or does not open under the key."""
    if not hasattr(_lib, "fauna_folder_read_keys_header"):
        raise RuntimeError(
            "libfauna_ffi has no `fauna_folder_read_keys_header` — it is stale. "
            "Run `just e2e-ffi` to rebuild it."
        )
    if len(holder_secret) != 32:
        raise ValueError("holder_secret must be 32 bytes")
    out = _FfiBuffer()
    rc = _lib.fauna_folder_read_keys_header(
        _u8(grant_blob), len(grant_blob), _u8(holder_secret), ctypes.byref(out),
    )
    return _take_buffer(rc, out, "fauna_folder_read_keys_header").decode("ascii")


_HAS_SYNC_PASS = hasattr(_lib, "fauna_harness_sync_pass")
if _HAS_SYNC_PASS:
    _lib.fauna_harness_sync_pass.argtypes = [
        ctypes.c_char_p,                                   # nest base URL
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
        ctypes.c_char_p,                                   # folder_id (a FolderRef wire string)
        ctypes.c_char_p,                                   # watch_dir
        ctypes.c_char_p,                                   # state_dir (the engine's state DBs)
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # device_id (32 bytes), len
        ctypes.c_char_p,                                   # device_label
        ctypes.POINTER(_FfiBuffer),                        # out: {"ok": [recorded, pending]}
    ]
    _lib.fauna_harness_sync_pass.restype = ctypes.c_int32


def harness_sync_pass(
    nest_url: str,
    secret: bytes,
    folder_id: str,
    watch_dir,
    state_dir,
    device_id: bytes,
    device_label: str = "e2e harness writer",
) -> tuple[list[str], int]:
    """One **seat pass** over ``watch_dir`` as the actor whose seed is
    ``secret`` — the harness's SIGNED file writer where a test has no app.

    The apps' own in-process engine host builds the shared engine for the set
    ``folder_id`` (a ``FolderRef`` wire string, ``common.auth.user_folder_ref``),
    runs one local converge — new and changed files go up sealed and recorded, a
    file gone since the last pass over the same ``state_dir`` is recorded
    deleted — and drops it. Every record signs with the identity key, so the
    set must be born custody-first (``harness_create_set``, which
    ``user_create_folder`` routes through). Never pulls.

    Returns ``(recorded, pending)``: the rels whose record reached the nest in
    this pass, and how many files it left pending. Raises when the pass could
    not run at all (the engine refused to build, no connection)."""
    if not _HAS_SYNC_PASS:
        raise RuntimeError(
            "libfauna_ffi has no `fauna_harness_sync_pass` — it is stale, or not "
            "the `e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32 or len(device_id) != 32:
        raise ValueError("secret and device_id must be 32 bytes each")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    dev_arr = (ctypes.c_uint8 * 32)(*device_id)
    out = _FfiBuffer()
    rc = _lib.fauna_harness_sync_pass(
        nest_url.encode("utf-8"), sec_arr, 32,
        folder_id.encode("utf-8"),
        os.fspath(watch_dir).encode("utf-8"),
        os.fspath(state_dir).encode("utf-8"),
        dev_arr, 32,
        device_label.encode("utf-8"),
        ctypes.byref(out),
    )
    recorded, pending = cbor2.loads(_take_buffer(rc, out, "fauna_harness_sync_pass"))["ok"]
    return list(recorded), int(pending)


_HAS_PEER_SEAT = hasattr(_lib, "fauna_harness_peer_seat_hold")
if _HAS_PEER_SEAT:
    _lib.fauna_harness_peer_seat_hold.argtypes = [
        ctypes.c_char_p,                                   # nest base URL
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
        ctypes.c_char_p,                                   # seat label (names its device row)
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # relay root (one DER certificate), len
        ctypes.c_char_p,                                   # report path (JSON, rewritten every pass)
        ctypes.c_char_p,                                   # release path (the seat stops once it exists)
        ctypes.c_uint32,                                   # budget, seconds
        ctypes.POINTER(_FfiBuffer),                        # out: {"ok": <the last report>}
    ]
    _lib.fauna_harness_peer_seat_hold.restype = ctypes.c_int32


def harness_peer_seat_hold(
    nest_url: str,
    secret: bytes,
    label: str,
    relay_root_der: bytes,
    report_path,
    release_path,
    budget_secs: int,
) -> dict:
    """Host one **peer seat** of the account whose seed is ``secret`` until
    ``release_path`` exists (or ``budget_secs`` runs out) — the production
    account runtime as a seed holder on a device row of its own (named by
    ``label``), its peer leg bound by the factory body the native apps hand it,
    trusting ``relay_root_der`` for the relay's TLS. The relay URL is the
    nest's own advertisement.

    After every pass the seat rewrites ``report_path`` with a JSON report:
    ``bound``, and over its dial passes the most ``targets``, ``admitted``,
    ``admitted_relayed`` (siblings admitted while the connection ran over the
    relay) and ``blocks_relay_deferred`` (wanted blocks left to the nest
    because it did — ``p2p.md`` § The relay, ruling 4), plus ``applied`` and
    the last pass's ``errors``. Returns the last report. Blocks for the seat's
    whole life, so a test runs it in a process of its own."""
    if not _HAS_PEER_SEAT:
        raise RuntimeError(
            "libfauna_ffi has no `fauna_harness_peer_seat_hold` — it is stale, or "
            "not the `e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32 or not relay_root_der:
        raise ValueError("secret must be 32 bytes and relay_root_der one certificate")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    root_arr = (ctypes.c_uint8 * len(relay_root_der)).from_buffer_copy(relay_root_der)
    out = _FfiBuffer()
    rc = _lib.fauna_harness_peer_seat_hold(
        nest_url.encode("utf-8"), sec_arr, 32,
        label.encode("utf-8"),
        root_arr, len(relay_root_der),
        os.fspath(report_path).encode("utf-8"),
        os.fspath(release_path).encode("utf-8"),
        int(budget_secs),
        ctypes.byref(out),
    )
    return cbor2.loads(_take_buffer(rc, out, "fauna_harness_peer_seat_hold"))["ok"]


_HAS_CONV_FORGE_DELETE = hasattr(_lib, "fauna_harness_conv_forge_delete")
if _HAS_CONV_FORGE_DELETE:
    _lib.fauna_harness_conv_forge_delete.argtypes = [
        ctypes.c_char_p,                                   # nest base URL
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # forger secret (32-byte Ed25519 seed), len
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # dag-cbor request, len
        ctypes.POINTER(_FfiBuffer),                        # out: {"ok": [channel, target_seq, delete_seq]}
    ]
    _lib.fauna_harness_conv_forge_delete.restype = ctypes.c_int32


def harness_conv_forge_delete(
    nest_url: str,
    secret: bytes,
    victim_actor_hex: str,
    target_body: str,
    ready_path,
    budget_secs: int,
) -> dict:
    """Be a **real MLS member that forges a delete** of the victim's message:
    the actor whose seed is ``secret`` publishes key packages, writes
    ``ready_path``, joins the victim's conversation from its Welcome (the
    shared ``ingest_welcome``), waits for the message whose body is
    ``target_body``, then seals a ``Delete`` of it whose inner sender claims
    to be the VICTIM and sends it — the forgery no app's UI can send
    (``message-reactions.md`` § Reactions & message delete).

    Blocks until the delete is sent or ``budget_secs`` runs out, so a test runs
    it on a thread and lets the victim send only once ``ready_path`` exists
    (before that the member is not addressable). Returns ``{"channel",
    "target_seq", "delete_seq"}``; raises the nest's refusal as
    ``RpcCallError`` and a spent budget as ``RuntimeError``."""
    if not _HAS_CONV_FORGE_DELETE:
        raise RuntimeError(
            "libfauna_ffi has no `fauna_harness_conv_forge_delete` — it is stale, "
            "or not the `e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    body = cbor2.dumps(
        [victim_actor_hex, target_body, os.fspath(ready_path), int(budget_secs)],
        canonical=True,
    )
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    req_arr = (ctypes.c_uint8 * len(body)).from_buffer_copy(body)
    out = _FfiBuffer()
    rc = _lib.fauna_harness_conv_forge_delete(
        nest_url.encode("utf-8"), sec_arr, 32, req_arr, len(body), ctypes.byref(out),
    )
    reply = cbor2.loads(_take_buffer(rc, out, "fauna_harness_conv_forge_delete"))
    if "err" in reply:
        from clients._ws_rpc_core import _build_rpc_call_error

        raise _build_rpc_call_error(reply["err"])
    channel, target_seq, delete_seq = reply["ok"]
    return {"channel": channel, "target_seq": target_seq, "delete_seq": delete_seq}


# ── Client-kept scheduling: an organizer's event, the sealed rail, the apply ──
# An inbound iTIP message is applied by the recipient's CLIENT (the shared
# `fauna_client_caldav` apply decides who may create, change or answer an
# event — `inbound-scheduling-authority.md` § Who may mutate an existing event
# over the inbound rail), so its `[nest]` outcomes are witnessed through these
# exports: every iMIP is built by the shared builders and every apply is the
# shared one, never re-derived here. Same call shape as `_HARNESS_EXPORTS`.

_SCHEDULING_EXPORTS = (
    "fauna_harness_caldav_put_event",
    "fauna_harness_caldav_events",
    "fauna_harness_scheduling_invite",
    "fauna_harness_scheduling_rsvp",
)
_HAS_SCHEDULING = all(hasattr(_lib, name) for name in _SCHEDULING_EXPORTS)
if _HAS_SCHEDULING:
    for _name in _SCHEDULING_EXPORTS:
        _fn = getattr(_lib, _name)
        _fn.argtypes = [
            ctypes.c_char_p,                                   # nest base URL
            ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
            ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # dag-cbor request, len
            ctypes.POINTER(_FfiBuffer),                        # out: {"ok": reply} | {"err": RpcError}
        ]
        _fn.restype = ctypes.c_int32


def _scheduling_call(fn_name: str, nest_url: str, secret: bytes, request: list):
    if not _HAS_SCHEDULING:
        raise RuntimeError(
            f"libfauna_ffi has no `{fn_name}` — it is stale, or not the "
            "`e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    return _harness_call(fn_name, nest_url, secret, request)


def _scheduling_outcome(reply: list) -> dict:
    method, outcome, reason, author = reply
    return {"method": method, "outcome": outcome, "reason": reason, "author": author}


def harness_caldav_put_event(
    nest_url: str,
    secret: bytes,
    msek: bytes,
    *,
    uid: str,
    summary: str,
    organizer: str,
    attendees: list[str],
    dtstart: str = "20361102T100000Z",
    dtend: str = "20361102T110000Z",
    timestamp: int = 1_700_000_000,
) -> dict:
    """Store an event as the **organizer's** client does: its ``Personal``
    calendar provisioned, the event sealed under ``msek`` (the actor's
    client-held calendar key, any 32 bytes) and put through the shared
    ``CalDavClient::seal_and_put_event``, every attendee ``NEEDS-ACTION``.
    Returns the nest's ``PutEventCiphertextReply``."""
    return _scheduling_call(
        "fauna_harness_caldav_put_event", nest_url, secret,
        [bytes(msek), uid, summary, dtstart, dtend, organizer, list(attendees), int(timestamp)],
    )


def harness_caldav_events(nest_url: str, secret: bytes, msek: bytes) -> list[dict]:
    """The actor's ``Personal`` calendar as its client reads it (the shared
    ``query_events_decoded`` under ``msek``): one ``{"uid", "etag", "summary",
    "attendees": {email: partstat}, "ics"}`` per stored event — ``ics`` the
    whole decoded body, so a test can tell an untouched event from a rewritten
    one. Empty when the calendar does not exist yet."""
    rows = _scheduling_call("fauna_harness_caldav_events", nest_url, secret, [bytes(msek)])
    return [
        {
            "uid": uid,
            "etag": etag,
            "summary": summary,
            "attendees": {email.lower(): partstat for email, partstat in roster},
            "ics": ics,
        }
        for uid, etag, summary, roster, ics in rows
    ]


def harness_scheduling_invite(
    nest_url: str,
    sender_secret: bytes,
    recipient_secret: bytes,
    recipient_msek: bytes,
    *,
    method: str,
    uid: str,
    summary: str,
    organizer: str,
    attendees: list[str],
    directory: dict[str, str],
    dtstart: str = "20361102T100000Z",
    dtend: str = "20361102T110000Z",
    timestamp: int = 1_700_000_000,
) -> dict:
    """Send one organizer-shaped iMIP (``method`` ``REQUEST`` or ``CANCEL``)
    from the actor ``sender_secret`` names to the recipient over the **sealed
    scheduling rail**, and apply it on the **recipient's** client.

    The message is the shared ``build_event_imip``'s for an event whose
    ``ORGANIZER`` is ``organizer`` — the sender's own address, or someone
    else's when the sender is replaying the organizer's message. It crosses
    the real nest (one-off MLS group, Welcome, ``channel.send``), comes back
    off the recipient's drain with the author the nest attests, and the shared
    ``apply_inbound_scheduling_from_message`` decides. ``directory`` maps each
    address to its actor hex (the stand-in for anon discovery, which needs
    DNS). Returns ``{"method", "outcome", "reason", "author"}``: ``outcome``
    ``created`` / ``updated`` / ``cancelled`` / ``refused`` / …, ``reason``
    the refusal's wire reason, ``author`` the attested sender."""
    return _scheduling_outcome(_scheduling_call(
        "fauna_harness_scheduling_invite", nest_url, sender_secret,
        [
            bytes(recipient_secret), bytes(recipient_msek), method, uid, summary,
            dtstart, dtend, organizer, list(attendees),
            [[addr, actor] for addr, actor in directory.items()], int(timestamp),
        ],
    ))


def harness_scheduling_rsvp(
    nest_url: str,
    sender_secret: bytes,
    sender_msek: bytes,
    organizer_secret: bytes,
    organizer_msek: bytes,
    *,
    uid: str,
    as_address: str,
    response: str = "going",
    rail: str = "sealed",
    door_sender: str | None = None,
    directory: dict[str, str],
    timestamp: int = 1_700_000_100,
) -> dict:
    """An attendee's RSVP as its client sends it, applied on the
    **organizer's** client. The sender's client reads its own copy of event
    ``uid``, folds ``response`` (``going`` / ``interested`` / ``declined``)
    into it for ``as_address`` (the shared ``apply_rsvp``) and builds the
    ``REPLY`` (``imip_reply_for_rsvp``) — ``as_address`` is the sender's own
    rostered address for a genuine answer, another attendee's for a forgery.

    ``rail="sealed"``: carried over the sealed scheduling rail and applied by
    the shared ``apply_inbound_scheduling_from_message`` under the author the
    nest attests. ``rail="mail"``: the copy the organizer's mail door files,
    stamped ``X-Fauna-Authenticated-Sender: <door_sender>`` by the door's own
    stamp builder (``door_sender=None`` files it unstamped), applied by the
    shared ``apply_inbound_reply_from_mail``. Returns as
    :func:`harness_scheduling_invite`."""
    return _scheduling_outcome(_scheduling_call(
        "fauna_harness_scheduling_rsvp", nest_url, sender_secret,
        [
            bytes(sender_msek), bytes(organizer_secret), bytes(organizer_msek), uid,
            as_address, response, rail, door_sender,
            [[addr, actor] for addr, actor in directory.items()], int(timestamp),
        ],
    ))


_HAS_MAIL_IMPORT = hasattr(_lib, "fauna_harness_mail_import")
if _HAS_MAIL_IMPORT:
    _lib.fauna_harness_mail_import.argtypes = [
        ctypes.c_char_p,                                   # nest base URL
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
        ctypes.c_char_p,                                   # source host
        ctypes.c_uint16,                                   # source port (implicit TLS)
        ctypes.c_char_p,                                   # source username
        ctypes.c_char_p,                                   # source password
        ctypes.POINTER(_FfiBuffer),                        # out: {"ok": [step, imported, skipped, errored, error, log]}
    ]
    _lib.fauna_harness_mail_import.restype = ctypes.c_int32

#: The source-IMAP trust seed's variable — the same spelling the app launch
#: environment carries (`conftest._apply_mail_import_source_trust_env`), read by
#: `NativeImapConnector::new` in this process when the import connects.
_IMAP_EXTRA_CA_ENV = "FAUNA_E2E_IMAP_EXTRA_CA_PEM"


def harness_mail_import(
    nest_url: str,
    secret: bytes,
    *,
    host: str,
    port: int,
    username: str,
    password: str,
    ca_pem: str,
) -> dict:
    """One whole mailbox import as the actor whose seed is ``secret``, with NO
    app: the shared ``MailImportMachine`` the apps run, built the way they build
    it, walked Source → Scope → Confirm → Start over a Generic IMAP source
    (implicit TLS, every mailbox, no since date) and its drive loop run to the
    end — so a ``[nest]`` witness of a client claim (`mailbox-migration.md`
    § Credential handling) observes a real client import, not a hand-built
    request.

    ``ca_pem`` is the CA the source's certificate chains to; it is seeded into
    this process's environment, where the native connector reads it.

    Returns the machine's final snapshot as ``{"step", "imported", "skipped",
    "errored", "error", "log"}`` — ``step`` is ``"Done"`` for a finished import,
    else the wizard step the walk stopped on with ``error`` saying why."""
    if not _HAS_MAIL_IMPORT:
        raise RuntimeError(
            "libfauna_ffi has no `fauna_harness_mail_import` — it is stale, or not "
            "the `e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    os.environ[_IMAP_EXTRA_CA_ENV] = ca_pem
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    out = _FfiBuffer()
    rc = _lib.fauna_harness_mail_import(
        nest_url.encode("utf-8"), sec_arr, 32,
        host.encode("utf-8"), port,
        username.encode("utf-8"), password.encode("utf-8"),
        ctypes.byref(out),
    )
    step, imported, skipped, errored, error, log = cbor2.loads(
        _take_buffer(rc, out, "fauna_harness_mail_import"))["ok"]
    return {
        "step": step, "imported": imported, "skipped": skipped,
        "errored": errored, "error": error, "log": list(log),
    }


_HAS_MAIL_IMPORT_OUTLOOK = hasattr(_lib, "fauna_harness_mail_import_outlook")
if _HAS_MAIL_IMPORT_OUTLOOK:
    _lib.fauna_harness_mail_import_outlook.argtypes = [
        ctypes.c_char_p,                                   # nest base URL
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
        ctypes.c_char_p,                                   # the Microsoft account's address
        ctypes.POINTER(_FfiBuffer),                        # out: {"ok": [step, imported, skipped, errored, error, log]}
    ]
    _lib.fauna_harness_mail_import_outlook.restype = ctypes.c_int32


def harness_mail_import_outlook(
    nest_url: str,
    secret: bytes,
    *,
    username: str,
    authority: str,
    host_map: str,
    ca_pem: str,
) -> dict:
    """:func:`harness_mail_import`'s Outlook twin: the same app-free machine,
    signing in with Microsoft for ``username`` and importing every mailbox
    over ``AUTHENTICATE XOAUTH2``.

    BLOCKS while the sign-in polls — the caller approves the code on its fake
    identity authority from another thread (ctypes releases the GIL for the
    call). ``authority``, ``host_map`` and ``ca_pem`` are the three gated
    seeds' values (`FAUNA_E2E_MICROSOFT_AUTHORITY`, `FAUNA_E2E_IMAP_HOST_MAP`,
    `FAUNA_E2E_IMAP_EXTRA_CA_PEM`), seeded into this process's environment,
    where the flow and the native connector read them.

    Returns the machine's final snapshot, shaped as :func:`harness_mail_import`'s."""
    if not _HAS_MAIL_IMPORT_OUTLOOK:
        raise RuntimeError(
            "libfauna_ffi has no `fauna_harness_mail_import_outlook` — it is stale, or "
            "not the `e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    os.environ[_IMAP_EXTRA_CA_ENV] = ca_pem
    os.environ["FAUNA_E2E_MICROSOFT_AUTHORITY"] = authority
    os.environ["FAUNA_E2E_IMAP_HOST_MAP"] = host_map
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    out = _FfiBuffer()
    rc = _lib.fauna_harness_mail_import_outlook(
        nest_url.encode("utf-8"), sec_arr, 32, username.encode("utf-8"), ctypes.byref(out),
    )
    step, imported, skipped, errored, error, log = cbor2.loads(
        _take_buffer(rc, out, "fauna_harness_mail_import_outlook"))["ok"]
    return {
        "step": step, "imported": imported, "skipped": skipped,
        "errored": errored, "error": error, "log": list(log),
    }


_HAS_DNS_DISPATCH = hasattr(_lib, "fauna_harness_dns_dispatch")
if _HAS_DNS_DISPATCH:
    _lib.fauna_harness_dns_dispatch.argtypes = [
        ctypes.c_char_p,                                   # nest base URL
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # dag-cbor [DnsAction], len
        ctypes.POINTER(_FfiBuffer),                        # out: {"ok": [dispatched, error]}
    ]
    _lib.fauna_harness_dns_dispatch.restype = ctypes.c_int32

#: The e2e fake DNS provider's switch — the same spelling the app launch
#: environment carries (`driver.enable_dns_fake_provider()`), read by the
#: shared DNS machine builder in this process.
_DNS_PROVIDER_FAKE_ENV = "FAUNA_DNS_PROVIDER_FAKE"


def harness_dns_dispatch(
    nest_url: str, secret: bytes, actions: list, *, launch_env: dict[str, str]
) -> tuple[int, str]:
    """Drive the admin DNS page's machine as the actor whose seed is
    ``secret``, with NO app: the shared ``DnsManagementMachine`` built the way
    the apps build it, hydrated, then ``actions`` dispatched in order — so a
    ``[nest]`` witness of a claim the issuing CLIENT keeps
    (`tls-certificates.md` § B) observes a real client issue.

    ``actions`` are ``DnsAction`` values in serde's external tagging
    (``{"PutCredentials": {...}}``, ``{"SetMode": {...}}``,
    ``{"IssueCert": {"domain": d, "target_nest_id": []}}``); an empty
    ``target_nest_id`` is aimed at the bound nest, as the apps' glue aims it.
    ``launch_env`` is what an app launch would carry for the walk — the e2e
    ACME directory seed (``acme_pebble.env()``) — and is set in this process's
    environment together with the fake DNS provider's switch, where the shared
    builder reads them.

    Returns ``(dispatched, error)``: how many actions succeeded, and the first
    refusal's text ("" when every action did)."""
    if not _HAS_DNS_DISPATCH:
        raise RuntimeError(
            "libfauna_ffi has no `fauna_harness_dns_dispatch` — it is stale, or not "
            "the `e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    os.environ.update(launch_env)
    os.environ[_DNS_PROVIDER_FAKE_ENV] = "1"
    body = cbor2.dumps(actions, canonical=True)
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    req_arr = (ctypes.c_uint8 * len(body)).from_buffer_copy(body)
    out = _FfiBuffer()
    rc = _lib.fauna_harness_dns_dispatch(
        nest_url.encode("utf-8"), sec_arr, 32, req_arr, len(body), ctypes.byref(out),
    )
    dispatched, error = cbor2.loads(_take_buffer(rc, out, "fauna_harness_dns_dispatch"))["ok"]
    return dispatched, error


_HAS_ARCHIVE_IMPORT = hasattr(_lib, "fauna_harness_archive_import")
if _HAS_ARCHIVE_IMPORT:
    _lib.fauna_harness_archive_import.argtypes = [
        ctypes.c_char_p,                                   # nest base URL
        ctypes.POINTER(ctypes.c_uint8), ctypes.c_uint32,   # secret (32-byte Ed25519 seed), len
        ctypes.c_char_p,                                   # the export archive's path (a zip)
        ctypes.POINTER(_FfiBuffer),                        # out: {"ok": [step, imported, skipped, errored, error, skip_log, folder]}
    ]
    _lib.fauna_harness_archive_import.restype = ctypes.c_int32


def harness_archive_import(nest_url: str, secret: bytes, zip_path: str) -> dict:
    """One whole archive import as the actor whose seed is ``secret``, with NO
    app: the shared ``ArchiveImportMachine`` the apps run, built the way they
    build it, walked Source (Facebook) → Archive → Scope (the defaults) →
    Confirm → Start and its run driven to the end — so a ``[nest]`` witness of
    a client claim (``archive-import.md`` § Architectural rules) observes a real
    client import, not a hand-built request.

    Returns the machine's final snapshot as ``{"step", "imported", "skipped",
    "errored", "error", "skip_log", "folder"}`` — ``step`` is ``"Done"`` for a
    finished import, else the wizard step the walk stopped on with ``error``
    saying why."""
    if not _HAS_ARCHIVE_IMPORT:
        raise RuntimeError(
            "libfauna_ffi has no `fauna_harness_archive_import` — it is stale, or not "
            "the `e2e-harness` flavor. Run `just e2e-ffi` to rebuild it."
        )
    if len(secret) != 32:
        raise ValueError("secret must be 32 bytes")
    sec_arr = (ctypes.c_uint8 * 32)(*secret)
    out = _FfiBuffer()
    rc = _lib.fauna_harness_archive_import(
        nest_url.encode("utf-8"), sec_arr, 32, zip_path.encode("utf-8"), ctypes.byref(out),
    )
    step, imported, skipped, errored, error, skip_log, folder = cbor2.loads(
        _take_buffer(rc, out, "fauna_harness_archive_import"))["ok"]
    return {
        "step": step, "imported": imported, "skipped": skipped, "errored": errored,
        "error": error, "skip_log": list(skip_log), "folder": folder,
    }
