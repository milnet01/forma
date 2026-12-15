// Build with cargo build --locked -p sculta-print before running this model.
import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const cli = fileURLToPath(new URL("../../target/debug/sculta-print", import.meta.url));
const formats = { byte: 5121, short: 5123, float: 5126 };
type Action = { op: keyof typeof formats };

// The same 40 × 30 × 6 mm box, with each vertex aligned to four bytes.
function box(op: Action["op"]) {
  const bytes = op === "byte" ? 1 : op === "short" ? 2 : 4;
  const stride = Math.ceil(3 * bytes / 4) * 4;
  const positions = Buffer.alloc(8 * stride);
  for (let i = 0; i < 8; i++) {
    for (let axis = 0; axis < 3; axis++) {
      const value = (i >> (2 - axis)) & 1;
      const offset = i * stride + axis * bytes;
      if (bytes === 4) positions.writeFloatLE(value, offset);
      else positions.writeUIntLE(value, offset, bytes);
    }
  }
  const indices = Buffer.from([
    0,2,1, 1,2,3, 4,5,6, 5,7,6, 0,1,4, 1,5,4,
    2,6,3, 3,6,7, 0,4,2, 2,4,6, 1,3,5, 3,7,5,
  ]);
  const bin = Buffer.concat([positions, indices]);
  const ext = ["KHR_mesh_quantization"];
  const json = JSON.stringify({
    asset: { version: "2.0" },
    ...(op === "float" ? {} : { extensionsRequired: ext, extensionsUsed: ext }),
    scene: 0, scenes: [{ nodes: [0] }], nodes: [{ mesh: 0, scale: [0.04, 0.03, 0.006] }],
    meshes: [{ primitives: [{ attributes: { POSITION: 0 }, indices: 1 }] }],
    buffers: [{ byteLength: bin.length }],
    bufferViews: [
      { buffer: 0, byteLength: positions.length, byteStride: stride },
      { buffer: 0, byteOffset: positions.length, byteLength: indices.length },
    ],
    accessors: [
      { bufferView: 0, componentType: formats[op], count: 8, type: "VEC3", min: [0,0,0], max: [1,1,1] },
      { bufferView: 1, componentType: 5121, count: indices.length, type: "SCALAR" },
    ],
  });
  const data = Buffer.from(json.padEnd(Math.ceil(json.length / 4) * 4));
  const words = (...w: number[]) => Buffer.from(new Uint32Array(w).buffer);
  return Buffer.concat([
    words(0x46546c67, 2, 28 + data.length + bin.length, data.length, 0x4e4f534a),
    data, words(bin.length, 0x004e4942), bin,
  ]);
}

const print = host<undefined, Action, string>({
  open: () => undefined,
  act(_, { op }) {
    const r = spawnSync(cli, ["check", "-", "--unit", "m", "--json"], { input: box(op), encoding: "utf8" });
    if (r.error) throw r.error;
    if (r.status !== 0) return r.stderr || r.stdout;
    const { checks, stats } = JSON.parse(r.stdout);
    return checks.watertight === "pass" && Math.abs(stats.volume_mm3 - 7200) < 0.01 ? "box" : "wrong geometry";
  },
});
export default test<Action, undefined, { print: typeof print }>({
  id: "print-positions",
  hosts: { print },
  maxSteps: 1,
  choices: () => (["float", "byte", "short"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.print.send(a); },
  reply(_w, { action }, x) { expect(x, "print-position-" + action.op).toEqual("box"); },
});
