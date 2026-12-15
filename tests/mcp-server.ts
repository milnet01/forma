import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { createInterface } from "node:readline";

export async function open() {
  const dir = mkdtempSync(join(tmpdir(), "sculta-mcp-tear-"));
  // Set SCULTA_TEST_MCP to a built native binary to replay the same model there.
  const native = process.env.SCULTA_TEST_MCP;
  const cli = fileURLToPath(new URL("../bin/sculta-mcp.mjs", import.meta.url));
  const child = native ? spawn(native) : spawn("node", [cli]);
  const closed = once(child, "close");
  let stderr = "";
  child.stderr.on("data", data => { stderr += data; });
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  let id = 0;
  async function call(name: string, args = {}) {
    const params = { name, arguments: args };
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: ++id, method: "tools/call", params }) + "\n");
    const line = await lines.next();
    if (line.done) throw new Error("MCP server closed before replying " + stderr);
    const { result } = JSON.parse(line.value);
    return { failed: result.isError, text: result.content[0].text as string };
  }
  async function close() {
    try {
      child.stdin.end();
      await closed;
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }
  try {
    await call("eval", { code: "base = box(1,1,1)" });
    return { dir, call, close };
  } catch (err) {
    await close();
    throw err;
  }
}
