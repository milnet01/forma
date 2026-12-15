import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "bare" | "quoted" | "assigned" | "selector"; axis: "x" | "y" | "z" };
const script = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, axis }) {
    const code = {
      bare: `p = box(${axis},1,1)`,
      quoted: `${axis} = 2\np = box("${axis}",1,1)`,
      assigned: `${axis} = 2\np = box(${axis},1,1)`,
      selector: `p = cyl(1,2,axis=${axis})`,
    }[op];
    try {
      return s.eval(code, { strict: true }).parts.p.watertight ? "solid" : "invalid";
    } catch (error) {
      const msg = String(error);
      if (msg.endsWith("box(): expected number")) return "string";
      return msg.includes("expected number") && msg.includes("axis name '" + axis + "'") ? "axis" : msg;
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { script: typeof script }>({
  id: "bare-axis",
  hosts: { script },
  maxSteps: 1,
  choices: () => (["bare", "quoted", "assigned", "selector"] as const).flatMap(op =>
    (["x", "y", "z"] as const).map(axis => choice<Action>({ op, axis }))),
  act(w, a) { w.hosts.script.send(a); },
  reply(_w, { action }, result) {
    const expected = { bare: "axis", quoted: "string", assigned: "solid", selector: "solid" };
    expect(result, "bare-axis-number").toEqual(expected[action.op]);
  },
});
