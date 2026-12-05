#!/usr/bin/env python3
"""The static view of the e2e tree the catalog lint needs: node ids, `feature`
markers, and whether a test launches an app driver.

Separate from `features_catalog.py` because that module's job is the *format* — it
reads a directory of pages and a directory of ledger files and knows nothing about
the test tree. This one is the other half of the two-way discoverability the catalog
promises (`docs/goal/architecture/feature-catalog.md` § The marker): the contract is
feature -> test, the marker is test -> feature, and the lint compares them.

Parse-only, stdlib, `ast` — never an import and never a pytest collection. That is
deliberate and inherited: the hand feature matrix's gate (retired 2026-08-27 with
the matrix it derived) learned that a committed artifact derived by pytest
*collection* differs per machine (which apps are installed changes what collects),
so anything a merge gate compares must come from a parse instead (§ Retiring the
hand matrix).
"""

from __future__ import annotations

import ast
import gc
import re
import sys
from concurrent.futures import ProcessPoolExecutor
from concurrent.futures.process import BrokenProcessPool
from dataclasses import dataclass, field
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import _py_parse  # noqa: E402

REPO = Path(__file__).resolve().parent.parent
E2E = REPO / "tests" / "e2e-unified"

#: One home for "which fixture launches an app UI". The set was born in the hand
#: feature matrix's derivation script and moved here before that script retired
#: (2026-08-27, `feature-catalog.md` § Retiring the hand matrix); the argument it
#: made — that a test's app-driving is decided by which fixtures it requests, never
#: by its markers — survives as rule 4 of the catalog lint.
#:
#: These are the DOORS — the fixtures that obtain a driver themselves. Every other
#: app-launching fixture is derived: `ungranted_app(request, app, nest_instance)`,
#: `seeded_media_app(request, app, …)`, a test module's own `two_account_app(app)`,
#: and so on — and `app_launching_fixtures()` finds those by transitive closure over
#: the fixture definitions (`conftest.py` + the module under scan), so a derived
#: fixture never has to be listed by hand. A new DOOR — a fixture that launches a
#: driver without requesting one of these — still belongs here; until it is added,
#: files using it read as nest-side and cannot back a green cell, which is the safe
#: direction to be wrong in.
#: The app markers a test can carry, and the whole vocabulary of them. Pinned BY
#: EQUALITY to `features_catalog.APPS` and to the run's own `conftest._KNOWN_APPS`
#: (tests/scripts/test_features_catalog.py) rather than restated as a third list.
#:
#: ⚠ This is a DIFFERENT question from the doors above, and the two must not be
#: conflated. `APP_LAUNCHING_FIXTURES` answers *does this test drive an app at all* —
#: decided by the fixtures it requests, never by its markers (rule 4). This answers
#: *which columns can it ever speak for* — and only the markers (with a client-set
#: parametrization, `SECOND_APP_FIXTURES` below) know that, because they are exactly
#: what the run's app axis deselects on (`conftest.py`'s `marker_platforms`
#: check: a marked test is dropped when none of its apps was selected, and an unmarked
#: one is kept for every app). A cell's whole-set rule is read per column
#: (`feature-catalog.md` § Cell semantics, "for that app"), so the scope of a column
#: is the citations that could witness THAT column — never all seven apps' witnesses,
#: which no single machine can even collect.
APP_MARKERS = frozenset({"web", "linux", "windows", "macos", "ios", "android", "tui"})

#: The markers of witnesses a plain app selection does not RECORD: each is an opt-in
#: suite (its own `-m <marker>` recipe, or an autouse gate that `skip_environment`s
#: without live credentials / `FAUNA_E2E_LIVE=1`), whose registered description in
#: `pytest.ini` says so. `features-gaps --runnable` names these apart instead of
#: printing a selection line that cannot record them. A test under `tests/live/` is
#: the same class by path (`LIVE_DIR`): that directory's conftest gates it.
OPT_IN_MARKERS = frozenset({
    "version_skew", "caldav_matrix", "live_provisioning", "staging_box",
    "live_box", "live_only", "cd_suite",
})
LIVE_DIR = "/tests/live/"

#: The markers are not the app axis's only input: conftest's deselection ALSO keeps a
#: client-parametrized item only when its client was selected (`_parametrized_clients`
#: — a real fixture, parametrized with app names), and on a column outside the set
#: pytest collects a lone `[NOTSET]` placeholder that skips and records nothing. So a
#: test restricted by parametrization (the launch-routing smoke's
#: `_clients(*AUTOSTART_APPS)`, a module's `@pytest.fixture(params=_supported())`) can
#: speak only for its set, exactly as if marked — and read as unmarked it made its
#: cell `unrun`, *a run can close this*, on columns no run could ever stamp
#: (`feature-catalog.md` § Cell semantics). `client_param_sets` reads it by `ast`.
#:
#: The one real-fixture parametrization that does NOT narrow the column: a seat that
#: launches a SECOND app beside the run's own `app`, which still speaks for its
#: column. Pinned by equality to `conftest._REAL_SECOND_APP_FIXTURES`
#: (tests/scripts/test_features_catalog.py).
SECOND_APP_FIXTURES = frozenset({
    "folder_share_owner_app",
    "folder_share_recipient_app",
    "folder_share_stranger_app",
    # The Media read witnesses' member seat (tui external-open / web download).
    "media_member",
    # The shared-and-served WebDAV journey's member seat
    # (`test_webdav_shared_set.py`).
    "served_share_member",
})

APP_LAUNCHING_FIXTURES = frozenset({
    "app",
    "logged_in_app",
    "persistent_app",
    "fresh_app",
    "admin_app",
    "folder_share_owner_app",
    "folder_share_recipient_app",
    "folder_share_stranger_app",
    # The cross-nest shared-folder journey's two seats, an owner app on one nest
    # and a member app on another, built from the folder-share seat generators
    # (`test_folder_cross_nest_member_reads.py`).
    "cross_nest_folder_seats",
    # The Fauna iOS app installed on a throwaway simulator and driven through
    # its DEBUG File Provider verbs (`test_folder_deposit_adoption_file_provider_ios.py`).
    "ios_file_provider_app",
})


