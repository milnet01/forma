import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { choice, expect, host, test } from "@anomaly/tear/mbt";

const cli = fileURLToPath(new URL("../bin/sculta.mjs", import.meta.url));
type Action = { op: "long" | "short" | "topic" | "literal"; command: "eval" | "render" };
const help = host<string, Action, string>({
  open: () => mkdtempSync(join(tmpdir(), "sculta-help-")),
  act(cwd, { op, command }) {
    const native = process.env.SCULTA_TEST_CLI;
    const flag = op === "short" ? "-h" : "--help";
    const args = op === "literal" ? ["eval", "--", "--help"]
      : op === "topic" ? ["help", command] : [command, "missing.sculta", flag];
    if (op === "literal") writeFileSync(join(cwd, "--help"), "part = box(1,1,1)\n");
    const result = spawnSync(native || "node", native ? args : [cli, ...args],
      { cwd, input: "invalid(", encoding: "utf8", timeout: 10000 });
    if (result.error) throw result.error;
    if (result.status !== 0 || result.stderr) return result.stderr || "command failed";
    if (op === "literal") return result.stdout.includes("part:") ? "ok" : "ignored literal filename";
    if (!result.stdout.startsWith("USAGE:\n  sculta " + command + " ")) return "missing focused help";
    return result.stdout.includes("--camera ") === (!!native && command === "render")
      ? "ok" : "wrong camera availability";
  },
  close: cwd => rmSync(cwd, { recursive: true, force: true }),
});

export default test<Action, undefined, { help: typeof help }>({
  id: "subcommand-help",
  hosts: { help },
  maxSteps: 1,
  choices: () => [
    ...(["long", "short", "topic"] as const).flatMap(op =>
      (["eval", "render"] as const).map(command => choice<Action>({ op, command }))),
    choice<Action>({ op: "literal", command: "eval" }),
  ],
  act(w, a) { w.hosts.help.send(a); },
  reply(_w, { action }, result) {
    expect(result, action.op === "literal" ? "literal-help-filename" : "focused-cli-help").toEqual("ok");
  },
});
