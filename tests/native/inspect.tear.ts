// Build with cargo build --release -p sculta-cli before running this native model.
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { choice, expect, host, test } from "@anomaly/tear/mbt";

const cli = fileURLToPath(new URL("../../target/release/sculta", import.meta.url));
type Action = { op: "corner" | "edge" | "face" | "apart" };
const moves = { corner: "2,2,2", edge: "2,2,0", face: "2,0,0", apart: "3,0,0" };

const inspect = host<string, Action, boolean>({
  open: () => mkdtempSync(join(tmpdir(), "sculta-inspect-")),
  act(dir, { op }) {
    const path = join(dir, "assembly.glb");
    const input = `a = box(2,2,2)\nb = box(2,2,2) | move(${moves[op]})\n`;
    execFileSync(cli, ["eval", "--strict", "--scene", "--out", path], { input });
    const report = JSON.parse(execFileSync(cli, ["inspect", "--json", path], { encoding: "utf8" }));
    const inv = report.invariants;
    return inv.watertight && inv.components === 2 && inv.verts === 16
      && report.parts?.length === 2 && report.parts.every(p => p.invariants.watertight);
  },
  close: dir => rmSync(dir, { recursive: true, force: true }),
});

export default test<Action, undefined, { inspect: typeof inspect }>({
  id: "inspect-glb-parts",
  hosts: { inspect },
  maxSteps: 2,
  choices: () => (["corner", "edge", "face", "apart"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.inspect.send(a); },
  reply(_w, _event, ok) { expect(ok, "preserve-glb-parts").toEqual(true); },
});