#: The other way a test module drives an app: it constructs drivers ITSELF, through
#: one of the harness's driver factories, instead of requesting a fixture. Read
#: module-wide, exactly like the playwright rule — a module that imports the
#: factory is a module whose fixtures launch apps (`pin_env`, `launch_harness`,
#: `tray_app`, the account-switcher suites, the seat rounds). `(module, name)`
#: pairs of `from <module> import <name>`.
DRIVER_FACTORY_IMPORTS = frozenset({
    ("drivers", "create_driver"),
    ("common.launch_harness", "make_launch_harness"),
    ("helpers.sync_seats", "start_seats"),
    ("helpers.sync_seats", "make_seat"),
    ("helpers.room_seats", "launch_seat"),
    # The room journeys' shared fixture: three launched seats, adopted by
    # import (a module that imports it drives the app under test).
    ("helpers.room_seats", "room_seats"),
    # Its two-seat twin (a founder and a member, no witness).
    ("helpers.room_seats", "room_seat_pair"),
    # The Play-store install's out-of-process driver: it drives the app the
    # store delivered through UiAutomation, the app's own UI
    # (`test_android_store_install.py`; feature-catalog.md § Implementation
    # status today, how the Android store install is driven).
    ("helpers.android_store_driver", "StoreDriver"),
    # Its iOS twin: an XCUITest runner on a paired iPhone that drives the app
    # TestFlight delivered through the accessibility tree, the app's own UI
    # (`test_ios_store_install.py`; feature-catalog.md § Implementation status
    # today, how the iOS store install is driven).
    ("helpers.ios_store_driver", "run_test"),
    ("helpers.skew_client", "launch_on_home"),
    ("helpers.skew_client", "launch_build"),
    # The directory-driven custody journeys' shared launcher (the feeder and
    # audit-floor suites).
    ("helpers.directory_launch", "launch_app_with_directory"),
    # The tui sealed-store journeys' shared launcher (the create/unlock arc and
    # the re-key arc). Lifted out of the first journey's test module 2026-09-26:
    # a driver obtained through a SIBLING TEST MODULE's helper is a door this
    # closure cannot see, and the re-key journey read as launching no app.
    ("helpers.tui_headless_store", "headless_launch"),
    # The device that outlives its box (the dead-saved-nest recovery journeys
    # and "retiring keeps the recovery key"): the seat launches the app's
    # driver itself, a process per launch or one reloaded tab.
    ("helpers.box_recovery_launch", "SurvivingSeat"),
    # The seat rounds' whole setup (nest, account, set, `start_seats`), adopted
    # by import from its home module by journeys that need two seats of one
    # account (the linux on-demand hydrate journey) — the same door as above.
    ("tests.test_filesync_seats", "_seat_run"),
    # The cross-nest community-room seats (a founder on the room's home, a
    # member on another nest, and the trio's third home seat), adopted by
    # import from their home module by the foreign-member journeys
    # (`test_conversation_room_community_foreign_member.py`) — the same door.
    ("tests.test_conversation_room_community_cross_nest", "cross_nest_room_seats"),
    ("tests.test_conversation_room_community_cross_nest", "cross_nest_room_trio"),
    # The hosted-ATProto world (nest, real PDS bridge, fake directory and DNS,
    # and a launched app logged in as its user), lifted out of the custody
    # journeys' module 2026-10-13 so the published-repo journeys share it.
    ("helpers.atproto_hosted_world", "hosted_world"),
})

#: The module form of the same imports — `from helpers import sync_seats`, then
#: `sync_seats.start_seats(...)` (`test_filesync_seats.py`) — drives an app
#: exactly as the name import does.
_DRIVER_FACTORY_MODULES = frozenset(
    module for module, _ in DRIVER_FACTORY_IMPORTS if "." in module)


def _is_fixture_decorator(dec: ast.AST) -> bool:
    target = dec.func if isinstance(dec, ast.Call) else dec
    if isinstance(target, ast.Attribute):
        return target.attr == "fixture"
    return isinstance(target, ast.Name) and target.id == "fixture"


def _is_autouse_fixture(dec: ast.AST) -> bool:
    if not (isinstance(dec, ast.Call) and _is_fixture_decorator(dec)):
        return False
    return any(kw.arg == "autouse" and isinstance(kw.value, ast.Constant) and kw.value.value is True
               for kw in dec.keywords)


def fixture_definitions(tree: ast.AST) -> dict:
    """`{fixture name: the argument names it requests}` for every `@pytest.fixture`
    (or bare `@fixture`) function in `tree`, at any nesting level."""
    out: dict = {}
    for node in ast.walk(tree):
        if not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            continue
        if any(_is_fixture_decorator(d) for d in node.decorator_list):
            args = list(node.args.args) + list(node.args.kwonlyargs)
            out[node.name] = {a.arg for a in args}
    return out


def app_launching_fixtures(*definition_maps: dict, doors: frozenset = APP_LAUNCHING_FIXTURES) -> frozenset:
    """The transitive closure: `doors`, plus every fixture that requests (directly
    or through other fixtures) one of them. Iterates to a fixed point, so the order
    of definitions never matters."""
    launching = set(doors)
    definitions: dict = {}
    for defs in definition_maps:
        definitions.update(defs)
    changed = True
    while changed:
        changed = False
        for name, requested in definitions.items():
            if name not in launching and requested & launching:
                launching.add(name)
                changed = True
    return frozenset(launching)


def conftest_fixtures(root: Path) -> dict:
    """The fixture definitions of `root/conftest.py`, or nothing when there is none
    (the lint's own tests build trees with no conftest at all)."""
    conftest = root / "conftest.py"
    if not conftest.exists():
        return {}
    source = conftest.read_text(encoding="utf-8", errors="replace")
    return fixture_definitions(_py_parse.parse(source, filename=str(conftest)))


