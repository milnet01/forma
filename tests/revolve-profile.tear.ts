import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "ring"; closed: boolean; clockwise: boolean; z: number }
  | { op: "cylinder" | "cup" | "axis" | "steps" };

const controls = {
  cylinder: "[(4,0),(4,1)]",
  cup: "[(0.6,0),(0.6,1.4),(0.48,1.4),(0.48,0.14)]",
  axis: "[(0,0),(1,0),(1,2)]",
  steps: "[(30,0),(30,5),(14,5),(14,35),(30,35),(30,40)]",
};
const lathe = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, a) {
    if (a.op !== "ring") {
      const result = s.eval(`p = revolve(${controls[a.op]})`, { strict: true });
      return result.warnings.length === 0 && result.parts.p.watertight ? "ok" : "unexpected warning or invalid solid";
    }
    const points = [[5, a.z], [10, a.z], [10, a.z + 5], [5, a.z + 5]];
    if (a.clockwise) points.reverse();
    if (a.closed) points.push(points[0]);
    const profile = points.map(p => "(" + p.join(", ") + ")").join(", ");
    const { parts: { p }, warnings } = s.eval(`p = revolve([${profile}], segs=128)`, { strict: true });
    const area = 64 * Math.sin(Math.PI / 64) * (a.closed ? 75 : 100);
    if (!p.watertight || p.genus !== Number(a.closed) || Math.abs(p.volume - area * 5) > 1e-4) {
      return "unexpected geometry";
    }
    if (a.closed) return warnings.length === 0 ? "ok" : "warned on closed profile";
    const first = "(" + points[0].join(", ") + ")";
    return warnings.length === 1 && warnings[0].includes(first) && warnings[0].includes("axis")
      ? "ok" : "missing ring guidance";
  },
  close: s => s.free(),
});

export default test<Action, undefined, { lathe: typeof lathe }>({
  id: "revolve-profile",
  hosts: { lathe },
  maxSteps: 1,
  choices: () => [
    ...[0, 10000000].flatMap(z => [false, true].flatMap(clockwise =>
      [false, true].map(closed => choice<Action>({ op: "ring", z, clockwise, closed })))),
    ...(["cylinder", "cup", "axis", "steps"] as const).map(op => choice<Action>({ op })),
  ],
  act(w, a) { w.hosts.lathe.send(a); },
  reply(_w, { action }, result) { expect(result, "revolve-" + action.op).toEqual("ok"); },
});
