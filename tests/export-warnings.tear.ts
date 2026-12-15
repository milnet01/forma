import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { choice, expect, host, test } from "@anomaly/tear/mbt";

const cli = fileURLToPath(new URL("../bin/sculta.mjs", import.meta.url));
type Action = { op: "eval" | "lint"; scene: boolean };

const command = host<string, Action, boolean>({
  open: () => mkdtempSync(join(tmpdir(), "sculta-warnings-")),
  act(cwd, { op, scene }) {
    const native = process.env.SCULTA_TEST_CLI;
    const r = spawnSync(native || "node", [
      ...(native ? [] : [cli]), op, "--json", ...(scene ? ["--scene"] : []),
      "--out", "part.glb,part.stl",
    ], { cwd, encoding: "utf8", input: "a = box(1,2,3)\nb = box(1,1,1) | move(3,0,0)\n" });
    if (r.error) throw r.error;
    if (r.status !== 0) throw new Error(r.stderr || r.stdout);
    const glb = readFileSync(join(cwd, "part.glb"));
    const doc = JSON.parse(glb.subarray(20, 20 + glb.readUInt32LE(12)).toString());
    const count = doc.scenes[doc.scene].nodes.length;
    const warnings: string[] = JSON.parse(r.stdout).warnings ?? [];
    const notes = warnings.filter(w => w.includes("only the last part") && w.includes("--scene"));
    return count === (scene ? 2 : 1) && notes.length === (count === 1 ? 1 : 0);
  },
  close: cwd => rmSync(cwd, { recursive: true, force: true }),
});

export default test<Action, undefined, { command: typeof command }>({
  id: "export-warnings",
  hosts: { command },
  maxSteps: 1,
  choices: () => (["eval", "lint"] as const).flatMap(op =>
    [false, true].map(scene => choice<Action>({ op, scene }))),
  act(w, a) { w.hosts.command.send(a); },
  reply(_w, _event, ok) { expect(ok, "warn-once-for-omitted-parts").toEqual(true); },
});
