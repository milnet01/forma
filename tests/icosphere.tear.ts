import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { dialect: "pipe" | "compact"; level: number | null };
const scene = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { dialect, level }) {
    const code = dialect === "compact"
      ? "new p ico 2" + (level === null ? "" : " " + level) + " z0 3"
      : "p = icosphere(2" + (level === null ? "" : ", subdiv=" + level) + ", z0=3)";
    try {
      const p = s.eval(code, { dialect, strict: true }).parts.p;
      if (!p.watertight || !p.consistent_winding || p.genus !== 0 || Math.abs(p.bbox_min[2] - 3) > 1e-8)
        return "bad topology or placement";
      return [p.verts, p.edges, p.faces, p.tris].join(",");
    } catch (e) {
      return /whole numbers|81920 faces/.test(String(e)) ? "invalid level" : String(e);
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "icosphere",
  hosts: { scene },
  maxSteps: 1,
  choices: () => (["pipe", "compact"] as const).flatMap(dialect =>
    [null, 0, 1, 2, 3, -1, 1.5, 6].map(level => choice<Action>({ dialect, level }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action }, result) {
    const level = action.level ?? 1, n = 4 ** level;
    const valid = Number.isInteger(level) && level >= 0 && level <= 5;
    expect(result, "icosphere-level").toEqual(valid
      ? [10*n + 2, 30*n, 20*n, 20*n].join(",") : "invalid level");
  },
});
