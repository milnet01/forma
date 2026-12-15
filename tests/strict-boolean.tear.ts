import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const shifted = "p = base | add(box(1,1,1) | rot(0,0,0.0000001), at=(1.499999,1,1.5))";
const exact = "q = base | add(box(2,2,2), at=(1,0,0))";
type Action = { op: "reject" | "undo" | "rollback" };

const scene = host<ScultaSession, Action, boolean>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval("base = box(2,2,2)");
    return s;
  },
  act(s, { op }) {
    const before = Buffer.from(s.exportSceneBytes("glb"));
    if (op !== "reject") {
      if (op === "rollback") s.tx("checkpoint", "clean");
      if (!s.eval(shifted, { strict: false }).boolean_approximate) return false;
    }
    try {
      s.eval(op === "reject" ? "tmp = box(1,1,1)\n" + shifted : exact, { strict: true });
      return false;
    } catch (err) {
      if (!String(err).includes("SCULTA_BOOLEAN_APPROXIMATE")) return false;
    }
    if (op === "undo") s.tx("undo");
    if (op === "rollback") s.tx("rollback", "clean");
    if (s.inspect().boolean_approximate || !before.equals(s.exportSceneBytes("glb"))) return false;
    return s.eval(exact, { strict: true }).parts.q.volume === 12;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "strict-boolean",
  hosts: { scene },
  maxSteps: 1,
  choices: () => (["reject", "undo", "rollback"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, ok) { expect(ok, "reject-shift-and-restore").toEqual(true); },
});
