import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const tetra = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\n";
const meshes = {
  closed: tetra + "f 2 3 4\n",
  flipped: tetra + "f 2 4 3\n",
  shared: tetra + "f 2 3 4\nv -1 0 0\nv 0 -1 0\nv 0 0 -1\nf 1 5 6\nf 1 7 5\nf 1 6 7\nf 5 7 6\n",
};
type Action = { op: keyof typeof meshes };
const inspect = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op }) {
    s.insertAsset("part.obj", new TextEncoder().encode(meshes[op]));
    const obs = s.eval('p = load("part.obj")', { strict: false });
    return obs.text.match(/WT=.*? g=/)?.[0] ?? "missing summary";
  },
  close: s => s.free(),
});

export default test<Action, undefined, { inspect: typeof inspect }>({
  id: "mesh-summary",
  hosts: { inspect },
  maxSteps: 1,
  choices: () => (["closed", "flipped", "shared"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.inspect.send(a); },
  reply(_w, { action: { op } }, result) {
    const expected = { closed: "ok NM=0 B=0", flipped: "BAD NM=0 B=0 CW=BAD", shared: "BAD NM=0 B=0 NMV=1" };
    expect(result, "mesh-summary-" + op).toEqual("WT=" + expected[op] + " g=");
  },
});
