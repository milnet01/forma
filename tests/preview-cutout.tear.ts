import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { pixels } from "./preview-png";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "hole" | "glass" | "quad"; scene: boolean };

const preview = host<ScultaSession, Action, boolean>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, scene }) {
    const shape = op === "glass" ? 'box(1,1,1) | mat("red", color=(1,0,0), alpha=0.5)'
      : op === "quad" ? "box(10,10,0.1)" : "box(1,2,1) | cut(cyl(0.25,2))";
    const behind = op === "glass" && scene
      ? 'back = box(1,1,1) | move(0,0,-2) | mat("blue", color=(0,0,1), alpha=0.5)\n' : "";
    s.eval(behind + "p = " + shape, { strict: true });
    const opts = { view: op === "quad" ? "quad" : "top", size: 128, transparent: true, scene };
    const bytes = s.exportViewPngBytes({ ...opts, labels: false });
    if (bytes[25] !== 6) return false;
    const clean = pixels(bytes);
    const labelled = pixels(s.exportViewPngBytes(opts));
    if ((labelled(8, 8) & 255) !== 255 || clean(8, 8) !== 0) return false;
    if (op === "hole") return clean(64, 64) === 0 && (clean(64, 32) & 255) === 255;
    if (op === "quad") {
      // The divider and alternate ISO dash disappear, but the plate stays visible.
      return (labelled(64, 0) & 255) === 255 && clean(64, 0) === 0 &&
        labelled(34, 12) === 0x465266ff && clean(34, 12) === 0 && (clean(32, 27) & 255) === 255;
    }
    const pixel = clean(64, 64);
    const red = pixel >>> 24, green = (pixel >>> 16) & 255, blue = (pixel >>> 8) & 255;
    // Two half-opaque layers give 75% opacity, with the nearer red surface dominant.
    const alpha = pixel & 255;
    return green === 0 && red > blue && (scene
      ? blue > 0 && Math.abs(alpha - 192) <= 1
      : blue === 0 && Math.abs(alpha - 128) <= 1);
  },
  close: s => s.free(),
});

export default test<Action, undefined, { preview: typeof preview }>({
  id: "preview-cutout",
  hosts: { preview },
  maxSteps: 1,
  choices: () => (["hole", "glass", "quad"] as const).flatMap(op =>
    [false, true].map(scene => choice<Action>({ op, scene }))),
  act(w, a) { w.hosts.preview.send(a); },
  reply(_w, _event, ok) { expect(ok, "transparent-preview").toEqual(true); },
});
