import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "box" | "sphere" | "cut" | "add" };
const paint = "vcolor(low=(1,0,0),high=(0,0,1))";
const scene = host<ScultaSession, Action, boolean>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval(`base = sphere(1,segs=16) | ${paint}`);
    return s;
  },
  act(s, { op }) {
    // Always edit the last painted source so repeated cuts cannot remove it.
    s.eval({
      box: `base = box(2,2,2) | ${paint}`,
      sphere: `base = sphere(1,segs=16) | ${paint}`,
      cut: "result = base | cut(box(1,1,3))",
      add: "result = base | add(box(1,1,3))",
    }[op], { strict: true });
    const glb = Buffer.from(s.exportBytes("glb"));
    const doc: { meshes: { primitives: { attributes: { COLOR_0?: number } }[] }[] } = JSON.parse(glb.toString("utf8", 20, 20 + glb.readUInt32LE(12)));
    return doc.meshes[0].primitives.some(p => p.attributes.COLOR_0 !== undefined);
  },
  close: (s) => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "painted-boolean",
  hosts: { scene },
  maxSteps: 5,
  choices: () => (["box", "sphere", "cut", "add"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, painted) {
    expect(painted, "export-keeps-vertex-colors").toEqual(true);
  },
});
