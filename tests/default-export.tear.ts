import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "base" | "pin" } | { op: "temporary"; previous: string };

const scene = host<ScultaSession, Action, string, string | null>({
  async open() {
    return (await loadSculta()).createSession();
  },
  act(session, { op }) {
    session.eval({
      base: "base = box(2,2,1)",
      pin: "pin = box(1,1,3)",
      temporary: 'tmp = box(1,1,1)\ndel("tmp")',
    }[op]);
    const glb = Buffer.from(session.exportBytes("glb"));
    const doc = JSON.parse(glb.toString("utf8", 20, 20 + glb.readUInt32LE(12)));
    return doc.nodes[0].name;
  },
  observe: (session) => session.syncStatus().last_part,
  close: (session) => session.free(),
});

export default test<Action, undefined, { scene: typeof scene }>({
  id: "default-export",
  hosts: { scene },
  maxSteps: 8,
  choices({ snapshots }) {
    const actions: Action[] = [{ op: "base" }, { op: "pin" }];
    if (snapshots.scene) actions.push({ op: "temporary", previous: snapshots.scene });
    return actions.map(a => choice(a));
  },
  act(w, a) { w.hosts.scene.send(a); },
  reply(_w, { action }, name) {
    // Creating and deleting a temporary part leaves the previous target intact.
    const target = action.op === "temporary" ? action.previous : action.op;
    expect(name, "last-surviving-assignment").toEqual(target);
  },
});
