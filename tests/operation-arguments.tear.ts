import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "bevel" | "remesh" | "decimate"; value: number };
const modifier = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, value }) {
    const args = op === "bevel" ? "all, " + value : String(value);
    try {
      const { parts: { p } } = s.eval(`p = box(1,1,1) | ${op}(${args})`, { strict: true });
      return p.watertight && p.volume > 0 ? "solid" : "invalid mesh";
    } catch (error) {
      const field = { bevel: "width", remesh: "voxel_size", decimate: "ratio" }[op];
      if (String(error).includes(op + ": " + field)) return "rejected";
      throw error;
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { modifier: typeof modifier }>({
  id: "operation-arguments",
  hosts: { modifier },
  maxSteps: 1,
  choices: () => [
    ...[-0.1, 0, 0.1].map(value => choice<Action>({ op: "bevel", value })),
    ...[-1, 0, 0.25].map(value => choice<Action>({ op: "remesh", value })),
    ...[-1, 0, 0.5, 1, 2].map(value => choice<Action>({ op: "decimate", value })),
  ],
  act(w, a) { w.hosts.modifier.send(a); },
  reply(_w, { action: { op, value } }, result) {
    const valid = op === "remesh" ? value >= 0 : value > 0 && (op !== "decimate" || value <= 1);
    expect(result, op + "-argument").toEqual(valid ? "solid" : "rejected");
  },
});