@dataclass
class TestFacts:
    """One `test_*` function, as the tree spells it."""

    node_id: str            # repo-relative: `tests/e2e-unified/tests/test_x.py::test_y`
    path: Path
    line: int
    features: tuple = ()    # the slugs its `@pytest.mark.feature(...)` names
    drives_app: bool = False
    #: The app columns this test can ever witness — its `@pytest.mark.<app>` marks,
    #: module, class and function level folded together, intersected with any
    #: client-set parametrization it carries (`client_param_sets`). EMPTY means
    #: unrestricted, which means *every* column: such a test is parametrized over
    #: whichever apps the run selected. Never a hand list; see `APP_MARKERS`.
    apps: tuple = ()
    #: Its marks and its client-set parametrization share no app, so no run can ever
    #: select it. `apps` cannot say *no column*, so it keeps the marks and this flag
    #: is what a pin reads to make the contradiction loud.
    contradictory: bool = False
    #: The `OPT_IN_MARKERS` it carries (module, class and function folded together),
    #: plus `live` for a file under `tests/live/` — the witnesses a plain app selection
    #: collects but does not record.
    opt_in: tuple = ()
    #: The surface-registry keys its `@pytest.mark.requires_surface(...)` markers name
    #: (module, class and function folded together, in order) — read the way the app
    #: marks are (e2e-conventions.md convention 7, *The static reader is the
    #: catalog's*), so the matrix knows which surfaces a test needs without a run.
    surfaces: tuple = ()
    #: The host platforms its `@pytest.mark.host_platform(...)` markers allow
    #: (e2e-conventions.md convention 7, the fourth skip kind) — module, class and
    #: function folded by INTERSECTION, sorted, exactly the fold conftest's setup gate
    #: applies; `None` when it carries none (every platform). An empty tuple is a
    #: contradiction no host can run. `features_catalog.witness_platforms` reads it.
    platforms: tuple | None = None

    @property
    def rel(self) -> str:
        """The repo-relative file path, taken from the node id rather than recomputed.

        A caller may be linting a fixture tree that is not this repo (the lint's own
        tests build a whole miniature world in `tmp_path`), so a `relative_to(REPO)`
        here would raise on exactly the inputs that prove the rules work.
        """
        return self.node_id.split("::", 1)[0]


#: `{id(node): (node, {mark name: [its calls, walk order]}, {bare mark names})}`
#: while a `scan_file` runs, else None. Each decorator used to be walked once per
#: question asked of it — feature, surface, platform, two app vocabularies, three
#: parametrize readers — eight `ast.walk`s of one subtree, ~4 of the lint's 9 s on
#: macOS (2026-11-16; merge-gates.md § The 10-second budget, rule 7). One walk
#: answers all eight. The node is held in the entry so its id cannot be reused
#: while cached, and the map lives only for one file's scan: nothing outlives the
#: process, so it is the in-process memo rule 3 sanctions, never a verdict cache.
_MARK_INDEX: dict | None = None
#: The scanned module's source lines while a `scan_file` runs, else None. A
#: `<x>.mark.<name>` attribute spells the identifier `mark` inside its node's
#: lines, so a node whose lines never say `mark` has no mark and is not walked —
#: most decorators (`@pytest.fixture`) and nearly every helper function body
#: `scan_file`'s mark-helper test reads in full.
_SOURCE_LINES: list | None = None
_EMPTY_INDEX: tuple = ({}, frozenset())
#: The line breaks Python's tokenizer counts — never `str.splitlines`, which also
#: breaks at a form feed or ` ` and would shift every later `lineno`.
_LINE_BREAK = re.compile(r"\r\n|\r|\n")


def _mark_index(node: ast.AST) -> tuple:
    """`({name: [calls]}, {names})` — every `pytest.mark.<name>(...)` call in `node`
    by name, in `ast.walk` order, and every `<x>.mark.<name>` spelled bare or called."""
    cache = _MARK_INDEX
    if cache is not None:
        hit = cache.get(id(node))
        if hit is not None and hit[0] is node:
            return hit[1], hit[2]
    lines = _SOURCE_LINES
    first, last = getattr(node, "lineno", None), getattr(node, "end_lineno", None)
    if lines is not None and first is not None and last is not None \
            and not any("mark" in line for line in lines[first - 1:last]):
        return _EMPTY_INDEX
    calls: dict = {}
    marks: set = set()
    for sub in ast.walk(node):
        if isinstance(sub, ast.Call):
            target = sub.func
            if isinstance(target, ast.Attribute):
                owner = target.value
                if isinstance(owner, ast.Attribute) and owner.attr == "mark":
                    calls.setdefault(target.attr, []).append(sub)
                    marks.add(target.attr)
        elif isinstance(sub, ast.Attribute):
            owner = sub.value
            if isinstance(owner, ast.Attribute) and owner.attr == "mark":
                marks.add(sub.attr)
    if cache is not None:
        cache[id(node)] = (node, calls, marks)
    return calls, marks


def _mark_calls(node: ast.AST, name: str) -> list:
    """Every `@pytest.mark.<name>(...)` / `pytest.mark.<name>(...)` call in `node`."""
    return list(_mark_index(node)[0].get(name, ()))


def _constant_param_marks(node: ast.AST, scope: tuple) -> set:
    """App marks carried by a module constant a `parametrize` names (`_SEATS = [pytest.param(
    "android", marks=pytest.mark.android), …]`). pytest adds a param's marks to its item,
    so the run's app axis selects the arm exactly as if the decorator spelled them; the
    plain `_app_marks` walk sees only the decorator's own nodes and misses a constant."""
    found: set = set()
    for call in _mark_calls(node, "parametrize"):
        if len(call.args) >= 2 and isinstance(call.args[1], ast.Name) \
                and call.args[1].id in scope[0]:
            found |= _app_marks(scope[0][call.args[1].id])
    return found


def _feature_slugs(node: ast.AST) -> list:
    slugs = []
    for call in _mark_calls(node, "feature"):
        for arg in call.args:
            if isinstance(arg, ast.Constant) and isinstance(arg.value, str):
                slugs.append(arg.value)
    return slugs


def _surface_keys(node: ast.AST) -> list:
    keys = []
    for call in _mark_calls(node, "requires_surface"):
        for arg in call.args:
            if isinstance(arg, ast.Constant) and isinstance(arg.value, str):
                keys.append(arg.value)
    return keys


