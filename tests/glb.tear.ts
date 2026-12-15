import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action =
  | { op: "move" | "pivot" }
  | { op: "unit"; unit: "mm" | "um" }
  | { op: "roundtrip"; before: number[] };

function bounds(session: ScultaSession) {
  const p = session.inspect().parts.p;
  // GLB stores float32 positions. Compare in model units at four decimal places.
  return [...p.bbox_min, ...p.bbox_max].map(x => Number(x.toFixed(4)));
}

const scene = host<ScultaSession, Action, number[] | null, number[]>({
  async open() {
    const session = (await loadSculta()).createSession();
    session.eval("p = box(1,2,3)");
    return session;
  },
  act(session, a) {
    if (a.op === "roundtrip") {
      session.insertAsset("p.glb", session.exportSceneBytes("glb"));
      session.eval('p = load("p.glb")');
      return bounds(session);
    }
    if (a.op === "unit") session.setUnit(a.unit);
    else if (a.op === "pivot") session.eval('pivot("base")');
    else session.eval("p = p | move(3,2,1)");
    return null;
  },
  observe: bounds,
  close: (session) => session.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "glb-world-bounds",
  hosts: { scene },
  maxSteps: 10,
  choices: ({ snapshots }) => [
    choice<Action>({ op: "move" }),
    choice<Action>({ op: "pivot" }),
    choice<Action>({ op: "unit", unit: "mm" }),
    choice<Action>({ op: "unit", unit: "um" }),
    choice<Action>({ op: "roundtrip", before: snapshots.scene }, 2),
  ],
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action }, after) {
    if (action.op === "roundtrip") {
      expect(after, "preserve-world-bounds").toEqual(action.before);
    }
  },
});
