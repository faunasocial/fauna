// Deno test for the page shape per layout class (`docs/goal/ui/README.md`
// § Navigation model → *Page shape per class*) as the SPA reads it: the wasm
// face `paneShape` of shared Rust's `fauna_core::presentation::PaneShape::of`
// (the rule itself is pinned by fauna-core's own unit tests; this checks the
// face `PushPanes` calls carries it, in the serde form `#lib/wasm` types).
// Needs the built bundle (`just wasm`); a bundle built before the export
// existed skips. Run via:
//
//     deno test --allow-read apps/fauna-web/src/lib/panes.test.ts

type PaneShape = { shown: boolean[]; back: boolean; side_by_side: boolean };
type Face = (cls: string, panes: number, rootPanes: number, depth: number) => PaneShape;

const wasmModuleUrl = new URL('../../static/fauna_wasm.js', import.meta.url);
const wasmBinaryUrl = new URL('../../static/fauna_wasm_bg.wasm', import.meta.url);

let paneShape: Face | undefined;
try {
  const mod = await import(wasmModuleUrl.href);
  await mod.default({ module_or_path: await Deno.readFile(wasmBinaryUrl) });
  if (typeof mod.paneShape === 'function') paneShape = mod.paneShape as Face;
} catch {
  paneShape = undefined;
}

function assertEquals<T>(actual: T, expected: T, msg?: string): void {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${msg ?? 'assertEquals'}: ${a} !== ${e}`);
}

const shape = (cls: string, panes: number, depth: number, root = 1) => paneShape!(cls, panes, root, depth);
const ignore = paneShape === undefined;

Deno.test({
  name: 'compact paints only the pane at the push depth, back above any pushed pane',
  ignore,
  fn: () => {
    assertEquals(shape('compact', 2, 0), { shown: [true, false], back: false, side_by_side: false });
    assertEquals(shape('compact', 2, 1), { shown: [false, true], back: true, side_by_side: false });
    assertEquals(shape('compact', 3, 1), { shown: [false, true, false], back: true, side_by_side: false });
    assertEquals(shape('compact', 3, 2), { shown: [false, false, true], back: true, side_by_side: false });
    // A depth past the last pane is the last pane: the selection survives.
    assertEquals(shape('compact', 2, 2), { shown: [false, true], back: true, side_by_side: false });
  },
});

Deno.test({
  name: 'medium and expanded paint two panes, a third pushed over the second beside the list',
  ignore,
  fn: () => {
    for (const cls of ['medium', 'expanded']) {
      assertEquals(shape(cls, 2, 1), { shown: [true, true], back: false, side_by_side: true }, cls);
      assertEquals(shape(cls, 3, 1), { shown: [true, true, false], back: false, side_by_side: true }, cls);
      assertEquals(shape(cls, 3, 2), { shown: [true, false, true], back: true, side_by_side: true }, cls);
    }
  },
});

Deno.test({
  name: 'large paints every pane side by side, no back',
  ignore,
  fn: () => {
    assertEquals(shape('large', 3, 0), { shown: [true, true, true], back: false, side_by_side: true });
    assertEquals(shape('large', 3, 2), { shown: [true, true, true], back: false, side_by_side: true });
  },
});

Deno.test({
  name: 'an unknown class is refused, never guessed',
  ignore,
  fn: () => {
    let threw = false;
    try {
      shape('huge', 2, 0);
    } catch {
      threw = true;
    }
    assertEquals(threw, true);
  },
});
