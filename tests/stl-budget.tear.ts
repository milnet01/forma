import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "triangle" | "over-budget" | "mismatch" };
const reader = host<ScultaSession, Action, boolean>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op }) {
    const count = op === "over-budget" ? 200_001 : 1;
    const bytes = Buffer.alloc(84 + count * 50);
    // On wasm32 the mismatched count would wrap to a one-triangle length in usize.
    bytes.writeUInt32LE(op === "mismatch" ? 0x8000_0001 : count, 80);
    // Repeat a unit right triangle, including its +Z normal.
    for (let i = 84; i < bytes.length; i += 50) {
      bytes.writeFloatLE(1, i + 8);
      bytes.writeFloatLE(1, i + 24);
      bytes.writeFloatLE(1, i + 40);
    }
    s.insertAsset("part.stl", bytes);
    try {
      const p = s.eval('p = load("part.stl")', { strict: false }).parts.p;
      return op === "triangle" && p.tris === 1;
    } catch (error) {
      if (op === "mismatch") return /STL/.test(String(error)) && !/face budget/.test(String(error));
      return op === "over-budget" && /face budget.*200000.*200001/.test(String(error));
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { reader: typeof reader }>({
  id: "stl-budget",
  hosts: { reader },
  maxSteps: 1,
  choices: () => (["triangle", "over-budget", "mismatch"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.reader.send(a); },
  reply(_w, _event, ok) { expect(ok, "binary-stl-budget").toEqual(true); },
});
