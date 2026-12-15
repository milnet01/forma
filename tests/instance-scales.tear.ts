import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "numbers" | "explicit" | "shared" | "equal"; n: number };

const scene = host<ScultaSession, Action, boolean>({
  async open() {
    return (await loadSculta()).createSession();
  },
  act(s, { op, n }) {
    const scale = {
      numbers: `[0.5+0.2*k for k in range(${n})]`,
      explicit: `[(0.5+0.2*k,0.5+0.2*k,0.5+0.2*k) for k in range(${n})]`,
      shared: "[(1,2,3)]",
      equal: "(2,2,2)",
    }[op];
    const ambiguous = op === "numbers" && n === 3;
    try {
      s.eval(`_p = box(1,1,1)
inst(_p, at=[(2*k,0,0) for k in range(${n})], scale=${scale}, name="peg")`, { strict: true });
    } catch (error) {
      return ambiguous && /ambiguous/.test(String(error));
    }
    if (ambiguous) return false;
    const glb = Buffer.from(s.exportSceneBytes("glb"));
    const doc = JSON.parse(glb.toString("utf8", 20, 20 + glb.readUInt32LE(12)));
    // GLB is Y-up, so the shared vector swaps the last two components.
    const nodes = new Map<string, number[]>(doc.nodes.map(
      (node: { name: string; scale: number[] }) => [node.name, node.scale],
    ));
    if (doc.nodes.length !== n || nodes.size !== n) return false;
    for (let i = 0; i < n; i++) {
      const size = op === "equal" ? 2 : 0.5 + 0.2 * i;
      const expected = op === "shared" ? [1, 3, 2] : [size, size, size];
      const actual = nodes.get(`peg_${i}`);
      if (!actual || !expected.every((x, j) => Math.abs(x - actual[j]) < 1e-5)) return false;
    }
    return true;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "instance-scales",
  hosts: { scene },
  maxSteps: 1,
  choices: () => [3, 2, 4].flatMap(n =>
    (["numbers", "explicit", "shared", "equal"] as const).map(op => choice<Action>({ op, n }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, ok) { expect(ok, "unambiguous-instance-scales").toEqual(true); },
});
