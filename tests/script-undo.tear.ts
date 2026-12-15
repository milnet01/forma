import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "pipe" | "compact"; checkpoint: boolean };
const script = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, checkpoint }) {
    const pipe = op === "pipe";
    const box = (x: number) => pipe ? `p = box(${x},1,1)` : `new p box ${x} 1 1`;
    const save = pipe ? 'checkpoint("x")' : "ckpt x";
    const restore = pipe ? 'rollback("x")' : "rb x";
    const lines = checkpoint ? [box(1), save, box(2), restore] : [box(1), box(2), pipe ? "undo()" : "undo"];
    try {
      const p = s.eval(lines.join("\n"), { dialect: op }).parts.p;
      return p?.volume === 1 ? "restored" : "unexpected volume";
    } catch (error) {
      const msg = String(error);
      if (Object.keys(s.inspect().parts).length) return "partial edit";
      return msg.includes("nothing to undo") && msg.includes("eval") && msg.includes(save) && msg.includes(restore)
        ? "guided" : msg;
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { script: typeof script }>({
  id: "script-undo",
  hosts: { script },
  maxSteps: 1,
  choices: () => (["pipe", "compact"] as const).flatMap(op =>
    [true, false].map(checkpoint => choice<Action>({ op, checkpoint }))),
  act(w, a) { w.hosts.script.send(a); },
  reply(_w, { action }, result) {
    expect(result, "script-undo-" + action.op).toEqual(action.checkpoint ? "restored" : "guided");
  },
});
