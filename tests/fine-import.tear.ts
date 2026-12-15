import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "obj" | "stl" | "rotate" };

const scene = host<ScultaSession, Action, boolean | null>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval("plate = box(1,1,0.000004)", { strict: true });
    return s;
  },
  act(s, { op }) {
    if (op === "rotate") {
      s.eval("plate = plate | rot(90,0,0)", { strict: true });
      return null;
    }
    const path = "plate." + op;
    s.insertAsset(path, s.exportBytes(op, { part: "plate" }));
    const { plate, copy } = s.eval(`copy = load("${path}")`, { strict: true }).parts;
    return copy.watertight && copy.verts === plate.verts
      && Math.abs(copy.volume / plate.volume - 1) < 1e-6;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "fine-import",
  hosts: { scene },
  maxSteps: 4,
  choices: () => (["obj", "stl", "rotate"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, ok) {
    if (ok !== null) expect(ok, "thin-plate-round-trip").toEqual(true);
  },
});
