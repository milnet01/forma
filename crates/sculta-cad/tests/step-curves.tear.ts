import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta } from "../../../lib/index.mjs";

const root = fileURLToPath(new URL("../../../", import.meta.url));
const shapes = {
  torus: "torus(10,3)",
  sphere: "sphere(15)",
  bore: "sphere(15) | cut(cyl(5,40))",
  flange: "box(30,20,8) | cut(cyl(4,20)) | rot(15,25,0)",
  frustum: "cone(6,3,10) | rot(15,25,0)",
  cone: "cone(6,0,10) | rot(15,25,0)",
};
type Action = { op: keyof typeof shapes };

const cad = host<string, Action, string>({
  open: () => mkdtempSync(join(tmpdir(), "sculta-curves-")),
  async act(dir, { op }) {
    const s = (await loadSculta()).createSession();
    try {
      const p = s.eval("p = " + shapes[op], { strict: true }).parts.p;
      const input = join(dir, "part.step");
      const output = join(dir, "part.stl");
      writeFileSync(input, s.exportBytes("step"));
      const r = spawnSync("cargo", ["run", "--locked", "-q", "-p", "sculta-cad", "--",
        "import-step", input, "--out", output, "--json"], { cwd: root, encoding: "utf8" });
      if (r.error) throw r.error;
      if (r.status === 3) return "incomplete STEP import";
      if (r.status !== 0) throw new Error(r.stderr);
      s.insertAsset("copy.stl", readFileSync(output));
      const q = s.eval('q = load("copy.stl")', { strict: false }).parts.q;
      if (!q.watertight || !q.consistent_winding || q.components !== p.components || q.genus !== p.genus)
        return "changed topology";
      return Math.abs(q.volume / p.volume - 1) < 0.05 ? "ok" : "changed volume";
    } finally {
      s.free();
    }
  },
  close: dir => rmSync(dir, { recursive: true, force: true }),
});

export default test<Action, undefined, { cad: typeof cad }>({
  id: "step-curves",
  hosts: { cad },
  maxSteps: 1,
  choices: () => (Object.keys(shapes) as Action["op"][]).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.cad.send(a); },
  reply(_w, { action }, result) { expect(result, "step-curve-" + action.op).toEqual("ok"); },
});
