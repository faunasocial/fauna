"""_py_parse.py — `ast.parse` for the tree-wide scans, in time linear in a file's
f-strings, and the two cheap readings those scans share.

WHY A FILE IS PARSED IN CHUNKS. CPython's parse of a source string costs, for
each f-string replacement field, time in proportion to the source text that
follows it, so a large file full of f-strings parses in time quadratic in its
size. Measured on Windows (Python 3.14.3, 2026-11-23): 1,000 small f-string
functions parse in 1.28 s placed before 8,000 plain functions and in 0.28 s
placed after them; the repository's largest script (2.2 MB) took 2.2-3.6 s
whole, a third of one merge gate's 6.7 s of parse over 723 files. The
tokenizer alone is linear (0.13 s for 1.9 MB), so the cost is in the parse,
and a file parsed as a sequence of pieces pays it only within each piece.

`parse` cuts the source at top-level statement boundaries into pieces of
about `CHUNK` characters, parses each piece on its own and joins their
statements into one `ast.Module`. Each piece is parsed behind as many newlines
as precede it in the file, so every node keeps the line and column `ast.parse`
gives it, and the result compares equal under
`ast.dump(..., include_attributes=True)`: checked over all 2,844 Python files
of `scripts/`, `tests/e2e-unified/` and `tests/scripts/` when it was built,
and pinned by its tests — a fixture for each
rule below and the repository's largest files compared whole.

WHY A CUT IS EXACT. A cut is tried only at the start of a line whose first
character may start a statement (not whitespace, `#` or a closing bracket),
and kept only when the piece
before it parses. The tokenizer reads left to right, so a piece cut inside a
string, a bracket or a backslash continuation ends unterminated and fails to
parse, and the cut moves on. A piece that parses therefore ends at a real
statement boundary at indentation 0, where only `elif`, `else`, `except` and
`finally` continue the statement before them; a line starting with one of
those is never a cut. Two parser states outlive a statement, and both are
handled: a `from __future__` import is recognised only at the start of the
text parsed, so no cut is made before the last `__future__` in the file; and
`barry_as_FLUFL` changes how every later line parses, so a file naming it is
parsed whole, as is a file holding a carriage return (the tokenizer breaks
lines there, the line count here does not). A source that does not parse
still raises `SyntaxError`, from the piece that holds the error.

A failed piece doubles before it is tried again, so a long string with
column-0 lines in it costs a few extra parses, never one per line.

Nothing here outlives the call: no cache, no state between files.
"""

from __future__ import annotations

import ast
import bisect
import re
import unicodedata

#: The size a piece is cut at, in characters: past it the next statement
#: boundary ends the piece. Below about 16 KB the pieces' own fixed cost and
#: above about 32 KB the f-string cost each start to show (measured on Windows,
#: 2026-11-23: 4, 8, 16 and 32 KB gave 2.72, 2.64, 2.88 and 2.94 s over the
#: same 723 files that parse whole in 6.7-6.9 s).
CHUNK = 8192

#: A line that may start a top-level statement: at column 0 and not
#: whitespace, a comment or a closing bracket (which ends a construct, as at
#: the foot of every multi-line call, and never starts one).
_CUT = re.compile(r"^(?![\s#)\]}])", re.M)
_CONTINUES = re.compile(r"(?:else|elif|except|finally)\b")


def parse(source: str, filename: str = "<unknown>") -> ast.Module:
    """`ast.parse(source, filename=filename)`: the same tree, line and column
    for line and column, and `SyntaxError` where it raises one."""
    if (not isinstance(source, str) or len(source) <= 2 * CHUNK
            or "\r" in source or "barry_as_FLUFL" in source):
        return ast.parse(source, filename=filename)
    cuts = [m.start() for m in _CUT.finditer(source, source.rfind("__future__") + 1)]
    size = len(source)
    body: list = []
    start = line = k = 0
    while start < size:
        want = start + CHUNK
        while True:
            k = bisect.bisect_left(cuts, want, k)
            while k < len(cuts) and _CONTINUES.match(source, cuts[k]):
                k += 1
            end = cuts[k] if k < len(cuts) else size
            try:
                piece = ast.parse("\n" * line + source[start:end], filename=filename)
                break
            except SyntaxError:
                if end == size:
                    raise
                want = start + 2 * (end - start)
        body.extend(piece.body)
        line += source.count("\n", start, end)
        start = end
    return ast.Module(body=body, type_ignores=[])


#: The fields that hold a STATEMENT list (or, for `handlers`/`cases`, the
#: clauses that hold one).
STATEMENT_FIELDS = ("body", "orelse", "finalbody", "handlers", "cases")


def statements(tree: ast.AST):
    """Every statement node of `tree`, at any nesting — `ast.walk` minus the
    expression subtrees (and with the `except`/`case` clauses that hold
    statements). A question about a node kind Python's grammar allows only as
    a statement (an import, a definition, an `assert`) gets the same answer
    from this walk; the expressions it skips are most of a module's nodes —
    about 5 of `features-lint`'s 9 s on macOS (2026-11-16)."""
    todo = [tree]
    while todo:
        node = todo.pop()
        yield node
        for field in STATEMENT_FIELDS:
            children = getattr(node, field, None)
            if isinstance(children, list):
                todo.extend(c for c in children if isinstance(c, ast.AST))


def nodes_of(tree: ast.AST, kinds) -> list:
    """Every node of `tree` that is an instance of `kinds`: the nodes
    `ast.walk` yields of those kinds, in another order (depth first, last
    child first). About half `ast.walk`'s cost (0.68 s against 1.22-1.36 s
    over the 87,588 list, tuple, comparison and binary nodes of `scripts/`,
    Windows, 2026-11-23): one loop over each node's fields in place of a
    generator per node. For a caller that does not depend on visiting order."""
    found = []
    todo = [tree]
    pop, push, keep = todo.pop, todo.append, found.append
    while todo:
        node = pop()
        if isinstance(node, kinds):
            keep(node)
        for name in node._fields:
            value = getattr(node, name, None)
            if value.__class__ is list:
                for child in value:
                    if isinstance(child, ast.AST):
                        push(child)
            elif isinstance(value, ast.AST):
                push(value)
    return found


def identifier_text(source: str) -> str:
    """`source` with every identifier spelled as its parsed name — Python
    folds an identifier to NFKC, so `ｉｓ_visible` names `is_visible`. A name
    absent from this text names no node of the file's tree, which lets a scan
    skip the parse of a file that cannot hold what it looks for. ASCII and
    already-normal text is returned as it is."""
    if source.isascii() or unicodedata.is_normalized("NFKC", source):
        return source
    return unicodedata.normalize("NFKC", source)
