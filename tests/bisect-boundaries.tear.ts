import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

// Cube from -1 to 1 with the last face (the lid) omitted.
const cube = `v -1 -1 -1
v 1 -1 -1
v 1 1 -1
v -1 1 -1
v -1 -1 1
v 1 -1 1
v 1 1 1
v -1 1 1
f 1 4 3 2
f 1 2 6 5
f 2 3 7 6
f 3 4 8 7
f 4 1 5 8
`;
type Action = { op: "vertical" | "horizontal"; open: boolean; upper: boolean };

const scene = host<ScultaSession, Action, boolean>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, open, upper }) {
    s.insertAsset("cube.obj", Buffer.from(open ? cube : cube + "f 5 6 7 8\n"));
    const normal = op === "vertical" ? "(1,0,0)" : "(0,0,1)";
    const { p, q } = s.eval(`p = load("cube.obj")
q = p | bisect(normal=${normal}, clear_inner=${upper})`, { strict: !open }).parts;
    if (p.watertight === open || !q.consistent_winding || q.non_manifold_edges !== 0) return false;
    if (open && (op === "vertical" || upper)) {
      // Half the vertical walls, plus half the bottom only on vertical cuts.
      const area = op === "vertical" ? 10 : 8;
      return !q.watertight && q.boundary_edges > 0 && Math.abs(q.surface_area - area) < 1e-8;
    }
    return q.watertight && q.boundary_edges === 0 && Math.abs(q.volume - 4) < 1e-8;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "bisect-boundaries",
  hosts: { scene },
  maxSteps: 1,
  choices: () => (["vertical", "horizontal"] as const).flatMap(op =>
    [true, false].flatMap(open => [false, true].map(upper => choice<Action>({ op, open, upper })))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, ok) { expect(ok, "preserve-open-boundaries").toEqual(true); },
});
