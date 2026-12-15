import { existsSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { open } from "./mcp-server";
import { choice, expect, host, test } from "@anomaly/tear/mbt";

type Action = { op: "view" | "size" | "batch" };

const server = host<Awaited<ReturnType<typeof open>>, Action, boolean>({
  open,
  async act({ dir, call }, { op }) {
    const first = join(dir, op + ".glb");
    if (op === "batch") {
      const blocked = join(dir, "blocked.stl");
      const last = join(dir, "last.obj");
      mkdirSync(blocked, { recursive: true });
      const { failed, text } = await call("export", { paths: [first, blocked, last] });
      return failed && existsSync(first) && !existsSync(last)
        && text.includes(`OK exported '${first}'`) && text.includes(`ERR: export '${blocked}'`);
    }
    const png = join(dir, "preview.png");
    const options = op === "view" ? { view: "sideways" } : { size: 2 ** 32 + 128 };
    const { failed } = await call("eval", { code: "extra = box(2,2,2)", out: [first, png], ...options });
    const { text } = await call("inspect");
    return failed && !existsSync(first) && !existsSync(png) && text.includes("base:") && !text.includes("extra:");
  },
  close: app => app.close(),
});

export default test<Action, undefined, { server: typeof server }>({
  id: "mcp-export",
  hosts: { server },
  maxSteps: 3,
  choices: () => (["view", "size", "batch"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.server.send(a); },
  reply(_w, { action }, ok) {
    expect(ok, action.op === "batch" ? "keep-export-receipts" : "validate-before-edit").toEqual(true);
  },
});
