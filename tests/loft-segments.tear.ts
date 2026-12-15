import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "segs" | "segments"; count: number };
const rings = "[(0,[(0,0),(4,0),(4,4),(0,4)]),(5,[(0,0),(4,0),(2,4)])]";
const loft = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, count }) {
    s.eval(`p = loft(${rings}, segs=8)`, { strict: true });
    const control = Buffer.from(s.exportBytes("glb"));
    try {
      const result = s.eval(`p = loft(${rings}, ${op}=${count}, exact=false)`, { strict: true });
      const warned = result.warnings.some(w => w.includes(`segs=${count} clamped to 8`));
      if (warned !== (count < 8)) return "wrong warning";
      return result.parts.p.watertight && control.equals(s.exportBytes("glb")) ? "same" : "different";
    } catch (error) {
      return String(error);
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { loft: typeof loft }>({
  id: "loft-segments",
  hosts: { loft },
  maxSteps: 1,
  choices: () => (["segs", "segments"] as const).flatMap(op =>
    [0, 1, 7, 8].map(count => choice<Action>({ op, count }))),
  act(w, a) { w.hosts.loft.send(a); },
  reply(_w, _event, result) { expect(result, "loft-minimum-segments").toEqual("same"); },
});
