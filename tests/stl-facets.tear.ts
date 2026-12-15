import { choice, expect, host, test } from "@anomaly/tear/mbt";
import { loadSculta, type ScultaSession } from "../lib/index.mjs";

const vertices = ["vertex 0 0 0", "vertex 1 0 0", "vertex 0 1 0"];
const facet = (points: string[]) =>
  ["facet normal 0 0 1", "outer loop", ...points, "endloop", "endfacet"].join("\n");
const triangle = facet(vertices);
const cases = {
  valid: triangle,
  mixed: triangle.replace("facet", "FACET").replace("vertex", "Vertex"),
  split: facet(vertices.slice(0, 2)) + "\n" + facet(vertices.slice(2)),
  extra: facet([...vertices, "vertex 0 0 1"]),
  unclosed: triangle.replace("endfacet", ""),
  outside: vertices.join("\n"),
};
type Action = { op: keyof typeof cases };

const reader = host<ScultaSession, Action, string>({
  async open() { return (await loadSculta()).createSession(); },
  act(s, { op }) {
    s.insertAsset("panel.stl", Buffer.from("solid panel\n" + cases[op] + "\nendsolid panel\n"));
    try {
      // A single facet is an open surface. Only the ASCII structure is under test.
      const { parts: { p } } = s.eval('p = load("panel.stl")', { strict: false });
      return p.tris === 1 && p.verts === 3 ? "triangle" : "unexpected mesh";
    } catch (error) {
      if (String(error).includes("STL contained no valid triangles")) return "empty";
      if (/ASCII STL .*facet/i.test(String(error))) return "rejected";
      throw error;
    }
  },
  close: s => s.free(),
});

export default test<Action, undefined, { reader: typeof reader }>({
  id: "stl-facets",
  hosts: { reader },
  maxSteps: 1,
  choices: () => (Object.keys(cases) as Action["op"][]).map(op => choice<Action>({ op })),
  act(w, a) { w.hosts.reader.send(a); },
  reply(_w, { action: { op } }, result) {
    const valid = op === "valid" || op === "mixed";
    expect(result, "stl-" + op).toEqual(valid ? "triangle" : "rejected");
  },
});
