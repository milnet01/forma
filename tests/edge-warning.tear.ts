import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "sheet" | "cup"; z: number };
const scene = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, z }) {
    const bottom = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\n";
    const top = "v 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\n";
    const faces = "f 1 4 3 2\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";
    const obj = op === "sheet" ? top + "f 1 2 3 4\n" : bottom + top + faces;
    s.insertAsset("open.obj", new TextEncoder().encode(obj));
    const src = `p = load("open.obj") | move(0,0,${z})`;
    const result = s.eval(src, { strict: false });
    const warning = result.warnings.find(w => w.includes("invalid solid")) ?? "";
    const rim = `at (0.500, 0.500, ${(1 + z).toFixed(3)}) [4 bad edges`;
    return warning.includes(rim) && warning.includes("| solidify(t)") ? "located" : warning;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "edge-warning",
  hosts: { scene },
  maxSteps: 1,
  choices: () => (["sheet", "cup"] as const).flatMap(op =>
    [-2, 0, 3].map(z => choice<Action>({ op, z }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, result) { expect(result, "locate-open-rim").toEqual("located"); },
});
