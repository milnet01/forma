import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { choice, expect, host, test } from "@anomaly/tear/mbt";

const cli = fileURLToPath(new URL("../bin/sculta.mjs", import.meta.url));
const blender = fileURLToPath(new URL("./fixtures/blender-python-error.sh", import.meta.url));
type Action = { op: "part" | "scene" | "multiple" };

const command = host<string, Action, boolean>({
  open: () => mkdtempSync(join(tmpdir(), "sculta-blend-")),
  act(cwd, { op }) {
    const native = process.env.SCULTA_TEST_CLI;
    const flags = op === "multiple" ? ["-o", "part.glb"] : op === "scene" ? ["--scene"] : [];
    const r = spawnSync(native || "node", [
      ...(native ? [] : [cli]), "eval", "--json", ...flags, "--out", "part.blend",
    ], {
      cwd, env: { ...process.env, BLENDER_BIN: blender }, encoding: "utf8",
      input: "a = box(1,2,3)\nb = box(1,1,1) | move(3,0,0)\n",
    });
    if (r.error) throw r.error;
    const reply = JSON.parse(r.stdout);
    return r.status === 1 && reply.ok === false && reply.error.includes("Simulated Blender Python exception")
      && !existsSync(join(cwd, "part.blend"));
  },
  close: cwd => rmSync(cwd, { recursive: true, force: true }),
});

export default test<Action, undefined, { command: typeof command }>({
  id: "blend-errors",
  hosts: { command },
  maxSteps: 1,
  choices: () => (["part", "scene", "multiple"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.command.send(a); },
  reply(_w, _event, ok) { expect(ok, "report-blender-failure").toEqual(true); },
});
