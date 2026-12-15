import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";
import { editGlb } from "./glb-fixture.ts";

type Action = { frames: boolean; pivot: boolean };
const half = Math.SQRT1_2;
const scene = host<ScultaSession, Action, number[] | string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { frames, pivot }) {
    s.eval('a = box(2,4,6) | group("rig")');
    s.insertAsset("rig.glb", editGlb(s.exportSceneBytes("glb"), doc => {
      const rig = doc.nodes[doc.scenes[0].nodes[0]];
      rig.rotation = [0, 0, half, half];
      rig.translation = [4, 5, 0];
    }));
    try {
      s.eval('del("a")\nload_scene("rig.glb"' + (frames ? ', frames=true' : '') +
        ')\na = a | move(1,0,0)' + (pivot ? '\ngroup("rig","a",pivot=(1,2,3))' : ''), { strict: true });
      const bytes = Buffer.from(s.exportSceneBytes("glb"));
      const doc = JSON.parse(bytes.toString("utf8", 20, 20 + bytes.readUInt32LE(12)));
      const rig = doc.nodes[doc.scenes[0].nodes[0]];
      s.insertAsset("edited.glb", bytes);
      const a = s.eval('del("a")\nload_scene("edited.glb")', { strict: true }).parts.a;
      // q and -q encode the same rotation. Check the rotated X direction.
      const [, , z, w] = rig.rotation ?? [0, 0, 0, 1];
      return [...(rig.translation ?? [0, 0, 0]), 2*z*w, ...a.bbox_min, ...a.bbox_max]
        .map(v => Number(v.toFixed(5)));
    } catch (e) { return String(e); }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "group-frames",
  hosts: { scene },
  maxSteps: 1,
  choices: () => [true, false].flatMap(frames =>
    [true, false].map(pivot => choice<Action>({ frames, pivot }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action: { frames, pivot } }, result) {
    const origin = pivot ? [1, 3, -2] : frames ? [4, 5, 0] : [0, 0, 0];
    expect(result, "preserve-rigid-group-axes").toEqual([...origin, frames ? 1 : 0, 2, -2, 4, 8, 2, 6]);
  },
});
