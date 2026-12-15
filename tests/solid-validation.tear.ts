import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "torus" | "extrude"; dialect: "pipe" | "compact"; strict: boolean };

const scene = host<ScultaSession, Action, boolean>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval("p = box(1,1,1)");
    return s;
  },
  act(s, { op, dialect, strict }) {
    const code = op === "torus"
      ? { pipe: "p = torus(1,1)", compact: "new p tor 1 1" }
      : { pipe: "p = p | extrude(top,0)", compact: "ext p top -0" };
    try {
      s.eval(code[dialect], { dialect, strict });
      return false;
    } catch (err) {
      const p = s.inspect().parts.p;
      const expected = op === "torus" ? /minor radius/ : /non-zero/;
      return expected.test(String(err)) && p.faces === 6 && p.verts === 8 && p.volume === 1;
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "solid-validation",
  hosts: { scene },
  maxSteps: 3,
  choices: () => (["torus", "extrude"] as const).flatMap(op =>
    (["pipe", "compact"] as const).flatMap(dialect =>
      [true, false].map(strict => choice<Action>({ op, dialect, strict })))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action }, ok) { expect(ok, action.op).toEqual(true); },
});
