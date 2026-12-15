import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "top_rim" | "bottom_rim" | "move" };

const scene = host<ScultaSession, Action, number[] | null>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval("base = box(60,40,6)");
    return s;
  },
  act(s, { op }) {
    if (op === "move") {
      s.eval("base = base | move(3,1,2)");
      return null;
    }
    s.eval(`p = base | bevel(width=1.5, edges="${op}", segs=1)`, { strict: true });
    const { planes, cylinders } = s.features("p").features;
    return [planes.length, cylinders.length];
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "rim-features",
  hosts: { scene },
  maxSteps: 4,
  choices: () => (["top_rim", "bottom_rim", "move"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, counts) {
    // Six box planes and four flat chamfers.
    if (counts) expect(counts, "chamfers-are-planes").toEqual([10, 0]);
  },
});