def _platform_marks(node: ast.AST) -> list:
    """One frozenset per `@pytest.mark.host_platform(...)` call in `node` — the twin of
    `_surface_keys`, kept per call because the marks fold by intersection, never union
    (`_fold_platforms`). A non-constant argument is left out: the parse cannot read it."""
    return [frozenset(arg.value for arg in call.args
                      if isinstance(arg, ast.Constant) and isinstance(arg.value, str))
            for call in _mark_calls(node, "host_platform")]


def _fold_platforms(marks) -> tuple | None:
    """The intersection of every `host_platform` mark, sorted — `None` for no mark."""
    allowed = None
    for mark in marks:
        allowed = set(mark) if allowed is None else allowed & mark
    return None if allowed is None else tuple(sorted(allowed))


def _app_marks(node: ast.AST, names: frozenset = APP_MARKERS) -> set:
    """Every `pytest.mark.<app>` in `node` — bare attribute or call, either spelling
    (`names` swaps the vocabulary: `OPT_IN_MARKERS` reads the opt-in suites the same way).

    Unlike `_mark_calls` this must see the BARE form, because that is how an app
    marker is almost always written (`@pytest.mark.windows`, no parentheses).
    """
    return _mark_index(node)[1] & names


def _helper_file(module: str, path: Path | None) -> Path | None:
    """The `tests/e2e-unified` helper module `module` names (`helpers.skew_client`),
    found beside the scanned file — its own directory and each ancestor — so a
    fixture world built under a temp dir resolves its own helpers, never the repo's."""
    if path is None or not module or module.split(".")[0] not in ("helpers", "common"):
        return None
    rel = Path(*module.split(".")).with_suffix(".py")
    for base in path.resolve().parents:
        if (base / rel).is_file():
            return base / rel
    return None


#: (helper path, mtime_ns, size, depth) → its `_module_scope`, or None when it
#: does not parse. Every test file importing from `helpers.*` used to re-parse
#: each helper it names: ~3,500 helper parses beside the 1,581 test files, about
#: two thirds of the lint's 16 s on macOS (merge-gates.md § The 10-second
#: budget). Keyed on the file's stat, so an edited helper is read again.
_HELPER_SCOPES: dict = {}


def _helper_scope(helper: Path, depth: int):
    try:
        st = helper.stat()
    except OSError:
        return None
    key = (helper.as_posix(), st.st_mtime_ns, st.st_size, depth)
    if key in _HELPER_SCOPES:
        return _HELPER_SCOPES[key]
    try:
        tree = _py_parse.parse(helper.read_text(encoding="utf-8", errors="replace"))
    except (OSError, SyntaxError):
        got = None
    else:
        got = _module_scope(tree, helper, depth)
    _HELPER_SCOPES[key] = got
    return got


def _module_scope(tree: ast.Module, path: Path | None = None, depth: int = 0) -> tuple:
    """`(constants, functions)` bound at module level — the names a client set may be
    spelled through (`AUTOSTART_APPS = ("windows",)`, `def _clients(*want): …`).

    An app set IMPORTED from a `helpers.*` module (`from helpers.skew_client import
    SKEW_CLIENTS, AT_REST_CLIENTS`) is resolved in the HELPER's own scope — the name
    may be a comprehension over a sibling constant that the importer never sees
    (`AT_REST_CLIENTS` filters `SKEW_CLIENTS`) — and bound here as the literal set it
    names; a name the parse cannot reduce to apps stays unbound (= unrestricted). A
    name the module binds itself wins over an import."""
    constants: dict = {}
    functions: dict = {}
    if depth < 3:
        for node in tree.body:
            if not isinstance(node, ast.ImportFrom) or node.level:
                continue
            helper = _helper_file(node.module or "", path)
            if helper is None:
                continue
            helper_scope = _helper_scope(helper, depth + 1)
            if helper_scope is None:
                continue
            for alias in node.names:
                if alias.name not in helper_scope[0]:
                    continue
                found = _app_set(helper_scope[0][alias.name], helper_scope)
                if found is not None:
                    constants[alias.asname or alias.name] = ast.Tuple(
                        elts=[ast.Constant(a) for a in sorted(found)], ctx=ast.Load())
    for node in tree.body:
        if isinstance(node, ast.Assign) and len(node.targets) == 1 \
                and isinstance(node.targets[0], ast.Name):
            constants[node.targets[0].id] = node.value
        elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name) \
                and node.value is not None:
            constants[node.target.id] = node.value
        elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            functions[node.name] = node
    return constants, functions


def _app_set(expr: ast.AST, scope: tuple, local: dict | None = None,
             depth: int = 0) -> frozenset | None:
    """The finite set of apps `expr` can evaluate to, or None when the parse cannot
    name one — and None always means *unrestricted*, the status quo, never a guess.

    Reads the idioms the tree spells: literal app-name lists, module constants,
    `*STARRED` constants, a filtering comprehension (`[c for c in want if …]` — a
    filter only ever shrinks, so its source bounds it), and a call to a module
    function whose single `return` is one of those, with its `*want` bound to the
    call's arguments (`_clients(*AUTOSTART_APPS)`, `_supported()`). The run-time
    intersection with `get_available_apps()` is the machine's, not the test's, so a
    bound on the set is exactly the columns the test can ever speak for.
    """
    # A recursion guard, never a limit on the idioms: a helper calling a seat helper
    # over a starred filtered constant that itself stars another constant is nine
    # levels deep (the offline-share module's `_group_bind_apps()`).
    if depth > 16:
        return None
    local = local or {}
    constants, functions = scope
    if isinstance(expr, ast.Constant):
        return frozenset({expr.value}) if expr.value in APP_MARKERS else None
    if isinstance(expr, (ast.List, ast.Tuple, ast.Set)):
        parts = [_app_set(e, scope, local, depth + 1) for e in expr.elts]
        return None if any(p is None for p in parts) else frozenset().union(*parts)
    if isinstance(expr, ast.Starred):
        return _app_set(expr.value, scope, local, depth + 1)
    if isinstance(expr, ast.Name):
        if expr.id in local:
            return local[expr.id]
        if expr.id in constants:
            return _app_set(constants[expr.id], scope, None, depth + 1)
        return None
    if isinstance(expr, (ast.ListComp, ast.SetComp, ast.GeneratorExp)):
        if len(expr.generators) != 1:
            return None
        gen = expr.generators[0]
        if not (isinstance(gen.target, ast.Name) and _yields_target(expr.elt, gen.target.id)):
            return None
        return _app_set(gen.iter, scope, local, depth + 1)
    if isinstance(expr, ast.Call) and isinstance(expr.func, ast.Name) \
            and expr.func.id in ("tuple", "list", "set", "frozenset") \
            and expr.func.id not in functions and len(expr.args) == 1 and not expr.keywords:
        return _app_set(expr.args[0], scope, local, depth + 1)
    if isinstance(expr, ast.Call) and isinstance(expr.func, ast.Name) \
            and expr.func.id in functions and not expr.keywords:
        fn = functions[expr.func.id].args
        if fn.posonlyargs or fn.args or fn.kwonlyargs:
            return None
        bound: dict = {}
        if fn.vararg is not None:
            parts = [_app_set(a, scope, local, depth + 1) for a in expr.args]
            if any(p is None for p in parts):
                return None
            bound[fn.vararg.arg] = frozenset().union(*parts)
        elif expr.args:
            return None
        returns = [n for n in ast.walk(functions[expr.func.id]) if isinstance(n, ast.Return)]
        if len(returns) != 1 or returns[0].value is None:
            return None
        return _app_set(returns[0].value, scope, bound, depth + 1)
    return None


