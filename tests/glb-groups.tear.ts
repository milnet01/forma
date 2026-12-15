import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "nest" | "move" | "roundtrip" };

function paths(s: ScultaSession) {
  const glb = Buffer.from(s.exportSceneBytes("glb"));
  const doc = JSON.parse(glb.toString("utf8", 20, 20 + glb.readUInt32LE(12)));
  const result: string[] = [];
  function visit(i: number, prefix: string) {
    const node = doc.nodes[i];
    const path = prefix + node.name;
    if (node.mesh !== undefined) result.push(path);
    for (const child of node.children ?? []) visit(child, path + "/");
  }
  for (const i of doc.scenes[doc.scene ?? 0].nodes) visit(i, "");
  return result.sort();
}

const scene = host<ScultaSession, Action, { before: string[]; after: string[] } | null>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval('a = box(1,1,1) | group("house/floor")\nb = box(1,1,1) | move(0,0,2)');
    return s;
  },
  act(s, { op }) {
    if (op !== "roundtrip") {
      s.eval(op === "nest" ? 'group("house/roof", ["b"])' : 'b = b | move(1,0,0)');
      return null;
    }
    const before = paths(s);
    s.insertAsset("house.glb", s.exportSceneBytes("glb"));
    // Remove old group assignments so they cannot mask a failed import.
    s.eval('del("a")\ndel("b")\nload_scene("house.glb")');
    return { before, after: paths(s) };
  },
  close: (s) => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "glb-groups",
  hosts: { scene },
  maxSteps: 5,
  choices: () => (["nest", "move", "roundtrip"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, paths) {
    if (paths) expect(paths.after, "preserve-mesh-node-paths").toEqual(paths.before);
  },
});
