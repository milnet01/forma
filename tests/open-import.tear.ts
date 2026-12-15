import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const files = {
  obj: "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
  stl: "solid sheet\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid sheet\n",
};
type Action = { op: keyof typeof files; solidify: boolean };

const sheet = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, solidify }) {
    const name = "sheet." + op;
    s.insertAsset(name, new TextEncoder().encode(files[op]));
    const code = `p = load("${name}")` + (solidify ? " | solidify(0.05)" : "");
    try {
      const p = s.eval(code, { strict: true }).parts.p;
      return p.watertight && Math.abs(p.volume - 0.025) < 1e-7 ? "solid" : "invalid";
    } catch (error) {
      const msg = String(error);
      return msg.includes("3 bad edges") && msg.includes("| solidify(t)") && !msg.includes("cutter")
        ? "open sheet" : msg;
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { sheet: typeof sheet }>({
  id: "open-import",
  hosts: { sheet },
  maxSteps: 1,
  choices: () => (["obj", "stl"] as const).flatMap(op =>
    [false, true].map(solidify => choice<Action>({ op, solidify }))),
  act(w, a) { w.hosts.sheet.send(a); },
  reply(_w, { action }, result) {
    expect(result, "open-import-" + action.op).toEqual(action.solidify ? "solid" : "open sheet");
  },
});
