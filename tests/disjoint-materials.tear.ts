import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "cut" | "add" };
const scene = host<ScultaSession, Action, string[]>({
  async open() {
    const s = (await loadSculta()).createSession();
    // The tool lies within the sphere's bounds but entirely outside its surface.
    s.eval(`p = sphere(1,segs=16) | mat("base",color=(1,0,0))
tool = box(0.125,0.125,0.125) | move(0.875,0.875,0.875) | mat("tool",color=(0,0,1))`);
    return s;
  },
  act(s, { op }) {
    s.eval(`p = p | ${op}(tool)`, { strict: true });
    const glb = Buffer.from(s.exportBytes("glb"));
    const doc: {
      meshes: { primitives: { material: number }[] }[];
      materials: { name: string }[];
    } = JSON.parse(glb.toString("utf8", 20, 20 + glb.readUInt32LE(12)));
    return doc.meshes[0].primitives.map(p => doc.materials[p.material].name).sort();
  },
  close: (s) => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "disjoint-materials",
  hosts: { scene },
  maxSteps: 4,
  choices: () => [choice<Action>({ op: "add" }), choice<Action>({ op: "cut" })],
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action }, materials) {
    expect(materials, "export-binds-both-materials").toEqual(action.op === "add" ? ["base", "tool"] : ["base"]);
  },
});
