import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "at" | "center" | "cut"; count: number };
const script = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, count }) {
    // A comprehension has its own limit, so pass literal coordinates here.
    const points = "[" + Array.from({ length: count }, (_, i) => `(${i},0,0)`).join(",") + "]";
    const code = op === "cut" ? `box(1,1,1) | cut(box(0.5,0.5,2),at=${points})`
      : `box(0.5,0.5,0.5,${op}=${points})`;
    try {
      s.eval("p = " + code);
      return "accepted over limit";
    } catch (err) {
      const msg = String(err);
      if (!msg.includes("count " + count + " exceeds limit (512)")) return msg;
      if (op === "cut") return msg.includes("inst(") ? "wrong Boolean advice" : "ok";
      if (!msg.includes("inst(shape, at=[...])")) return "missing instance hint";
      if (!msg.includes(op + "=[...] count")) return "wrong placement keyword";
    }
    s.eval(`inst(box(0.5,0.5,0.5),at=${points},name="tile")`, { strict: true });
    const glb = Buffer.from(s.exportSceneBytes("glb"));
    const doc = JSON.parse(glb.toString("utf8", 20, 20 + glb.readUInt32LE(12)));
    if (doc.meshes.length !== 1 || doc.nodes.length !== count) return "wrong instance count";
    const positions = new Set<number>();
    for (const node of doc.nodes) {
      if (node.mesh !== 0) return "unshared mesh";
      positions.add(node.translation?.[0] ?? 0);
    }
    for (let i = 0; i < count; i++) if (!positions.has(i)) return "missing placement";
    return "ok";
  },
  close: s => s.free(),
});

export default test<Action, undefined, { script: typeof script }>({
  id: "placement-limit",
  hosts: { script },
  maxSteps: 1,
  choices: () => (["at", "center", "cut"] as const).flatMap(op =>
    [513, 520].map(count => choice<Action>({ op, count }))),
  act(w, a) { w.hosts.script.send(a); },
  reply(_w, _event, result) { expect(result, "placement-instance-hint").toEqual("ok"); },
});
