import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";
import { texturedBox } from "./glb-fixture";

const expected = {
  kept: "",
  conflict: "emissive",
  normal: "normal maps",
  extra: "extra UV sets",
  override: "textures sampled from TEXCOORD_1+",
};
type Action = { op: string; kind: keyof typeof expected };
const scene = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, kind }) {
    const src = texturedBox(s, doc => {
      const m = doc.materials[0];
      doc.extensionsUsed = ["KHR_texture_transform"];
      const xf = { offset: [0.25, 0], texCoord: kind === "override" ? 1 : 0 };
      const info = { index: 0, extensions: { KHR_texture_transform: xf } };
      m.pbrMetallicRoughness.baseColorTexture = info;
      if (kind === "conflict") m.emissiveTexture = { index: 0 };
      if (kind === "normal") m.normalTexture = { index: 0 };
      if (kind === "extra" || kind === "override") {
        const attrs = doc.meshes[0].primitives[0].attributes;
        attrs.TEXCOORD_1 = attrs.TEXCOORD_0;
      }
    });
    s.insertAsset("asset.glb", src);
    const call = op + '("asset.glb")';
    const obs = s.eval(op === "load_scene" ? call : "item = " + call);
    return obs.warnings.filter(w => w.includes("GLB features")).join("\n");
  },
  close: s => s.free(),
});
export default test<Action, undefined, { scene: typeof scene }>({
  id: "glb-warnings",
  hosts: { scene },
  maxSteps: 1,
  choices: () => ["load", "import", "load_scene", "load_solid"].flatMap(op =>
    (Object.keys(expected) as Action["kind"][]).map(kind => choice<Action>({ op, kind }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action: { kind } }, message) {
    const ok = kind === "kept" ? message === "" : message.includes(expected[kind]);
    expect(ok && !message.includes("texture transforms"), "warn-only-dropped").toEqual(true);
  },
});
