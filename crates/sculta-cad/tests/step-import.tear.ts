import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta } from "../../../lib/index.mjs";

type Action = { op: "box" | "offset" | "allow-partial" };
const root = fileURLToPath(new URL("../../../", import.meta.url));
const importer = host<string, Action, boolean>({
  open: () => mkdtempSync(join(tmpdir(), "sculta-step-")),
  async act(dir, { op }) {
    const s = (await loadSculta()).createSession();
    const input = join(dir, "box.step");
    const output = join(dir, "box.glb");
    try {
      s.eval("block = box(20,30,40)", { strict: true });
      let step = new TextDecoder().decode(s.exportBytes("step"));
      if (op !== "box") {
        // Same plane, expressed through a surface kind the importer cannot tessellate.
        step = step.replace(/(#\d+)=(PLANE\([^;]+;)/,
          "#999999=$2\n$1=OFFSET_SURFACE('',#999999,0.,.F.);");
      }
      writeFileSync(input, step);
    } finally {
      s.free();
    }
    const args = ["import-step", input, "--out", output, "--json"];
    if (op === "allow-partial") args.push("--no-strict");
    const r = spawnSync("cargo", ["run", "--locked", "-q", "-p", "sculta-cad", "--", ...args],
      { cwd: root, encoding: "utf8" });
    if (r.error) throw r.error;
    if (op === "box") return r.status === 0 && existsSync(output);
    if (r.status !== (op === "offset" ? 3 : 0)) return false;
    const report = JSON.parse(r.stdout);
    return report.skipped_faces?.OFFSET_SURFACE === 1 && report.watertight === false
      && r.stderr.includes("OFFSET_SURFACE") && existsSync(output) === (op === "allow-partial");
  },
  close: dir => rmSync(dir, { recursive: true, force: true }),
});

export default test<Action, undefined, { importer: typeof importer }>({
  id: "step-import",
  hosts: { importer },
  maxSteps: 1,
  choices: () => (["box", "offset", "allow-partial"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.importer.send(a); },
  reply(_w, { action }, ok) { expect(ok, "step-" + action.op).toEqual(true); },
});
