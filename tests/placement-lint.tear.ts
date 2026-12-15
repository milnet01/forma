import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const pair = "box(1,1,1, at=[(0,0,0),(3,0,0)])";
const parts = {
  copies: "cyl(0.3,0.32, at=[(0,0,0),(3,0,0),(6,0,0)])",
  moved: pair + " | move(0,1,0)",
  loose: "box(1,1,1) | add(box(1,1,1, at=(3,0,0)))",
  extra: pair + " | add(box(1,1,1, at=(6,0,0)))",
  arrays: pair + " | add(" + pair + " | move(0,4,0))",
};
type Action = { op: keyof typeof parts };

const scene = host<ScultaSession, Action, boolean>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op }) {
    s.eval("p = " + parts[op], { strict: true });
    return s.lint().findings.some(f => f.part === "p" && f.code === "FLOATING_SHELL");
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "placement-lint",
  hosts: { scene },
  maxSteps: 1,
  choices: () => (Object.keys(parts) as Action["op"][]).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action: { op } }, warning) {
    expect(warning, "placement-lint").toEqual(op !== "copies" && op !== "moved");
  },
});
