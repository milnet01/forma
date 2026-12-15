import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

type Action = { op: "box" | "rollback" | "undo" };

// Compare two public ways to perform the same transaction, without modeling the stack.
function historyHost(pipe: boolean) {
  return host<ScultaSession, Action, null, number | null>({
    async open() {
      const session = (await loadSculta()).createSession();
      session.tx("checkpoint", "empty");
      return session;
    },
    act(session, { op }) {
      if (op === "box") session.eval("p = box(1,1,1)");
      else if (op === "rollback") {
        if (pipe) session.eval('rollback("empty")');
        else session.tx("rollback", "empty");
      } else {
        try {
          session.tx("undo");
        } catch (err) {
          if (!String(err).includes("nothing to undo")) throw err;
        }
      }
      return null;
    },
    observe: (session) => session.inspect().parts.p?.volume ?? null,
    close: (session) => session.free(),
  });
}

const hosts = { pipe: historyHost(true), api: historyHost(false) };
export default test<Action, undefined, typeof hosts>({
  id: "rollback-undo",
  hosts,
  maxSteps: 10,
  choices: () => [
    choice<Action>({ op: "box" }),
    choice<Action>({ op: "rollback" }),
    choice<Action>({ op: "undo" }),
  ],
  act(w, a) {
    w.hosts.pipe.send(a);
    w.hosts.api.send(a);
  },
  check({ snapshots }) {
    expect(snapshots.pipe, "same-undo-result").toEqual(snapshots.api);
  },
});
