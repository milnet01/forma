import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "load" | "import"; ext: string; local?: boolean };
const script = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op, ext, local }) {
    const name = "part." + ext;
    if (!local) {
      s.eval("plate = box(4,3,1)");
      s.insertAsset(name, s.exportBytes(ext === "glb" ? "glb" : "step"));
    }
    try {
      const { copy } = s.eval(`copy = ${op}("${name}")`, { strict: true }).parts;
      return ext === "glb" && copy.watertight && Math.abs(copy.volume - 12) < 1e-5 ? "ok" : "unexpected load";
    } catch (error) {
      const message = String(error);
      if (local) {
        if (!message.includes("filesystem import disabled") || message.includes("upload '" + name + "'")) return message;
      } else if (!message.includes("unsupported import extension")) return message;
      if (ext === "igs") return message.includes("sculta-cad") ? "wrong hint" : "ok";
      const command = "sculta-cad import-step part." + ext.toLowerCase() + " --out part.glb";
      return message.includes(command) ? "ok" : "missing STEP conversion command";
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { script: typeof script }>({
  id: "step-load-hint",
  hosts: { script },
  maxSteps: 1,
  choices: () => [
    ...(["load", "import"] as const).flatMap(op =>
      ["step", "STP", "glb", "igs"].map(ext => choice<Action>({ op, ext }))),
    choice<Action>({ op: "load", ext: "STEP", local: true }),
    choice<Action>({ op: "import", ext: "stp", local: true }),
  ],
  act(w, a) { w.hosts.script.send(a); },
  reply(_w, { action }, result) {
    expect(result, action.local ? "sandbox-step-conversion" : "step-load-conversion").toEqual("ok");
  },
});
