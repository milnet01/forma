import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { teeth: number; fit: "aligned" | "fixed" | "clearance" };
const scene = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { teeth, fit }) {
    const angle = 180 / teeth;
    s.eval(`units("mm")
wheel = gear(${teeth}, module=2, h=8, bore=5) | rot(0,0,${angle})
shaft = cyl(${fit === "clearance" ? 4.9 : 5}, 20) | rot(0,0,${fit === "aligned" ? angle : 0})`, { strict: true });
    const report = s.lint();
    return report.findings.find(f => f.code === "PART_INTERSECTION")?.code
      ?? report.contacts[0]?.kind ?? "separate";
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "gear-shaft",
  hosts: { scene },
  maxSteps: 1,
  choices: () => [16, 20, 24, 32, 40].flatMap(teeth =>
    (["aligned", "fixed", "clearance"] as const).map(fit => choice<Action>({ teeth, fit }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action: { teeth, fit } }, result) {
    // The 16-tooth turn is one full facet of the 32-sided bore.
    const expected = fit === "clearance" ? "separate"
      : fit === "fixed" && teeth !== 16 ? "PART_INTERSECTION" : "FlushContact";
    expect(result, "gear-shaft-fit").toEqual(expected);
  },
});
