import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";
import { pixels } from "./preview-png";

type Action = { thin: number; scene: boolean };

const preview = host<ScultaSession, Action, boolean>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { thin, scene }) {
    const dims = [10, 10, 10];
    if (thin >= 0) dims[thin] = 0.1;
    s.eval("plate = box(" + dims.join(",") + ")", { strict: true });
    const at = pixels(s.exportViewPngBytes({ size: 256, view: "quad", scene }));
    // Ignore the labels and divider. Compare against the background on each scanline.
    for (const [left, top, faceAxis] of [[0, 0, 1], [128, 0, 0], [0, 128, 2]]) {
      let area = 0;
      for (let y = top + 20; y < top + 127; y++) {
        const background = at(left + 2, y);
        for (let x = left + 4; x < left + 124; x++) {
          if (at(x, y) !== background) area++;
        }
      }
      if (area < 1500) return false;
      // The fourth glyph of an alternate ISO label is a dash.
      const dash = at(left + 34, top + 12) === 0x465266;
      if (dash !== (thin >= 0 && thin !== faceAxis)) return false;
    }
    return true;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { preview: typeof preview }>({
  id: "quad-views",
  hosts: { preview },
  maxSteps: 1,
  choices: () => [-1, 0, 1, 2].flatMap(thin =>
    [false, true].map(scene => choice<Action>({ thin, scene }))),
  act(w, a) { w.hosts.preview.send(a); },
  reply(_w, _event, ok) { expect(ok, "readable-quad-panels").toEqual(true); },
});
