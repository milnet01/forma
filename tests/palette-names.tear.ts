import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const labels = { '"red"': "red", "1+2": "3", "-0": "0", "1.5": "1.5", '"青"': "青" };
type Action = { suffix: keyof typeof labels };

const scene = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { suffix }) {
    try {
      s.eval('def tile(n, c) = box(1,1,1) | mat("tile_" + n, color=c)\n' +
        'a = tile(' + suffix + ', (1,0,0))\nb = tile(4, (0,0,1)) | move(2,0,0)', { strict: true });
      const bytes = Buffer.from(s.exportSceneBytes("glb"));
      const doc = JSON.parse(bytes.toString("utf8", 20, 20 + bytes.readUInt32LE(12)));
      return ["a", "b"].map(name => {
        const node = doc.nodes.find((n: { name: string }) => n.name === name);
        return doc.materials[doc.meshes[node.mesh].primitives[0].material].name;
      }).join(",");
    } catch (e) { return String(e); }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "palette-names",
  hosts: { scene },
  maxSteps: 1,
  choices: () => (Object.keys(labels) as Action["suffix"][]).map(suffix => choice<Action>({ suffix })),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action }, result) {
    expect(result, "palette-material-names").toEqual("tile_" + labels[action.suffix] + ",tile_4");
  },
});
