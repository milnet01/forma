import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "shell"; thickness: number } | { op: "solidify"; offset: number };
const cone = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, a) {
    const operation = a.op === "shell" ? `shell(${a.thickness})`
      : `solidify(0.28, offset=${a.offset}, open_top=true)`;
    try {
      const { parts } = s.eval("p = cone(0.16, 0.72, 1.90) | " + operation, { strict: true });
      return parts.p.watertight && parts.p.volume > 0 ? "solid" : "invalid";
    } catch (error) {
      const message = String(error);
      if (message.includes("inside out")) return "inverted";
      if (message.includes("self-intersecting shell")) return "intersection";
      throw error;
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { cone: typeof cone }>({
  id: "shell-wall",
  hosts: { cone },
  maxSteps: 1,
  choices: () => [
    ...[0.1, 0.25, 0.28, 0.30].map(thickness => choice<Action>({ op: "shell", thickness })),
    ...[-1, 0, 1].map(offset => choice<Action>({ op: "solidify", offset })),
  ],
  act(w, a) { w.hosts.cone.send(a); },
  reply(_w, { action: a }, result) {
    // Only the full inward offset crosses the axis at 0.28. Nearby thicknesses
    // already trigger the more specific intersection diagnostic.
    const inward = a.op === "shell" ? a.thickness : 0.28 * (1 - a.offset) / 2;
    const expected = inward === 0.28 ? "inverted" : inward >= 0.25 ? "intersection" : "solid";
    expect(result, a.op + "-wall").toEqual(expected);
  },
});
