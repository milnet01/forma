import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "save" | "edit" | "restore" };
const scene = host<ScultaSession, Action, string>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.tx("checkpoint", "empty");
    return s;
  },
  act(s, { op }) {
    if (op === "edit") s.eval("p = box(1,2,3)");
    if (op === "restore") s.tx("rollback", "empty");
    const { rev, parts } = s.syncStatus();
    const message = s.tx("checkpoint", "test");
    if (s.syncStatus().rev !== rev) return "checkpoint changed revision";
    return message === `OK checkpoint 'test' saved (parts=${parts}, rev=r${rev})` ? "ok" : message;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "checkpoint-revision",
  hosts: { scene },
  maxSteps: 5,
  choices: () => (["save", "edit", "restore"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, result) { expect(result, "checkpoint-reports-revision").toEqual("ok"); },
});
