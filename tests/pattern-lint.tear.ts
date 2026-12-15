import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { radial: boolean; source: "single" | "pair" | "nested" | "stray"; union: boolean };
const sources = {
  single: "box(1,1,1)",
  pair: "box(1,1,1,at=[(0,0,0),(0,0,2)])",
  nested: "box(1,1,1) | array(3,(0,0,2),union=false)",
  stray: "box(1,1,1) | add(box(1,1,1,at=(0,0,2)))",
};
const scene = host<ScultaSession, Action, boolean>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { radial, source, union }) {
    const op = radial ? "radial(4,r=4" : "array(4,(3,0,0)";
    s.eval(`p = ${sources[source]} | ${op},union=${union})`, { strict: true });
    return s.lint().findings.some(f => f.part === "p" && f.code === "FLOATING_SHELL");
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "pattern-lint",
  hosts: { scene },
  maxSteps: 1,
  choices: () => [false, true].flatMap(radial =>
    (Object.keys(sources) as Action["source"][]).flatMap(source =>
      [false, true].map(union => choice<Action>({ radial, source, union })))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action: { source, union } }, warning) {
    expect(warning, "pattern-copy-count").toEqual(union || source === "stray");
  },
});
