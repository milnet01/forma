import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const cut = "plate | cut(box(1,1,4))";
const edits = {
  bare: cut,
  list: "[plate, box(1,1,1)]",
  assigned: "plate = " + cut,
  query: "section(plate, 0)\nplate",
};
type Action = { op: keyof typeof edits; strict: boolean };

const scene = host<ScultaSession, Action, boolean>({
  async open() {
    return (await loadSculta()).createSession();
  },
  act(s, { op, strict }) {
    s.eval("plate = box(4,4,2)");
    const before = Buffer.from(s.exportSceneBytes("glb"));
    const rejected = op === "bare" || op === "list";
    try {
      // An error must also roll back the preceding assignment in this edit.
      const obs = s.eval("extra = box(1,1,1,at=(5,0,0))\n" + edits[op], { strict });
      return !rejected && obs.parts.plate.volume === (op === "assigned" ? 30 : 32);
    } catch (error) {
      const hint = op === "bare" ? "plate = plate | cut" : "union([";
      return rejected && String(error).includes(hint) && before.equals(s.exportSceneBytes("glb"));
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "discarded-mesh",
  hosts: { scene },
  maxSteps: 1,
  choices: () => (Object.keys(edits) as Action["op"][]).flatMap(op =>
    [false, true].map(strict => choice<Action>({ op, strict }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, ok) { expect(ok, "keep-geometry-or-reject").toEqual(true); },
});
