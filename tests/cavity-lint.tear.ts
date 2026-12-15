import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "seal" | "detach" | "move" };

const scene = host<ScultaSession, Action, boolean | null>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval("base = box(4,4,4)");
    return s;
  },
  act(s, { op }) {
    if (op === "move") {
      s.eval("base = base | move(0.1,0,0)");
      return null;
    }
    const edit = op === "seal" ? "cut(box(1,1,1))" : "add(box(1,1,1,at=(6,0,0)))";
    s.eval(`p = base | ${edit}`, { strict: true });
    return s.lint().findings.some(f => f.part === "p" && f.code === "FLOATING_SHELL");
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "cavity-lint",
  hosts: { scene },
  maxSteps: 4,
  choices: () => (["seal", "detach", "move"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action }, floating) {
    if (action.op !== "move") expect(floating, "warn-only-for-detached-body").toEqual(action.op === "detach");
  },
});
