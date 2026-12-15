import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const cases = {
  call: ["p = bx(1,1,1)", "box"],
  shared: ["groupp()", "group"],
  pipe: ["p = box(1,1,1) | bevell(all,0.1)", "bevel"],
};
type Action = { op: keyof typeof cases };
const script = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op }) {
    const [code, suggestion] = cases[op];
    try {
      s.eval(code);
      return "accepted typo";
    } catch (err) {
      const message = String(err);
      const names = message.split("accepted: ")[1]?.split(", ") ?? [];
      if (!message.includes("did you mean '" + suggestion + "'") || !names.includes(suggestion)) return message;
      const required = ["anchor", "decal_anchor", "group", "tangents", "bevel"];
      if (!required.every(name => names.includes(name))) return "missing operation";
      return names.filter((name, i) => names.indexOf(name) !== i).join(", ");
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { script: typeof script }>({
  id: "accepted-names",
  hosts: { script },
  maxSteps: 1,
  choices: () => (["call", "shared", "pipe"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.script.send(a); },
  reply(_w, _event, duplicates) { expect(duplicates, "unique-accepted-names").toEqual(""); },
});
