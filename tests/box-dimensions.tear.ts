import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "pipe" | "compact"; width: number };
const box = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, width }) {
    const src = op === "pipe" ? `p = box(${width},1,1)` : `new p box ${width} 1 1`;
    try {
      return s.eval(src, { dialect: op, strict: true }).parts.p.watertight ? "solid" : "invalid";
    } catch (error) {
      const msg = String(error);
      return msg.includes("dimensions > 1e-9") && msg.includes("sx=") ? "below minimum" : msg;
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { box: typeof box }>({
  id: "box-dimensions",
  hosts: { box },
  maxSteps: 1,
  choices: () => (["pipe", "compact"] as const).flatMap(op =>
    [1e-12, 1e-9, 1].map(width => choice<Action>({ op, width }))),
  act(w, a) { w.hosts.box.send(a); },
  reply(_w, { action }, x) {
    expect(x, "box-dimensions-" + action.op).toEqual(action.width === 1 ? "solid" : "below minimum");
  },
});
