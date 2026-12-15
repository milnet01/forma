import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";
import { editGlb } from "./glb-fixture";

const extensions = ["KHR_draco_mesh_compression", "EXT_meshopt_compression", "KHR_meshopt_compression"];
const operations = ["load", "load_scene", "import", "load_solid"] as const;
type Action = { op: typeof operations[number]; ext: string; required: boolean };

// Keep the box bytes fixed and vary only the declared decoder requirement.
function declareExtension(bytes: Uint8Array, { ext, required }: Action) {
  return editGlb(bytes, doc => {
    doc.extensionsUsed = [ext];
    if (required) doc.extensionsRequired = [ext];
  });
}

const importer = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, a) {
    s.eval("p = box(1,2,3)");
    s.insertAsset("box.glb", declareExtension(s.exportSceneBytes("glb"), a));
    s.eval('del("p")');
    try {
      const call = a.op + '("box.glb")';
      const src = a.op === "load_scene" ? call : "p = " + call;
      const p = s.eval(src, { strict: true }).parts.p;
      return p?.watertight && Math.abs(p.volume - 6) < 1e-6 ? "box" : "wrong geometry";
    } catch (error) {
      const msg = String(error);
      const command = a.ext === "KHR_meshopt_compression"
        ? "gltfpack -i in.glb -o out.glb -noq" : "gltf-transform copy";
      return msg.includes(a.ext) && msg.includes("uncompressed") && msg.includes(command)
        ? "needs decoder" : msg;
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { importer: typeof importer }>({
  id: "glb-compression",
  hosts: { importer },
  maxSteps: 1,
  choices: () => operations.flatMap(op =>
    extensions.flatMap(ext => [false, true].map(required => choice<Action>({ op, ext, required })))),
  act(w, a) { w.hosts.importer.send(a); },
  reply(_w, { action }, result) {
    expect(result, "glb-decoder-" + action.ext).toEqual(action.required ? "needs decoder" : "box");
  },
});
