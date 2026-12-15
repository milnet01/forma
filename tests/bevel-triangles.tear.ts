import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { edges: "all" | "vertical" | "top_rim"; segs: number };
const scene = host<ScultaSession, Action, number[]>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { edges, segs }) {
    const base = s.eval("p = box(2,2,2)").parts.p.tris;
    const part = s.eval(`p = p | bevel(${edges},0.05,segs=${segs})`, { strict: true }).parts.p;
    const stl = Buffer.from(s.exportBytes("stl"));
    return [base, part.tris, stl.readUInt32LE(80), (stl.length - 84) / 50];
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "bevel-triangles",
  hosts: { scene },
  maxSteps: 1,
  choices: () => (["all", "vertical", "top_rim"] as const).flatMap(edges =>
    Array.from({ length: 8 }, (_, i) => choice<Action>({ edges, segs: i + 1 }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action: { edges, segs: n } }, result) {
    const growth = { all: 24 * n + 8 * n * n, vertical: 16 * n, top_rim: 8 * n };
    const tris = 12 + growth[edges];
    expect(result, "bevel-triangle-budget").toEqual([12, tris, tris, tris]);
  },
});
