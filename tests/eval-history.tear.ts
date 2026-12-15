import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const ops = ["undo-edit", "section-undo", "inspect-note", "plain-undo"] as const;
type Action = { op: typeof ops[number] };

const scene = host<ScultaSession, Action, boolean>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval("a = box(2,2,2)");
    return s;
  },
  act(s, { op }) {
    if (op === "undo-edit") {
      s.eval("undo()\nc = box(1,1,5)");
    } else if (op !== "plain-undo") {
      const result = s.eval("section(a,0)");
      if (op === "inspect-note") {
        return result.text.includes("query: section") && !s.inspect().text.includes("query:");
      }
    }
    try {
      s.tx("undo");
    } catch (error) {
      if (String(error).includes("nothing to undo")) return false;
      throw error;
    }
    const { parts } = s.inspect();
    return op === "undo-edit" ? parts.a?.volume === 8 && !parts.c : !parts.a;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "eval-history",
  hosts: { scene },
  maxSteps: 1,
  choices: () => ops.map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action }, ok) { expect(ok, "history-" + action.op).toEqual(true); },
});