def _yields_target(elt: ast.AST, target: str) -> bool:
    """Whether a comprehension element evaluates to its loop variable's app: the bare
    name, `pytest.param(<name>, …)` (pytest's param carries its first argument as the
    value — marks and an id ride beside it), or a conditional choosing between those
    (`pytest.param(app, marks=…) if app == "ios" else app`)."""
    if isinstance(elt, ast.Name):
        return elt.id == target
    if isinstance(elt, ast.IfExp):
        return _yields_target(elt.body, target) and _yields_target(elt.orelse, target)
    if isinstance(elt, ast.Call) and isinstance(elt.func, ast.Attribute) \
            and elt.func.attr == "param" and isinstance(elt.func.value, ast.Name) \
            and elt.func.value.id == "pytest" and len(elt.args) == 1:
        return _yields_target(elt.args[0], target)
    return False


def _indirect(call: ast.Call, name: str) -> bool:
    for kw in call.keywords:
        if kw.arg != "indirect":
            continue
        if isinstance(kw.value, ast.Constant):
            return kw.value.value is True
        if isinstance(kw.value, (ast.List, ast.Tuple)):
            return any(isinstance(e, ast.Constant) and e.value == name for e in kw.value.elts)
    return False


class SeatSet(frozenset):
    """A client set read off a `SECOND_APP_FIXTURES` seat's parametrization. It narrows
    a test only when the seat is the test's ONLY app (see `client_param_sets`)."""


def client_param_sets(node: ast.AST, scope: tuple) -> list:
    """Every client set an `@pytest.mark.parametrize` in `node` restricts the test to.

    Only the shape conftest's `_parametrized_clients` deselects on counts: ONE
    argname, parametrized `indirect` (a real fixture runs — a direct parametrization
    is pytest's pseudo-fixture, a plain value however app-like its strings), over a
    set the parse can name. A `SECOND_APP_FIXTURES` seat comes back as a `SeatSet`:
    beside the run's own `app` it launches a second app and the column stays the
    run's, but a test that requests no other app fixture IS its seat (conftest
    deselects it unless every seat value is selected), and `scan_file` narrows on it.
    """
    sets = []
    for call in _mark_calls(node, "parametrize"):
        if len(call.args) < 2 or not isinstance(call.args[0], ast.Constant) \
                or not isinstance(call.args[0].value, str):
            continue
        name = call.args[0].value.strip()
        if "," in name or not _indirect(call, name):
            continue
        found = _app_set(call.args[1], scope)
        if found is not None:
            sets.append(SeatSet(found) if name in SECOND_APP_FIXTURES else found)
    return sets


def parametrized_names(node: ast.AST) -> set:
    """Every argname an `@pytest.mark.parametrize` in `node` supplies — direct or
    indirect, and each of a comma-separated list. A test that parametrizes a fixture
    itself overrides that fixture's own `params=`, so those never narrow it."""
    names: set = set()
    for call in _mark_calls(node, "parametrize"):
        if call.args and isinstance(call.args[0], ast.Constant) \
                and isinstance(call.args[0].value, str):
            names |= {n.strip() for n in call.args[0].value.split(",") if n.strip()}
        elif call.args and isinstance(call.args[0], (ast.List, ast.Tuple)):
            names |= {e.value for e in call.args[0].elts
                      if isinstance(e, ast.Constant) and isinstance(e.value, str)}
    return names


def fixture_param_sets(tree: ast.Module, scope: tuple) -> dict:
    """`{fixture name: client set}` for every module-level `@pytest.fixture(params=…)`
    whose params the parse can name — the other spelling of the same restriction."""
    out: dict = {}
    for node in tree.body:
        if not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) \
                or node.name in SECOND_APP_FIXTURES:
            continue
        for dec in node.decorator_list:
            if not (isinstance(dec, ast.Call) and _is_fixture_decorator(dec)):
                continue
            for kw in dec.keywords:
                if kw.arg == "params":
                    found = _app_set(kw.value, scope)
                    if found is not None:
                        out[node.name] = found
    return out


#: Every statement node of a tree, at any nesting (`_py_parse.statements`, lifted
#: from here 2026-11-23 so the other tree scans share it). `_module_facts` asks
#: only of imports and function definitions, which Python's grammar allows only
#: as statements, so the answer is `ast.walk`'s; the expressions it skips were
#: ~5 of the lint's 9 s on macOS (2026-11-16; merge-gates.md § The 10-second
#: budget).
_statements = _py_parse.statements


