import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { pixels } from "./preview-png";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "coverage" | "gradient" | "smooth" | "translucent" };

const preview = host<ScultaSession, Action, boolean>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op }) {
    if (op === "coverage") {
      s.eval("block = box(1,1,1)\nball = sphere(0.5, at=(3,0,0))", { strict: true });
      const at = pixels(s.exportScenePngBytes(512, "quad"));
      // The right view projects both solids onto a single convex silhouette.
      // No background pixel can sit between two drawn pixels on the same row.
      for (let y = 1; y < 255; y++) {
        const background = at(511, y);
        for (let x = 257; x < 511; x++) {
          if (at(x, y) === background && at(x - 1, y) !== background && at(x + 1, y) !== background) {
            return false;
          }
        }
      }
      return true;
    }

    const shape = op === "translucent" ? 'box(1,1,1) | mat("white", color=(1,1,1), alpha=0.6)'
      : op === "smooth" ? "cyl(1,2) | smooth(angle=45)" : "cyl(1,2)";
    s.eval("p = " + shape + " | vcolor(low=(0,0,1), high=(1,0,0), axis=z)", { strict: true });
    const at = pixels(s.exportScenePngBytes(256, "front"));
    const top = at(128, 90), bottom = at(128, 166);
    return (top >> 16) > (top & 255) && (bottom & 255) > (bottom >> 16);
  },
  close: s => s.free(),
});

export default test<Action, undefined, { preview: typeof preview }>({
  id: "preview-pixels",
  hosts: { preview },
  maxSteps: 1,
  choices: () => (["coverage", "gradient", "smooth", "translucent"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.preview.send(a); },
  reply(_w, { action }, ok) { expect(ok, action.op).toEqual(true); },
});
