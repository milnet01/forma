import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";
import { texturedBox } from "./glb-fixture";

type Action = { emissive: boolean; rotate: boolean; override: boolean };
function uvs(glb: Buffer) {
  const end = 20 + glb.readUInt32LE(12);
  const doc = JSON.parse(glb.toString("utf8", 20, end));
  const prim = doc.meshes[0].primitives[0];
  const acc = doc.accessors[prim.attributes.TEXCOORD_0];
  const view = doc.bufferViews[acc.bufferView];
  const start = end + 8 + (view.byteOffset ?? 0) + (acc.byteOffset ?? 0);
  return Array.from({ length: acc.count }, (_, i) => {
    const off = start + i * (view.byteStride ?? 8);
    return [glb.readFloatLE(off), glb.readFloatLE(off + 4)];
  });
}

const scene = host<ScultaSession, Action, boolean>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { emissive, rotate, override }) {
    const src = texturedBox(s, doc => {
      doc.extensionsUsed = ["KHR_texture_transform"];
      const xf = { offset: [0.25, 0.75], scale: [0.5, 0.25], rotation: rotate ? Math.PI / 2 : 0, texCoord: 0 };
      const info = { index: 0, texCoord: override ? 1 : 0, extensions: { KHR_texture_transform: xf } };
      if (emissive) doc.materials[0].emissiveTexture = info;
      else doc.materials[0].pbrMetallicRoughness.baseColorTexture = info;
    });
    s.insertAsset("atlas.glb", src);
    s.eval('p = load("atlas.glb")');
    const out = Buffer.from(s.exportBytes("glb"));
    const doc = JSON.parse(out.toString("utf8", 20, 20 + out.readUInt32LE(12)));
    if (doc.images?.length !== 1) return false;
    const actual = uvs(out);
    const expected = uvs(src).map(([u, v]) =>
      rotate ? [0.25 + v / 4, 0.75 - u / 2] : [0.25 + u / 2, 0.75 + v / 4]);
    return actual.length === expected.length && expected.every(([u, v]) =>
      actual.some(([x, y]) => Math.abs(x - u) < 1e-5 && Math.abs(y - v) < 1e-5));
  },
  close: s => s.free(),
});
export default test<Action, undefined, { scene: typeof scene }>({
  id: "glb-transform",
  hosts: { scene },
  maxSteps: 1,
  choices: () => [true, false].flatMap(emissive => [true, false].flatMap(rotate =>
    [true, false].map(override => choice<Action>({ emissive, rotate, override })))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, ok) { expect(ok, "atlas-uvs").toEqual(true); },
});
