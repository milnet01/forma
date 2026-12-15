import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "x" | "y" | "z"; nested: boolean };
const point = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, nested }) {
    const coords = ["x", "y", "z"].map(axis => axis === op ? '"bad"' : "0");
    const tuple = "(" + coords.join(",") + ")";
    const at = nested ? "[(2,0,0)," + tuple + ",(4,0,0)]" : tuple;
    try {
      s.eval("p = box(1,1,1, at=" + at + ")");
      return "accepted";
    } catch (error) {
      return String(error).replace(/^Error: /, "");
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { point: typeof point }>({
  id: "point-coordinate",
  hosts: { point },
  maxSteps: 1,
  choices: () => (["x", "y", "z"] as const).flatMap(op =>
    [false, true].map(nested => choice<Action>({ op, nested }))),
  act(w, a) { w.hosts.point.send(a); },
  reply(_w, _event, x) { expect(x, "point-coordinate-type").toEqual("line 1: box(): expected number"); },
});
