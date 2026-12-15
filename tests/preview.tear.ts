import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "move" } | { op: "part" | "scene"; view: "quad" | "iso" };

const preview = host<ScultaSession, Action, boolean>({
  async open() {
    const session = (await loadSculta()).createSession();
    session.eval("p = box(1,2,3)");
    session.exportBytes("png", { size: 64 });
    return session;
  },
  act(session, a) {
    if (a.op === "move") session.eval("p = p | move(1,0,0)");
    else if (a.op === "part") session.exportBytes("png", { size: 64, view: a.view });
    else session.exportScenePngBytes(64, a.view);
    return session.syncStatus().stale_render;
  },
  close: (session) => session.free(),
});

export default test<Action, undefined, { preview: typeof preview }>({
  id: "preview-freshness",
  hosts: { preview },
  maxSteps: 10,
  choices: () => [
    choice<Action>({ op: "move" }),
    choice<Action>({ op: "part", view: "quad" }),
    choice<Action>({ op: "scene", view: "quad" }),
    choice<Action>({ op: "part", view: "iso" }),
    choice<Action>({ op: "scene", view: "iso" }),
  ],
  act(w, a) { w.hosts.preview.send(a); },
  reply(_w, { action }, stale) {
    expect(stale, action.op + "-staleness").toEqual(action.op === "move");
  },
});
