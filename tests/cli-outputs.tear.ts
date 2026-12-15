import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { choice, expect, host, test } from "@anomaly/tear/mbt";

const cli = fileURLToPath(new URL("../bin/sculta.mjs", import.meta.url));
const requests = {
  repeated: ["--out", "part.glb", "-o", "part.png"],
  comma: ["--scene", "--out", "part.glb,part.png"],
  empty: ["-o", "part.glb", "--out", "bad.stl,,part.png"],
};
type Action = { op: keyof typeof requests };

const command = host<string, Action, boolean>({
  open: () => mkdtempSync(join(tmpdir(), "sculta-outputs-")),
  act(cwd, { op }) {
    const native = process.env.SCULTA_TEST_CLI;
    const r = spawnSync(native || "node", [
      ...(native ? [] : [cli]), "eval", "--size", "192", "--view", "top", ...requests[op],
    ], { cwd, input: "a = box(1,2,3)\nb = box(1,1,1) | move(3,0,0)\n" });
    if (r.error) throw r.error;
    const mesh = join(cwd, "part.glb");
    const image = join(cwd, "part.png");
    if (op === "empty") return r.status === 2 && !existsSync(mesh) && !existsSync(image);
    if (r.status !== 0 || !existsSync(mesh) || !existsSync(image)) return false;
    const glb = readFileSync(mesh);
    const doc = JSON.parse(glb.subarray(20, 20 + glb.readUInt32LE(12)).toString());
    return doc.nodes.length === (op === "comma" ? 2 : 1) && readFileSync(image).readUInt32BE(16) === 192;
  },
  close: cwd => rmSync(cwd, { recursive: true, force: true }),
});

export default test<Action, undefined, { command: typeof command }>({
  id: "cli-outputs",
  hosts: { command },
  maxSteps: 1,
  choices: () => (["repeated", "comma", "empty"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.command.send(a); },
  reply(_w, { action }, ok) { expect(ok, action.op).toEqual(true); },
});
