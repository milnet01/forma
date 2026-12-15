import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "pipe" | "shell" } | { op: "simplify"; ratio: number };
const paint = "vcolor(low=(1,0,0),high=(0,0,1))";
const shell = "sphere(1,segs=12) | cut(sphere(0.98,segs=12))";
const scene = host<ScultaSession, Action, string | null>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval(`base = ${shell} | ${paint}`, { strict: true });
    return s;
  },
  act(s, a) {
    if (a.op !== "simplify") {
      const shape = a.op === "pipe" ? "pipe(1,0.99,1,segs=24)" : shell;
      s.eval(`base = ${shape} | ${paint}`, { strict: true });
      return null;
    }
    try {
      const { base, result } = s.eval(`result = base | decimate(${a.ratio})`, { strict: true }).parts;
      if (!result.watertight || result.components !== base.components) return "changed shells";
      if (result.tris >= base.tris) return "no simplification";
      const glb = Buffer.from(s.exportBytes("glb"));
      const doc = JSON.parse(glb.toString("utf8", 20, 20 + glb.readUInt32LE(12)));
      return doc.meshes[0].primitives[0].attributes.COLOR_0 === undefined ? "lost paint" : null;
    } catch (error) {
      return String(error);
    }
  },
  close: (s) => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "decimate-thin-walls",
  hosts: { scene },
  maxSteps: 4,
  choices: () => [
    choice<Action>({ op: "pipe" }),
    choice<Action>({ op: "shell" }),
    choice<Action>({ op: "simplify", ratio: 0.5 }),
    choice<Action>({ op: "simplify", ratio: 0.25 }),
  ],
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, problem) {
    expect(problem, "simplify-preserves-painted-shells").toEqual(null);
  },
});
