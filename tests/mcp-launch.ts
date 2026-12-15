import { execFile } from "node:child_process";
import { fileURLToPath } from "node:url";

const cli = fileURLToPath(new URL("../bin/sculta-mcp.mjs", import.meta.url));

// Each case launches a fresh server with its own working directory and settings.
export function launch(cwd: string, args: string[], calls: [string, object][], env = {}) {
  const native = process.env.SCULTA_TEST_MCP;
  return new Promise<{ stderr: string; ok: boolean }>((resolve, reject) => {
    const child = execFile(native || "node", native ? args : [cli, ...args], {
      cwd, env: { ...process.env, SCULTA_MCP_LOG: "", SCULTA_MCP_ROOT: "", ...env },
      timeout: 10000,
    }, (error, stdout, stderr) => {
      if (error) return reject(error);
      try {
        const replies = stdout.trim().split("\n").map(line => JSON.parse(line));
        const ok = replies.length === calls.length && replies.every((r, i) =>
          r.id === i + 1 && r.result && !r.result.isError);
        resolve({ stderr, ok });
      } catch (err) {
        reject(err);
      }
    });
    child.stdin!.end(calls.map(([name, args], i) => JSON.stringify({
      jsonrpc: "2.0", id: i + 1, method: "tools/call", params: { name, arguments: args },
    })).join("\n") + "\n");
  });
}
