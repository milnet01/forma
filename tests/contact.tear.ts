import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "slide"; dx: number } | { op: "cut" };
const scene = host<ScultaSession, Action, number>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval("p = box(2,2,2)");
    return s;
  },
  act(s, a) {
    // Only slide along X. The cutter touches y=1 and z=1 but never enters the box.
    const edit = a.op === "slide" ? `move(${a.dx},0,0)` : "cut(box(1,1,1), at=(1.5,1.5,1.5))";
    const obs = s.eval("p = p | " + edit, {strict: true});
    return Number(obs.parts.p.volume.toFixed(9));
  },
  close: (s) => s.free(),
});
export default test<Action, undefined, {scene: typeof scene}>({
  id: "tangent-cut",
  hosts: {scene},
  maxSteps: 5,
  choices: () => [
    choice<Action>({op:"cut"}),
    choice<Action>({op:"slide", dx:0.000001}),
    choice<Action>({op:"slide", dx:0.125}),
  ],
  act(w,a) { w.hosts.scene.send(a); },
  reply(_w, _event, volume) { expect(volume, "tangent-cut-preserves-volume").toEqual(8); },
});
