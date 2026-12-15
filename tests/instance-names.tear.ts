import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "part" | "instances" | "padded" };

function names(s: ScultaSession): string[] {
  const glb = Buffer.from(s.exportSceneBytes("glb"));
  const doc = JSON.parse(glb.toString("utf8", 20, 20 + glb.readUInt32LE(12)));
  return doc.nodes.map((node: { name: string }) => node.name).sort();
}

const scene = host<ScultaSession, Action, boolean>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval('base = box(2,2,1)');
    return s;
  },
  act(s, { op }) {
    const before = Buffer.from(s.exportSceneBytes("glb"));
    try {
      s.eval({
        part: "peg_0 = box(1,1,1) | move(8,0,0)",
        instances: '_pin = cyl(0.25,1)\ninst(_pin, at=[(0,0,2),(2,0,2)], name="peg")',
        padded: "peg_00 = box(1,1,1) | move(10,0,0)",
      }[op]);
    } catch (error) {
      // A rejected collision must leave the exported scene unchanged.
      if (op === "padded" || !String(error).includes("peg_0")) throw error;
      return before.equals(s.exportSceneBytes("glb"));
    }
    const after = names(s);
    return new Set(after).size === after.length;
  },
  close: (s) => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "instance-names",
  hosts: { scene },
  maxSteps: 5,
  choices: () => (["part", "instances", "padded"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, valid) {
    expect(valid, "unique-nodes-or-rollback").toEqual(true);
  },
});
