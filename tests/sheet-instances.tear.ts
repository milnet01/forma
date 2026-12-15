import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { copies: number; rise: number };
const scene = host<ScultaSession, Action, boolean>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { copies, rise }) {
    s.eval(`_tile = sheet([[(0,0,0),(1,0,0)],[(0,1,0),(1,1,${rise})]], t=0.05)
  | vcolor(color=(0.2,0.5,0.8)) | tangents()
inst(_tile, at=[(2*i,0,0) for i in range(${copies})], group="roof/panels", name="panel")`, { strict: true });
    const b = Buffer.from(s.exportSceneBytes("glb"));
    const doc = JSON.parse(b.toString("utf8", 20, 20 + b.readUInt32LE(12)));
    const roof = doc.nodes[doc.scenes[doc.scene ?? 0].nodes[0]];
    const panels = doc.nodes[roof.children[0]];
    const attrs = doc.meshes[0].primitives[0].attributes;
    return roof.name === "roof" && panels.name === "panels" && doc.meshes.length === 1
      && panels.children.length === copies && "COLOR_0" in attrs && "TANGENT" in attrs
      && panels.children.every((i: number) => doc.nodes[i].mesh === 0);
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "sheet-instances",
  hosts: { scene },
  maxSteps: 1,
  choices: () => [2, 3, 5].flatMap(copies =>
    [0, 0.2].map(rise => choice<Action>({ copies, rise }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, result) { expect(result, "share-painted-sheet").toEqual(true); },
});
