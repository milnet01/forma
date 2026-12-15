import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const edits = ["flat()", "mirror(x)", "decimate(0.75)", "unwrap()", 'tangents("radial")'];
type Action = { edit: string };

function attributes(bytes: Uint8Array) {
  const b = Buffer.from(bytes);
  const doc = JSON.parse(b.toString("utf8", 20, 20 + b.readUInt32LE(12)));
  const attrs = doc.meshes[0].primitives[0].attributes;
  const count = doc.accessors[attrs.POSITION].count;
  return ["NORMAL", "COLOR_0", "TEXCOORD_0", "TANGENT"].map(key =>
    doc.accessors[attrs[key]]?.count === count);
}

const scene = host<ScultaSession, Action, boolean[][]>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { edit }) {
    s.eval("p = sphere(1,segs=16,rings=8) | vcolor(low=(1,0,0),high=(0,0,1)) | " + edit);
    const glb = s.exportBytes("glb");
    const before = attributes(glb);
    s.insertAsset("paint.glb", glb);
    s.eval('p = load("paint.glb")');
    return [before, attributes(s.exportBytes("glb"))];
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "glb-attributes",
  hosts: { scene },
  maxSteps: 1,
  choices: () => edits.map(edit => choice<Action>({ edit })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action }, result) {
    const uv = /^(unwrap|tangents)/.test(action.edit);
    const expected = [true, true, uv, uv];
    expect(result, "glb-attribute-counts").toEqual([expected, expected]);
  },
});
