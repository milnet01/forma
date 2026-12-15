import { existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { launch } from "./mcp-launch";

type Action = { op: "flag" | "env"; inside: boolean };
const paths = host<string, Action, string>({
  open: () => mkdtempSync(join(tmpdir(), "sculta-relative-")),
  async act(dir, { op, inside }) {
    const first = join(dir, "first");
    const second = join(dir, "second");
    const sub = join(second, "sub");
    mkdirSync(first);
    mkdirSync(sub, { recursive: true });
    const cwd = inside ? sub : dir;
    const args = op === "flag" ? ["--root", first, "--root", second] : [];
    const env = op === "env" ? { SCULTA_MCP_ROOT: [first, second].join(delimiter) } : {};
    const { ok } = await launch(cwd, [...args, "--log", "log.jsonl"], [
      ["eval", { code: "p = box(1,1,1)", out: ["p.glb"] }],
      ["eval", { code: 'q = load("p.glb")' }],
    ], env);
    if (!ok) return "relative export or reload failed";
    for (const folder of [dir, first, second, sub]) {
      if (existsSync(join(folder, "p.glb")) !== (folder === (inside ? sub : first))) return "wrong output folder";
      if (existsSync(join(folder, "log.jsonl")) !== (folder === cwd)) return "wrong log folder";
    }
    return "ok";
  },
  close: dir => rmSync(dir, { recursive: true, force: true }),
});

export default test<Action, undefined, { paths: typeof paths }>({
  id: "mcp-relative-paths",
  hosts: { paths },
  maxSteps: 1,
  choices: () => (["flag", "env"] as const).flatMap(op =>
    [false, true].map(inside => choice<Action>({ op, inside }))),
  act(w, a) { w.hosts.paths.send(a); },
  reply(_w, _event, result) { expect(result, "mcp-relative-output").toEqual("ok"); },
});
