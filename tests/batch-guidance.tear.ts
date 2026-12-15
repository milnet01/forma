import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "range" | "cut" | "add"; tools: number };
const script = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, tools }) {
    const count = Math.floor(512 / tools) + 1;
    const points = Array.from({ length: count }, (_, i) => `(${i},0,0)`);
    const cutters = Array(tools).fill("box(0.5,0.5,2)");
    const code = op === "range" ? "xs = [i for i in range(513)]"
      : `p = box(1,1,1) | ${op}([${cutters}],at=[${points}])`;
    try {
      s.eval(code);
      return "accepted";
    } catch (error) {
      return String(error);
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { script: typeof script }>({
  id: "batch-guidance",
  hosts: { script },
  maxSteps: 1,
  choices: () => [choice<Action>({ op: "range", tools: 1 }),
    ...(["cut", "add"] as const).flatMap(op => [1, 2, 3].map(tools => choice<Action>({ op, tools })))],
  act(w, a) { w.hosts.script.send(a); },
  reply(_w, { action: { op, tools } }, msg) {
    const unit = op === "range" ? "ranges" : "batches";
    const limit = Math.floor(512 / tools);
    expect(msg.includes("exceeds limit (512)") &&
      msg.includes(`Split into ${unit} of ${limit} or fewer`), "split-size").toEqual(true);
  },
});
