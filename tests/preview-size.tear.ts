import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "part" | "scene" | "view"; size: number };
const preview = host<ScultaSession, Action, boolean>({
  async open() {
    const s = (await loadSculta()).createSession();
    s.eval("box = box(1,2,3)");
    return s;
  },
  act(s, { op, size }) {
    try {
      if (op === "part") s.exportBytes("png", { size });
      else if (op === "scene") s.exportScenePngBytes(size);
      else s.exportViewPngBytes({ size, view: "iso", markRendered: false });
      return false;
    } catch (error) {
      return error instanceof RangeError && error.message.includes("size");
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { preview: typeof preview }>({
  id: "preview-size",
  hosts: { preview },
  maxSteps: 3,
  choices: () => [
    choice<Action>({ op: "part", size: 2 ** 32 + 128 }),
    choice<Action>({ op: "scene", size: 128.5 }),
    choice<Action>({ op: "view", size: -(2 ** 32) + 128 }),
  ],
  act(w, a) { w.hosts.preview.send(a); },
  reply(_w, _event, ok) { expect(ok, "reject-lossy-size").toEqual(true); },
});
