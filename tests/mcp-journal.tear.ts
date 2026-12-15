import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { launch } from "./mcp-launch";

type Action = { op: "flag" | "env"; writable: boolean };
const journal = host<string, Action, string>({
  open: () => mkdtempSync(join(tmpdir(), "sculta-journal-")),
  async act(dir, { op, writable }) {
    const path = writable ? join(dir, "logs", "session.jsonl") : dir;
    const { ok, stderr } = await launch(dir, op === "flag" ? ["--log", path] : [], [
      ["eval", { code: "p = box(1,1,1)" }], ["inspect", {}],
    ], op === "env" ? { SCULTA_MCP_LOG: path } : {});
    if (!ok) return "lost reply";
    if (writable) {
      const lines = readFileSync(path, "utf8").trim().split("\n");
      return !stderr && lines.map(s => JSON.parse(s).tool).join() === "eval,inspect" ? "ok" : "bad journal";
    }
    return stderr.trim().split("\n").length === 1 && stderr.includes("MCP journal") && stderr.includes(path)
      ? "ok" : "expected one journal warning";
  },
  close: dir => rmSync(dir, { recursive: true, force: true }),
});

export default test<Action, undefined, { journal: typeof journal }>({
  id: "mcp-journal",
  hosts: { journal },
  maxSteps: 1,
  choices: () => (["flag", "env"] as const).flatMap(op =>
    [true, false].map(writable => choice<Action>({ op, writable }))),
  act(w, a) { w.hosts.journal.send(a); },
  reply(_w, _event, status) { expect(status, "mcp-journal-warning").toEqual("ok"); },
});