def _module_facts(tree: ast.AST) -> tuple:
    """`(drives_browser, fixture definitions)` from ONE walk of the module.

    This answers, in a single pass, the three module-level questions `scan_file`
    used to ask with three separate full walks:

      * **Playwright anywhere in the module** — the web app is driven without the
        `app` fixture in the `platform/` suites, so a fixture scan alone would
        miss it;
      * **`from drivers import create_driver`** (or another
        `DRIVER_FACTORY_IMPORTS` pair) anywhere in the module — top level or
        inside a fixture body. Both of those mean the module drives an app, so
        they are ORed into one flag here rather than kept apart; nothing
        downstream ever distinguished them.
      * **`{fixture name: the argument names it requests}`** for every
        `@pytest.fixture` (or bare `@fixture`) function, at any nesting level.

    Why one walk. `ast.walk` over this tree's 757 test modules is the whole cost
    of the catalog lint: three walks per module was 5.2 M `iter_child_nodes`
    calls, ~72 % of a 5.77 s gate on Windows (2026-09-05). The three questions read
    disjoint node types and none of them can affect another's answer, so a
    single pass is the same answer for a third of the traversal.
    """
    browser = False
    fixtures: dict = {}
    for node in _statements(tree):
        if isinstance(node, ast.ImportFrom):
            if not browser:
                if (node.module or "").split(".")[0] == "playwright":
                    browser = True
                elif node.module and any(
                        (node.module, alias.name) in DRIVER_FACTORY_IMPORTS
                        or f"{node.module}.{alias.name}" in _DRIVER_FACTORY_MODULES
                        for alias in node.names):
                    browser = True
        elif isinstance(node, ast.Import):
            if not browser and any(a.name.split(".")[0] == "playwright" for a in node.names):
                browser = True
        elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            if any(_is_fixture_decorator(d) for d in node.decorator_list):
                args = list(node.args.args) + list(node.args.kwonlyargs)
                fixtures[node.name] = {a.arg for a in args}
    return browser, fixtures


def _class_autouse_drives_app(cls: ast.ClassDef, launching: frozenset) -> bool:
    """A class whose `autouse=True` fixture requests an app door drives an app in
    every one of its test methods (`class TestDeviceCards: @pytest.fixture(autouse=True)
    def setup(self, logged_in_app, …)`), even though the methods request only `self`."""
    for node in cls.body:
        if not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            continue
        if any(_is_autouse_fixture(d) for d in node.decorator_list):
            args = {a.arg for a in list(node.args.args) + list(node.args.kwonlyargs)}
            if args & launching:
                return True
    return False


def scan_file(path: Path, repo: Path = REPO, launching: frozenset | None = None) -> list:
    """`launching` is the app-launching fixture set the tree's conftest yields
    (`scan_tree` computes it once); the module's own fixture definitions are folded
    in here, so a test-local `@pytest.fixture def two_account_app(app)` counts too."""
    global _MARK_INDEX, _SOURCE_LINES
    source = path.read_text(encoding="utf-8", errors="replace")
    outer = _MARK_INDEX, _SOURCE_LINES
    _MARK_INDEX, _SOURCE_LINES = {}, _LINE_BREAK.split(source)
    try:
        return _scan_file(path, source, repo, launching)
    finally:
        _MARK_INDEX, _SOURCE_LINES = outer


