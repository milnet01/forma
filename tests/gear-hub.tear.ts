import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { teeth: number; angle: number; thin: boolean };
const scene = host<ScultaSession, Action, boolean>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { teeth, angle, thin }) {
    const dimensions = thin ? "module=0.81,h=0.27" : "module=0.55,h=0.5";
    const { gear_part, wheel } = s.eval(`gear_part = gear(${teeth},${dimensions},pa=${angle}) | subsurf(1)
wheel = gear_part | cut(box(0.5,0.5,2))`, { strict: true }).parts;
    return wheel.watertight && wheel.consistent_winding && wheel.boundary_edges === 0
      && wheel.non_manifold_edges === 0 && wheel.components === 1 && wheel.genus === 1
      && wheel.volume > 0 && wheel.volume < gear_part.volume;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "gear-hub",
  hosts: { scene },
  maxSteps: 1,
  choices: () => [12, 16, 20, 21, 24, 30].flatMap(teeth =>
    [14.5, 20, 25].flatMap(angle =>
      [true, false].map(thin => choice<Action>({ teeth, angle, thin })))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, ok) { expect(ok, "closed-subdivided-hub").toEqual(true); },
});
