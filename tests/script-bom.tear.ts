import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "pipe" | "compact"; bom: boolean };
const script = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, bom }) {
    const box = op === "pipe" ? "p = box(1,2,3)" : "new p box 1 2 3";
    try {
      const p = s.eval((bom ? "\uFEFF" : "") + box, { dialect: op, strict: true }).parts.p;
      return p.watertight && Math.abs(p.volume - 6) < 1e-8 ? "box" : "wrong geometry";
    } catch (error) {
      return String(error);
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { script: typeof script }>({
  id: "script-bom",
  hosts: { script },
  maxSteps: 1,
  choices: () => (["pipe", "compact"] as const).flatMap(op =>
    [true, false].map(bom => choice<Action>({ op, bom }))),
  act(w, a) { w.hosts.script.send(a); },
  reply(_w, { action }, x) { expect(x, "script-bom-" + action.op).toEqual("box"); },
});
