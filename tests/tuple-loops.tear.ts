import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { target: string; divisor: number };

const scene = host<ScultaSession, Action, number[] | string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { target, divisor }) {
    try {
      const p = s.eval([
        "i = 3", "j = 4", "pairs = [(-5,1)] + [(7,2)]",
        "widths = [i // " + divisor + " + j for " + target + " in pairs]",
        "p = box(10 + sum(widths), i, j)",
      ].join("\n"), { strict: true }).parts.p;
      return p.size;
    } catch (e) { return String(e); }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "tuple-loops",
  hosts: { scene },
  maxSteps: 1,
  choices: () => ["i, j", "(i, j)", "(i, j,)"].flatMap(target =>
    [-3, -2, 2, 3].map(divisor => choice<Action>({ target, divisor }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action: { divisor } }, result) {
    const width = 13 + Math.floor(-5 / divisor) + Math.floor(7 / divisor);
    expect(result, "unpack-and-restore").toEqual([width, 3, 4]);
  },
});
