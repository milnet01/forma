import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { choice, expect, host, test } from "@anomaly/tear/mbt";

type Action = { op: "missing" | "dash" | "repeat" | "part" | "scene" };
const script = "a = box(1,2,3)\nb = box(1,1,1) | move(3,0,0)\n";
const cli = fileURLToPath(new URL("../bin/sculta.mjs", import.meta.url));

const command = host<string, Action, boolean>({
  open: () => mkdtempSync(join(tmpdir(), "sculta-cli-tear-")),
  act(cwd, { op }) {
    const run = (...args: string[]) => {
      const native = process.env.SCULTA_TEST_CLI;
      const r = spawnSync(native || "node", [...(native ? [] : [cli]), "eval", ...args],
        { input: op === "dash" ? "invalid(" : script, cwd, encoding: "utf8" });
      if (r.error) throw r.error;
      return r;
    };
    if (op === "missing") {
      const r = run("--out", "--json");
      return r.status === 2 && r.stderr.includes("--out requires") && !existsSync(join(cwd, "--json"));
    }
    if (op === "repeat") {
      const files = ["a.png", "b.png", "a.svg", "b.svg"];
      const r = run("--render", files[0], "--render", files[1], "--draw", files[2], "--draw", files[3]);
      return r.status === 0 && files.every(f => existsSync(join(cwd, f)));
    }
    if (op === "dash") {
      writeFileSync(join(cwd, "-part.sculta"), script);
      const r = run("--json", "--", "-part.sculta");
      return r.status === 0 && JSON.parse(r.stdout).ok === true;
    }
    const args = [...(op === "scene" ? ["--scene"] : []), "--size", "192", "--view", "top"];
    const r = run(...args, "--out", "direct.png", "--render", "reference.png");
    if (r.status !== 0) return false;
    const png = readFileSync(join(cwd, "direct.png"));
    return png.readUInt32BE(16) === 192 && png.equals(readFileSync(join(cwd, "reference.png")));
  },
  close: cwd => rmSync(cwd, { recursive: true, force: true }),
});

export default test<Action, undefined, { command: typeof command }>({
  id: "cli-options",
  hosts: { command },
  maxSteps: 2,
  choices: () => (["missing", "dash", "repeat", "part", "scene"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.command.send(a); },
  reply(_w, { action }, ok) {
    expect(ok, action.op === "part" || action.op === "scene" ? "direct-png" : action.op).toEqual(true);
  },
});
