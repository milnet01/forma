import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "rotate" | "twist" | "taper" };

const scene = host<ScultaSession, Action, boolean | null>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval("base = box(4,2,0.5)");
    return s;
  },
  act(s, { op }) {
    if (op === "rotate") {
      s.eval("base = base | rotate(0,0,90)");
      return null;
    }
    const parameter = op === "twist" ? "angle=10" : "factor=0.3";
    const deform = (n: number) => `base | deform("${op}",axis=z,${parameter},subdivs=${n})`;
    const { coarse, fine } = s.eval(`coarse = ${deform(2)}\nfine = ${deform(4)}`, { strict: true }).parts;
    return coarse.tris < fine.tris;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "subdivisions",
  hosts: { scene },
  maxSteps: 3,
  choices: () => (["rotate", "twist", "taper"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, refined) {
    if (refined !== null) expect(refined, "more-slabs-refine-the-sides").toEqual(true);
  },
});
