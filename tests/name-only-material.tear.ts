import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const edits = {
  reuse: 'mat("wood")',
  keyword: 'material(name="wood")',
  repeat: 'mat("wood",color=(1,0,0))',
  other: 'mat("steel")',
  replaced: 'mat("wood") | mat("steel")',
};
type Action = { op: keyof typeof edits };

const scene = host<ScultaSession, Action, boolean>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval('a = box(1,1,1) | mat("wood",color=(1,0,0))');
    return s;
  },
  act(s, { op }) {
    const obs = s.eval(`b = box(1,1,1,at=(2,0,0)) | ${edits[op]}`, { strict: true });
    // Count only materials actually referenced by the exported primitives.
    const glb = Buffer.from(s.exportSceneBytes("glb"));
    const doc = JSON.parse(glb.toString("utf8", 20, 20 + glb.readUInt32LE(12)));
    const colors = new Set<string>();
    for (const mesh of doc.meshes) {
      for (const primitive of mesh.primitives) {
        const mat = doc.materials[primitive.material];
        if (mat.name === "wood") colors.add(JSON.stringify(mat.pbrMetallicRoughness.baseColorFactor));
      }
    }
    const warnings = obs.warnings.filter(w => w.includes('mat("wood")'));
    return warnings.length === Number(colors.size > 1);
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "name-only-material",
  hosts: { scene },
  maxSteps: 3,
  choices: () => (Object.keys(edits) as Action["op"][]).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, ok) { expect(ok, "warn-for-conflicting-materials").toEqual(true); },
});
