import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "slide"; dx: number } | { op: "union" };
const scene = host<ScultaSession, Action, number | null>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval("a = box(2,2,2)\nb = box(2,2,2) | move(2,0,0)");
    return s;
  },
  act(s, a) {
    if (a.op === "slide") {
      s.eval(`b = b | move(${a.dx},0,0)`);
      return null;
    }
    // The cross-section is 2 by 2. Read the current spacing from the
    // operands instead of keeping a second copy of the position.
    const { a: left, b: right, joined } = s.eval("joined = a | add(b)").parts;
    const spacing = right.bbox_min[0] - left.bbox_min[0];
    const expected = 8 + 4 * Math.min(spacing, 2);
    return Math.abs(joined.volume - expected);
  },
  close: (s) => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "near-contact-union",
  hosts: { scene },
  maxSteps: 6,
  choices: () => [
    choice<Action>({ op: "slide", dx: -0.000001 }),
    choice<Action>({ op: "slide", dx: 0.000001 }),
    choice<Action>({ op: "union" }),
  ],
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, error) {
    if (error !== null) expect(error < 1e-10, "preserve-thin-overlap").toEqual(true);
  },
});
