import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "union"; angle: number; y: number };
const scene = host<ScultaSession, Action, boolean>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval("base = box(2,2,2)");
    s.tx("checkpoint", "clean");
    return s;
  },
  act(s, { angle, y }) {
    s.tx("rollback", "clean");
    const tool = `box(1,1,1) | rot(0,0,${angle})`;
    const x = angle ? 1.499999 : 1.5;
    const obs = s.eval(`p = base | add(${tool}, at=(${x},${y},1.5))`, { strict: false });
    // The rightmost corner is outside the base and must survive an exact union.
    const theta = angle * Math.PI / 180;
    const expected = x + (Math.cos(theta) + Math.sin(theta)) / 2;
    const moved = Math.abs(obs.parts.p.bbox_max[0] - expected) > 1e-8;
    const warnings = obs.warnings.filter(w => w.includes("SCULTA_BOOLEAN_APPROXIMATE"));
    return warnings.length === Number(moved) && Boolean(obs.boolean_approximate) === moved;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "boolean-approximate",
  hosts: { scene },
  maxSteps: 3,
  choices: () => [
    choice<Action>({ op: "union", angle: 0, y: 1.5 }),
    choice<Action>({ op: "union", angle: 1e-7, y: 1 }),
    choice<Action>({ op: "union", angle: 1e-7, y: 1.5 }),
  ],
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, ok) { expect(ok, "report-shifted-tool").toEqual(true); },
});
