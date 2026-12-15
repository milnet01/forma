import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaEngine } from "../lib/index.mjs";

type Action = { dialect: "pipe" | "compact"; ending: string };
const scene = host<ScultaEngine, Action, string>({
  open: () => loadSculta(),
  act(engine, { dialect, ending }) {
    const code = dialect === "pipe"
      ? 'p = box(7 // 2, 2, 1)\n# between steps\n | mat("tile #2")'
      : "new p box 3 2 1";
    const script = "# first line\n" + code + " # ignore ; @ // and quotes '" + ending;
    const s = engine.createSession();
    try {
      if (s.eval(script, { dialect, strict: true }).parts.p.volume !== 6) return "wrong box";
      return /#.*comment/i.test(engine.spec({ dialect })) ? "ok" : "missing comment syntax";
    } finally { s.free(); }
  },
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "comments",
  hosts: { scene },
  maxSteps: 1,
  choices: () => (["pipe", "compact"] as const).flatMap(dialect =>
    ["", "\n", "\r\n"].map(ending => choice<Action>({ dialect, ending }))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, result) { expect(result, "comment-boundaries").toEqual("ok"); },
});
