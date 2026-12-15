import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "plate" | "square" | "round" };

const scene = host<ScultaSession, Action, boolean | null>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval("base = box(60,6,90)");
    return s;
  },
  act(s, { op }) {
    if (op !== "round") {
      s.eval(op === "plate" ? "base = box(60,6,90)" : "base = box(6,6,2)");
      return null;
    }
    const obs = s.eval("p = base | bevel(vertical,3,segs=4)", { strict: true });
    return obs.parts.p.watertight && !obs.warnings.some(w => w.includes("clamped"));
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "half-bevel",
  hosts: { scene },
  maxSteps: 4,
  choices: () => (["plate", "square", "round"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, fits) {
    if (fits !== null) expect(fits, "half-edge-radius-fits").toEqual(true);
  },
});
