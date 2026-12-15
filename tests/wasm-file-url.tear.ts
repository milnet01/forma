import { fileURLToPath } from "node:url";
import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta } from "../lib/index.mjs";

const url = new URL("../wasm/sculta.wasm", import.meta.url);
const sources = { path: fileURLToPath(url), url, href: url.href };
type Action = { op: keyof typeof sources };

const loader = host<undefined, Action, boolean>({
  open: () => undefined,
  async act(_, { op }) {
    try {
      return (await loadSculta(sources[op], { fresh: true })).spec().includes("Sculta-Pipe");
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") return false;
      throw error;
    }
  },
  close() {},
});

export default test<Action, undefined, { loader: typeof loader }>({
  id: "wasm-file-url",
  hosts: { loader },
  maxSteps: 1,
  choices: () => (["path", "url", "href"] as const).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.loader.send(a); },
  reply(_w, _event, loaded) { expect(loaded, "wasm-local-source").toEqual(true); },
});
