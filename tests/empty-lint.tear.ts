import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const scripts = {
  fresh: "",
  scalar: "w = 5",
  helper: "_p = box(1,1,1)",
  removed: 'p = box(1,1,1)\ndel("p")',
  part: "p = box(1,1,1)",
  instance: "_p = box(1,1,1)\ninst(_p, at=(0,0,0))",
};
type Action = { op: keyof typeof scripts };

const scene = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op }) {
    if (scripts[op]) s.eval(scripts[op]);
    const report = s.lint();
    if (report.clean) return "clean";
    return report.findings.map(f => f.code).join(",");
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "empty-lint",
  hosts: { scene },
  maxSteps: 1,
  choices: () => (Object.keys(scripts) as Action["op"][]).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action: { op } }, result) {
    expect(result, "empty-lint").toEqual(op === "part" || op === "instance" ? "clean" : "EMPTY_SCENE");
  },
});
