import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const origins = {
  '"base"': [4, 5, -5],
  '"center"': [4, 6, -5],
  '(1,2,3)': [1, 3, -2],
  '"origin"': [0, 0, 0],
};
type Action = { pivot: keyof typeof origins; pipe: boolean };

const scene = host<ScultaSession, Action, number[] | string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { pivot, pipe }) {
    try {
      const group = pipe ? ' | group("rig", pivot=' : '\ngroup("rig", ["a"], pivot=';
      s.eval('a = box(2,2,2) | move(4,5,6)' + group + pivot + ')', { strict: true });
      const bytes = Buffer.from(s.exportSceneBytes("glb"));
      const doc = JSON.parse(bytes.toString("utf8", 20, 20 + bytes.readUInt32LE(12)));
      const rig = doc.nodes.find((n: { name: string }) => n.name === "rig");
      s.insertAsset("rig.glb", bytes);
      const a = s.eval('del("a")\nload_scene("rig.glb")', { strict: true }).parts.a;
      return [...(rig.translation ?? [0, 0, 0]), ...a.bbox_min, ...a.bbox_max];
    } catch (e) { return String(e); }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "group-pivots",
  hosts: { scene },
  maxSteps: 1,
  choices: () => (Object.keys(origins) as Action["pivot"][]).flatMap(pivot =>
    [true, false].map(pipe => choice<Action>({ pivot, pipe }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action }, result) {
    expect(result, "group-origin-and-world-bounds").toEqual([...origins[action.pivot], 3, 4, 5, 5, 6, 7]);
  },
});
