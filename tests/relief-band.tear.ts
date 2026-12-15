import { readFileSync } from "node:fs";
import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const grid = readFileSync(new URL("../crates/sculta-core/tests/fixtures/relief-grid.obj", import.meta.url));
type Action = { op: "slice"; z: number };

const tile = host<ScultaSession, Action, boolean>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.insertAsset("relief.obj", grid);
    s.eval('units("mm")\nr = load("relief.obj")', { strict: true });
    return s;
  },
  act(s, { z }) {
    const center = (z + 2).toFixed(3);
    const { band } = s.eval(`band = r | intersect(box(152,152,4,at=(75,75,${center})))`, { strict: true }).parts;
    return band.watertight && Math.abs(band.bbox_min[2] - z) < 1e-8
      && Math.abs(band.bbox_max[2] - (z + 4)) < 1e-8;
  },
  close: s => s.free(),
});

export default test<Action, undefined, { tile: typeof tile }>({
  id: "relief-band",
  hosts: { tile },
  maxSteps: 2,
  choices: () => [12.893, 12.933, 13.1].map(z => choice<Action>({ op: "slice", z })),
  act(w, a) { w.hosts.tile.send(a); },
  reply(_w, _event, ok) { expect(ok, "keep-cut-planes").toEqual(true); },
});
