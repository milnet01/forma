import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "overlap" | "union" | "apart"; strict: boolean };
const script = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, strict }) {
    const step = op === "apart" ? 2 : 0.5;
    const code = `p = box(1,1,1) | array(3,step=(${step},0,0),union=${op === "union"})`;
    let message: string;
    try {
      const result = s.eval(code, { strict });
      if (op !== "overlap") {
        const expected = op === "union" ? 2 : 3;
        return result.parts.p.watertight && result.parts.p.volume === expected &&
          !result.warnings.some(w => w.includes("union=true")) ? "ok" : "wrong control";
      }
      if (strict) return "strict accepted overlap";
      message = result.warnings.join(" ");
    } catch (err) {
      if (!strict || op !== "overlap") throw err;
      if (s.inspect().parts.p) return "partial edit";
      message = String(err);
    }
    return ["separate parts", "union=true", "mirror", "array", "radial"].every(term => message.includes(term))
      ? "ok" : message;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { script: typeof script }>({
  id: "overlap-hint",
  hosts: { script },
  maxSteps: 1,
  choices: () => (["overlap", "union", "apart"] as const).flatMap(op =>
    [true, false].map(strict => choice<Action>({ op, strict }))),
  act(w, a) { w.hosts.script.send(a); },
  reply(_w, _event, result) { expect(result, "overlap-recovery").toEqual("ok"); },
});
