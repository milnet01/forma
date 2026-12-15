import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "triangles" | "strip"; mirrored: boolean };

// Two tetrahedra share positions. Only the second node changes encoding.
function pair({ op, mirrored }: Action) {
  const positions = new Float32Array([0,0,0, 1,0,0, 0,1,0, 0,0,-1]);
  const indices = new Uint16Array([0,1,2, 2,1,3, 2,3,0, 0,3,1, 0,1,2,3,0,1]);
  const bin = Buffer.concat([Buffer.from(positions.buffer), Buffer.from(indices.buffer)]);
  const doc = {
    asset: { version: "2.0" }, scene: 0, scenes: [{ nodes: [0, 1] }],
    nodes: [{ mesh: 0 }, { mesh: 1, translation: [3,0,0], scale: [mirrored ? -1 : 1, 1, 1] }],
    meshes: [false, op === "strip"].map(strip => ({
      primitives: [{ attributes: { POSITION: 0 }, indices: strip ? 2 : 1, mode: strip ? 5 : 4 }],
    })),
    buffers: [{ byteLength: bin.length }],
    bufferViews: [
      { buffer: 0, byteLength: 48 },
      { buffer: 0, byteOffset: 48, byteLength: 24 },
      { buffer: 0, byteOffset: 72, byteLength: 12 },
    ],
    accessors: [
      { bufferView: 0, componentType: 5126, count: 4, type: "VEC3", min: [0,0,-1], max: [1,1,0] },
      { bufferView: 1, componentType: 5123, count: 12, type: "SCALAR" },
      { bufferView: 2, componentType: 5123, count: 6, type: "SCALAR" },
    ],
  };
  const json = JSON.stringify(doc);
  const chunk = Buffer.from(json.padEnd(Math.ceil(json.length / 4) * 4));
  const words = (...values: number[]) => Buffer.from(new Uint32Array(values).buffer);
  return Buffer.concat([
    words(0x46546c67, 2, 28 + chunk.length + bin.length, chunk.length, 0x4e4f534a),
    chunk, words(bin.length, 0x004e4942), bin,
  ]);
}

const scene = host<ScultaSession, Action, boolean>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, action) {
    s.insertAsset("pair.glb", pair(action));
    const p = s.eval('p = load("pair.glb")', { strict: true }).parts.p;
    return p.watertight && p.consistent_winding && p.components === 2 && p.verts === 8 && p.faces === 8
      && Math.abs(p.volume - 1 / 3) < 1e-6;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "glb-strips",
  hosts: { scene },
  maxSteps: 1,
  choices: () => (["strip", "triangles"] as const).flatMap(op =>
    [false, true].map(mirrored => choice<Action>({ op, mirrored }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, ok) { expect(ok, "keep-both-tetrahedra").toEqual(true); },
});
