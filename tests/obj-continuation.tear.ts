import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { crlf: boolean; vertex: boolean; relative: boolean };
const scene = host<ScultaSession, Action, boolean>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { crlf, vertex, relative }) {
    const face = relative ? ["-4", "-3", "-2", "-1"] : ["1", "2", "3", "4"];
    const obj = [
      "v 0 0 0", vertex ? "v 2 \\\n0 \\\n0" : "v 2 0 0",
      "v 2 1 0", "v 0 1 0 # corner \\",
      "f " + face.join(vertex ? " " : " \\  # next index\n ") + " # quad",
    ].join("\n");
    s.insertAsset("quad.obj", new TextEncoder().encode(crlf ? obj.replaceAll("\n", "\r\n") : obj));
    try {
      const p = s.eval('p = load("quad.obj") | solidify(0.5)', { strict: true }).parts.p;
      return p.watertight && Math.abs(p.volume - 1) < 1e-7;
    } catch (error) {
      if (/OBJ (face index|v [xyz]:)/.test(String(error))) return false;
      throw error;
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "obj-continuation",
  hosts: { scene },
  maxSteps: 1,
  choices: () => [false, true].flatMap(crlf => [false, true].flatMap(vertex =>
    [false, true].map(relative => choice<Action>({ crlf, vertex, relative })))),
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, _event, ok) { expect(ok, "wrapped-obj-quad").toEqual(true); },
});
