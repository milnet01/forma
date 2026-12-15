import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { ScultaEngine, loadSculta, evalPipe, exportMesh } from "../lib/index.mjs";

const marker = /SCULTA_BOOLEAN_APPROXIMATE/;
const shifted = "p=box(2,2,2)|add(box(1,1,1)|rot(0,0,0.0000001),at=(1.499999,1,1.5))";
const exact = "p=box(2,2,2)|add(box(2,2,2),at=(1,0,0))";
const bytes = await readFile(new URL("../wasm/sculta.wasm", import.meta.url));
const wasm = await WebAssembly.compile(bytes);
const engine = await loadSculta(wasm, { fresh: true });
assert.equal(engine.exports.sculta_boolean_nudge_policy_version(), 2);
for (const exports of [{}, { sculta_boolean_nudge_policy_version: () => 1 }]) {
  assert.throws(() => new ScultaEngine({ exports }), /SCULTA_WASM_POLICY_MISMATCH/);
}

const session = engine.createSession();
try {
  assert.throws(() => session.eval(shifted), marker);
  assert.deepEqual(Object.keys(session.inspect().parts), []);
  const obs = session.eval(shifted, { strict: false });
  assert.equal(obs.ok, true);
  assert.equal(obs.boolean_approximate, true);
  assert.ok(obs.warnings.some(w => marker.test(w)));
  assert.ok(session.exportBytes("stl").length > 84);

  // Switching to strict mode protects both part and scene exports.
  assert.throws(() => session.eval(exact, { strict: true }), marker);
  assert.throws(() => session.exportBytes("stl"), marker);
  assert.throws(() => session.exportSceneBytes("glb"), marker);
  assert.equal(session.inspect().boolean_approximate, true);
  session.tx("undo");
  assert.equal(session.eval(exact).boolean_approximate, false);
} finally {
  session.free();
}

const obs = await evalPipe(exact, { wasm });
assert.equal(obs.boolean_approximate, false);
assert.equal(obs.parts.p.volume, 12);
await assert.rejects(exportMesh(shifted, "stl", { wasm, strict: false }), marker);
await assert.rejects(exportMesh(shifted, "glb", { wasm, strict: false, scene: true }), marker);
assert.ok((await exportMesh(exact, "stl", { wasm })).length > 84);
console.log("PASS: WASM Boolean policy, rollback and byte exports");
