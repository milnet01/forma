import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const delimiters = { parens: ["(", ")"], list: ["[", "]"], call: ["abs(", ")"] };
type Action = { op: keyof typeof delimiters; depth: number };
const script = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, depth }) {
    const [open, close] = delimiters[op];
    try {
      s.eval("value = " + open.repeat(depth) + "1" + close.repeat(depth));
      return "accepted";
    } catch (err) {
      const message = String(err);
      return message.includes("nesting exceeds limit") && message.includes("128 parser levels")
        && message.includes("about 63 deep") ? "explained" : message;
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { script: typeof script }>({
  id: "nesting-limit",
  hosts: { script },
  maxSteps: 1,
  choices: () => (["parens", "list", "call"] as const).flatMap(op =>
    [63, 64].map(depth => choice<Action>({ op, depth }))),
  act(w, a) { w.hosts.script.send(a); },
  reply(_w, { action }, result) {
    expect(result, "nesting-depth-guidance").toEqual(action.depth === 63 ? "accepted" : "explained");
  },
});
