import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { quote: string; newline: string; tail: string };

const parser = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { quote, newline, tail }) {
    const label = ["one", "two # literal", "three"].join(newline);
    const code = "p = box(1,1,1) | mat(" + quote + label + quote + ")" + newline + tail;
    try { s.eval(code); return "accepted"; }
    catch (e) { return String(e).match(/line [0-9]+:/)?.[0] ?? String(e); }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { parser: typeof parser }>({
  id: "multiline-errors",
  hosts: { parser },
  maxSteps: 1,
  choices: () => ["'", '"'].flatMap(quote => ["\n", "\r\n"].flatMap(newline =>
    ["@", "n = 1 // 0", 's = "missing\nclose'].map(tail => choice<Action>({ quote, newline, tail })))),
  act(w, a) { w.hosts.parser.send(a); },
  reply(_w, _event, result) { expect(result, "physical-source-line").toEqual("line 4:"); },
});
