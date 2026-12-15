import { existsSync } from "node:fs";
import { join } from "node:path";
import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { open } from "./mcp-server";

const invalid = {
  conflict: { part: "base", scene: true },
  typo: { veiw: "top" },
  type: { scene: "true" },
};
type Action = { op: keyof typeof invalid };

const server = host<Awaited<ReturnType<typeof open>>, Action, boolean>({
  open,
  async act({ dir, call }, { op }) {
    const path = join(dir, op + ".glb");
    const { failed } = await call("eval", { code: "extra = box(2,2,2)", out: [path], ...invalid[op] });
    const { text } = await call("inspect");
    return failed && !existsSync(path) && text.includes("base:") && !text.includes("extra:");
  },
  close: app => app.close(),
});

export default test<Action, undefined, { server: typeof server }>({
  id: "mcp-arguments",
  hosts: { server },
  maxSteps: 3,
  choices: () => (["conflict", "typo", "type"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.server.send(a); },
  reply(_w, { action }, ok) { expect(ok, action.op).toEqual(true); },
});