def _scan_file(path: Path, source: str, repo: Path, launching: frozenset | None) -> list:
    tree = _py_parse.parse(source, filename=str(path))
    rel = path.relative_to(repo).as_posix()
    browser, own_fixtures = _module_facts(tree)
    launching = app_launching_fixtures(
        own_fixtures, doors=launching or APP_LAUNCHING_FIXTURES)

    scope = _module_scope(tree, path)
    param_fixtures = fixture_param_sets(tree, scope)

    module_slugs: list = []
    module_surfaces: list = []
    module_platforms: list = []
    module_apps: set = set()
    module_params: list = []
    module_overrides: set = set()
    module_opt: set = {"live"} if LIVE_DIR in "/" + rel else set()
    for node in tree.body:
        if isinstance(node, ast.Assign):
            for target in node.targets:
                if isinstance(target, ast.Name) and target.id == "pytestmark":
                    module_slugs.extend(_feature_slugs(node.value))
                    module_surfaces.extend(_surface_keys(node.value))
                    module_platforms.extend(_platform_marks(node.value))
                    module_apps |= _app_marks(node.value)
                    module_opt |= _app_marks(node.value, OPT_IN_MARKERS)
                    module_params.extend(client_param_sets(node.value, scope))
                    module_overrides |= parametrized_names(node.value)

    def requested_param_sets(requested: set, overridden: set) -> list:
        """The client sets of the params fixtures `requested` reaches, directly or
        through the module's own fixtures (`seeded(sync_app)`) — bar the ones the
        test parametrizes itself, whose own set `client_param_sets` already read."""
        seen: set = set()
        todo = list(requested)
        while todo:
            name = todo.pop()
            if name in seen:
                continue
            seen.add(name)
            todo.extend(own_fixtures.get(name, ()))
        return [param_fixtures[n] for n in sorted((seen - overridden) & set(param_fixtures))]

    # A module-local mark helper — a plain function the module applies as a bare
    # decorator (`@_desktop`), whose body applies `pytest.mark.<app>` /
    # `host_platform` marks to the test it wraps (`test_sign_out_tui.py`) — marks
    # its tests exactly as the literal decorators would. Its body is read in the
    # decorator's place, so such a test is not scanned as unmarked (and counted
    # on every column).
    mark_helpers = {
        node.name: node for node in tree.body
        if isinstance(node, ast.FunctionDef) and not node.name.startswith("test")
        and not node.decorator_list
        and (_app_marks(node) or _mark_calls(node, "host_platform"))
    }

    def expand(decorators) -> list:
        return [mark_helpers[d.id] if isinstance(d, ast.Name) and d.id in mark_helpers else d
                for d in decorators]

    facts: list = []

    def visit(fn, prefix: str, class_drives: bool = False,
              inherited_apps: frozenset = frozenset(),
              inherited_params: tuple = (),
              inherited_overrides: frozenset = frozenset(),
              inherited_opt: frozenset = frozenset(),
              inherited_surfaces: tuple = (),
              inherited_platforms: tuple = ()) -> None:
        slugs = list(module_slugs)
        surfaces = list(module_surfaces) + list(inherited_surfaces)
        platform_marks = list(module_platforms) + list(inherited_platforms)
        apps = set(module_apps) | set(inherited_apps)
        params = list(module_params) + list(inherited_params)
        overridden = set(module_overrides) | set(inherited_overrides)
        opt = set(module_opt) | set(inherited_opt)
        for dec in expand(fn.decorator_list):
            slugs.extend(_feature_slugs(dec))
            surfaces.extend(_surface_keys(dec))
            platform_marks.extend(_platform_marks(dec))
            apps |= _app_marks(dec) | _constant_param_marks(dec, scope)
            opt |= _app_marks(dec, OPT_IN_MARKERS)
            params.extend(client_param_sets(dec, scope))
            overridden |= parametrized_names(dec)
        args =list(fn.args.args) + list(fn.args.kwonlyargs)
        requested = {a.arg for a in args}
        params.extend(requested_param_sets(requested, overridden))
        fixtures = requested & launching
        # A seat narrows only a test that is nothing BUT its seat(s): any other app
        # fixture (or a browser the module drives) makes the run's own app the first
        # seat, and the seat a second app beside it.
        # Several seats are ONE restriction: conftest needs every seat value selected
        # and then keeps the item on an any-of match, so the test speaks for the union.
        seats = [p for p in params if isinstance(p, SeatSet)]
        params = [p for p in params if not isinstance(p, SeatSet)]
        if seats and not ((fixtures - SECOND_APP_FIXTURES) or browser or class_drives):
            params.append(frozenset().union(*seats))
        # Marks and a client-set parametrization both narrow — conftest keeps the
        # item only where they agree (`params & marker_platforms`).
        columns = set(apps)
        for restricted in params:
            columns = set(restricted) if not columns else columns & restricted
        contradictory = bool(params) and not columns
        facts.append(TestFacts(
            node_id=f"{rel}::{prefix}{fn.name}", path=path, line=fn.lineno,
            features=tuple(dict.fromkeys(slugs)),
            drives_app=bool(fixtures) or browser or class_drives,
            apps=tuple(sorted(apps if contradictory else columns)),
            contradictory=contradictory, opt_in=tuple(sorted(opt)),
            surfaces=tuple(dict.fromkeys(surfaces)),
            platforms=_fold_platforms(platform_marks)))

    for node in tree.body:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and node.name.startswith("test"):
            visit(node, "")
        elif isinstance(node, ast.ClassDef):
            class_drives = _class_autouse_drives_app(node, launching)
            # A class carries its marks to every method (`@pytest.mark.windows` on
            # `class TestFullJourneyInstalledApp` is the whole windows installer
            # journey's only app marker), and so does a class-body `pytestmark`.
            class_apps = set()
            class_params: list = []
            class_overrides: set = set()
            class_opt: set = set()
            class_surfaces: list = []
            class_platforms: list = []
            for dec in expand(node.decorator_list):
                class_surfaces.extend(_surface_keys(dec))
                class_platforms.extend(_platform_marks(dec))
                class_apps |= _app_marks(dec)
                class_opt |= _app_marks(dec, OPT_IN_MARKERS)
                class_params.extend(client_param_sets(dec, scope))
                class_overrides |= parametrized_names(dec)
            for sub in node.body:
                if isinstance(sub, ast.Assign) and any(
                        isinstance(t, ast.Name) and t.id == "pytestmark" for t in sub.targets):
                    class_surfaces.extend(_surface_keys(sub.value))
                    class_platforms.extend(_platform_marks(sub.value))
                    class_apps |= _app_marks(sub.value)
                    class_opt |= _app_marks(sub.value, OPT_IN_MARKERS)
                    class_params.extend(client_param_sets(sub.value, scope))
                    class_overrides |= parametrized_names(sub.value)
            for sub in node.body:
                if isinstance(sub, (ast.FunctionDef, ast.AsyncFunctionDef)) and sub.name.startswith("test"):
                    visit(sub, f"{node.name}::", class_drives, frozenset(class_apps),
                          tuple(class_params), frozenset(class_overrides), frozenset(class_opt),
                          tuple(class_surfaces), tuple(class_platforms))
    return facts


#: `scan_tree` answers for `(root, repo)`, keyed on a fingerprint of the files it
#: read. `features_lint.lint()` and `features_catalog.scan_app_marks()` — reached
#: from the same lint through rule 5's render — each ask for the whole tree, so
#: the gate parsed and walked all 757 test modules TWICE per run. They are the
#: same question, so the second one is free.
_SCAN_CACHE: dict = {}


def _tree_fingerprint(root: Path) -> tuple:
    """(path, mtime_ns, size) for every file `scan_tree` would read.

    The cache is keyed on this rather than on `(root, repo)` alone because a
    caller may legitimately scan one path twice with different content between
    the two — the catalog tests build a fixture world under `tmp_path`, and a
    path-only key would hand the second call the first one's answer. 13 ms over
    757 files on Windows, against the 2.9 s scan it decides to skip.
    """
    return tuple((p.as_posix(), st.st_mtime_ns, st.st_size)
                 for p in sorted(root.rglob("test_*.py"))
                 for st in (p.stat(),))


#: The scan's process pool (2026-11-17; `merge-gates.md` § The 10-second budget,
#: rule 7). The per-file scan is independent across files, so the sorted file list
#: is dealt into `_POOL_WIDTH * 4` interleaved chunks and scanned in worker
#: processes started for this one scan and told to stop once its answer is in —
#: they end, at the latest, with the process, and no state of theirs is read
#: again, so rule 3's ruling against a parse cache stands. Fixed, never a knob: rule 7 counts
#: the four extra processes, for about one second, inside the gate phase's
#: uncounted width.
_POOL_WIDTH = 4
#: Below this many files the scan stays serial and in-process: starting the
#: workers (spawn on macOS and Windows, each importing this module) costs more than
#: a fixture world of a few files takes to scan.
_POOL_MIN_FILES = 64
#: The pool's maker, a module attribute so the tests can stand in a pool that
#: cannot start, or one that records that it was started.
_make_pool = ProcessPoolExecutor


