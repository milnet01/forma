// A message that is JSON but not a JSON-RPC 2.0 request gets error -32600, and the session goes on.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const server = fileURLToPath(new URL("../bin/sculta-mcp.mjs", import.meta.url));
const input = [
  "null",
  "[]",
  "{}",
  '{"jsonrpc":"2.0","id":{},"method":"ping"}',
  '{"jsonrpc":"1.0","id":1,"method":"ping"}',
  '{"jsonrpc":"2.0","id":"two"}',
  '{"jsonrpc":"2.0","method":"notifications/initialized"}',
  '{"jsonrpc":"2.0","id":"after","method":"ping"}',
].join("\n") + "\n";
const replies = execFileSync(process.execPath, [server], { input, encoding: "utf8" })
  .trim()
  .split("\n")
  .map((line) => JSON.parse(line));
assert.deepEqual(replies.map((r) => r.id), [null, null, null, null, 1, "two", "after"]);
for (const bad of replies.slice(0, 6)) assert.equal(bad.error.code, -32600);
assert.deepEqual(replies[6], { jsonrpc: "2.0", id: "after", result: {} });