def _scan_chunk(chunk: list, repo: Path, launching: frozenset) -> list:
    """The pool's worker: `[(index, [TestFacts, ...]), ...]` for one chunk of
    `(index, path)` pairs, the cyclic collector paused as in `scan_tree`.
    Module-level, so a spawned child finds it by name (`features_scan`, importable
    there because spawn hands the child the parent's `sys.path`); `_HELPER_SCOPES`
    is per process, so each worker parses the helpers its own files import."""
    paused = gc.isenabled()
    gc.disable()
    try:
        return [(i, scan_file(path, repo=repo, launching=launching)) for i, path in chunk]
    finally:
        if paused:
            gc.enable()


def _start_pooled(files: list, repo: Path, launching: frozenset):
    """The pool started and every chunk of `files` submitted to it — `(pool,
    futures)`, the workers scanning when this returns — or None when no pool could
    be had, so the caller falls back to the serial loop and the lint never goes red
    for want of a pool."""
    n = _POOL_WIDTH * 4
    indexed = list(enumerate(files))
    chunks = [c for c in (indexed[k::n] for k in range(n)) if c]
    try:
        pool = _make_pool(max_workers=_POOL_WIDTH)
    except (OSError, BrokenProcessPool):
        return None
    try:
        futures = [pool.submit(_scan_chunk, chunk, repo, launching) for chunk in chunks]
    except (OSError, BrokenProcessPool):
        pool.shutdown(wait=False, cancel_futures=True)
        return None
    return pool, futures


def _collect_pooled(started: tuple, n_files: int):
    """Each file's facts in `files` order, gathered from `_start_pooled`'s chunks —
    or None when a worker died, for the serial fallback. An error a file's own scan
    raises is raised here as the serial loop would.

    The pool is shut down WITHOUT waiting for its workers to exit: every answer is
    in hand by then, and a spawned worker's exit — its interpreter tearing down the
    trees and helper scopes it built — took 0.6 s on Windows after the last result
    (2026-11-23; merge-gates.md § The 10-second budget, rule 4, *The four, sped
    up*). The workers are told to stop here and the process waits for them at its
    own exit (`concurrent.futures`' exit hook), by when the caller's remaining work
    has covered their teardown; nothing they hold is read again."""
    pool, futures = started
    per_file: list = [None] * n_files
    try:
        for future in futures:
            for i, facts in future.result():
                per_file[i] = facts
    except (OSError, BrokenProcessPool):
        return None
    finally:
        pool.shutdown(wait=False, cancel_futures=True)
    return per_file


class Scan:
    """A `scan_tree` in flight (`start_scan`): `result()` is the answer
    `scan_tree` gives, `close()` abandons it. A tree large enough for the pool is
    being scanned in the workers from the moment the handle exists, so the caller
    does its own work meanwhile; a smaller one is scanned serially, in-process, at
    `result()`."""

    def __init__(self, key, root: Path, repo: Path, launching, files, started, out=None):
        self._key, self._root, self._repo = key, root, repo
        self._launching, self._files, self._started = launching, files, started
        self._out = out

    def result(self) -> dict:
        if self._out is not None:
            return self._out
        out: dict = {}
        per_file = None
        if self._started is not None:
            started, self._started = self._started, None
            per_file = _collect_pooled(started, len(self._files))
        if per_file is not None:
            # Merged in sorted-path order, then file order: the serial loop's
            # insertion order, which every caller iterates.
            for facts_of_file in per_file:
                for facts in facts_of_file:
                    out[facts.node_id] = facts
        else:
            _scan_serial(self._files, self._repo, self._launching, out)
        self._out = _SCAN_CACHE[self._key] = out
        return out

    def close(self) -> None:
        """Abandon the scan: the pool, if any, is stopped and nothing is cached."""
        if self._started is not None:
            pool, _futures = self._started
            self._started = None
            pool.shutdown(wait=False, cancel_futures=True)


def _scan_serial(files: list, repo: Path, launching: frozenset, out: dict) -> None:
    # The cyclic collector paused over the walk: each parse allocates tens of
    # thousands of nodes, every few hundred allocations start a collection, and
    # an AST holds no reference cycle (no parent links), so refcounting frees
    # every tree the moment its file is done and the collector finds nothing —
    # ~0.7 s of a 4 s scan on macOS (2026-11-16; merge-gates.md § The 10-second
    # budget, rule 7). Restored on every exit.
    paused = gc.isenabled()
    gc.disable()
    try:
        for path in files:
            for facts in scan_file(path, repo=repo, launching=launching):
                out[facts.node_id] = facts
    finally:
        if paused:
            gc.enable()


def start_scan(root: Path = E2E, repo: Path = REPO) -> Scan:
    """`scan_tree`, started: the cache read and, for a tree of `_POOL_MIN_FILES` or
    more, the pool scanning when this returns, so a caller with work of its own
    that needs no test facts does it while the workers parse (`features_lint.lint`
    loads the catalog and its ledger meanwhile — merge-gates.md § The 10-second
    budget, rule 4, *The four, sped up*). `Scan.result()` gives `scan_tree`'s
    answer and caches it; a caller that returns without it calls `Scan.close()`."""
    if not root.exists():
        return Scan(None, root, repo, None, [], None, out={})
    conftest = root / "conftest.py"
    conftest_stamp = None
    if conftest.exists():
        st = conftest.stat()
        conftest_stamp = (st.st_mtime_ns, st.st_size)
    key = (root.as_posix(), repo.as_posix(), conftest_stamp, _tree_fingerprint(root))
    cached = _SCAN_CACHE.get(key)
    if cached is not None:
        return Scan(key, root, repo, None, [], None, out=cached)

    launching = app_launching_fixtures(conftest_fixtures(root))
    files = sorted(root.rglob("test_*.py"))
    started = _start_pooled(files, repo, launching) if len(files) >= _POOL_MIN_FILES else None
    return Scan(key, root, repo, launching, files, started)


def scan_tree(root: Path = E2E, repo: Path = REPO) -> dict:
    """`{node id: TestFacts}` for every `test_*.py` under `root`."""
    return start_scan(root, repo).result()
