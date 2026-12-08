import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, writeFileSync, readFileSync, statSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { loadSculta, evalPipe, exportMesh, renderPng, drawSvg, getSpec, getSpecTopic } from "../lib/index.mjs";
import {
  loadSculta as loadEdgeSculta,
  evalPipe as evalEdgePipe,
  exportMesh as exportEdgeMesh,
  renderPng as renderEdgePng,
  drawSvg as drawEdgeSvg,
  getSpec as getEdgeSpec,
  getSpecTopic as getEdgeSpecTopic,
} from "../lib/edge.mjs";

const __dirname = dirname(fileURLToPath(import.meta.url));
const ROOT = join(__dirname, "..");
const tmp = mkdtempSync(join(tmpdir(), "sculta-npm-test-"));

function sceneNodeNames(path) {
  const glb = readFileSync(path);
  const doc = JSON.parse(glb.toString("utf8", 20, 20 + glb.readUInt32LE(12)));
  return doc.scenes[doc.scene].nodes.map((index) => doc.nodes[index].name).sort();
}

try {
  await import("./wasm_loader_retry.mjs");

  // 1. JS / WASM ESM Library API
  const specPipe = await getSpec();
  assert.ok(specPipe.includes("Sculta-Pipe"), "specPipe contains Sculta-Pipe");
  const gbnf = await getSpec({ gbnf: true });
  assert.ok(/root\s+::=/.test(gbnf), "gbnf contains root rule");
  const deformTopic = await getSpecTopic("deform");
  assert.ok(deformTopic.includes("solidify"), "specTopic(deform) includes solidify");

  const flangeCode = `
flange = box(4, 2, 0.4)
  | mat("brushed_steel", color=(0.55, 0.68, 0.85), metallic=0.9, roughness=0.25)
  | cut(cyl(0.5, 1.0))
  | cut(cyl(0.25, 1.0), at=[(-1.4,-0.5,0), (-1.4,0.5,0), (1.4,-0.5,0), (1.4,0.5,0)])
section(flange, 0.0)
`;
  const obs = await evalPipe(flangeCode, { strict: true });
  assert.equal(obs.ok, true);
  assert.ok(obs.text.includes("WT=ok") && obs.text.includes("NM=0"), obs.text);

  for (const fmt of ["glb", "step", "3mf", "stl", "obj"]) {
    const bytes = await exportMesh(flangeCode, fmt, { strict: true });
    assert.ok(bytes instanceof Uint8Array && bytes.length > 100, `export ${fmt} non-empty`);
  }
  const weldedPlate = "p=box(2,2,0.4) | subsurf(4,crease=true) | cut(cyl(0.3,1,segs=32))";
  const welded = await evalPipe(weldedPlate, { strict: true });
  const weldedInv = welded.parts.p;
  assert.equal(welded.ok, true, welded.text);
  assert.equal(weldedInv.watertight, true);
  assert.equal(weldedInv.non_manifold_edges, 0);
  assert.equal(weldedInv.non_manifold_verts, 0);
  assert.equal(weldedInv.boundary_edges, 0);
  assert.equal(weldedInv.genus, 1);
  assert.ok(weldedInv.volume > 0, welded.text);
  assert.deepEqual(
    await exportMesh(weldedPlate, "glb", { strict: true }),
    await exportMesh(weldedPlate, "glb", { strict: true }),
    "welded boolean exports must remain deterministic"
  );
  const nativeWeldCli = join(ROOT, "target", "release", process.platform === "win32" ? "sculta.exe" : "sculta");
  if (existsSync(nativeWeldCli)) {
    const native = JSON.parse(execFileSync(nativeWeldCli, ["eval", "--strict", "--json"], {
      input: weldedPlate, encoding: "utf8",
    }));
    assert.equal(native.ok, true);
    for (const key of ["verts", "faces", "genus", "watertight", "non_manifold_edges", "non_manifold_verts", "boundary_edges"]) {
      assert.equal(weldedInv[key], native.parts.p[key], `native/WASM welded plate ${key}`);
    }
    assert.ok(Math.abs(weldedInv.volume - native.parts.p.volume) < 1e-9);
  }

  const png = await renderPng(flangeCode, 256, { strict: true });
  assert.equal(png[0], 0x89);
  assert.equal(png[1], 0x50); // PNG signature
  const svg = await drawSvg(flangeCode, { strict: true });
  assert.ok(svg.includes("<svg") && svg.includes("SCULTA"), "valid SVG blueprint");

  // Stateful session + tx checkpoint/rollback
  const engine = await loadSculta();
  const s = engine.createSession();
  s.eval("a = box(2, 2, 2)", { strict: true });
  assert.ok(s.tx("checkpoint", "v1").includes("OK checkpoint"));
  s.eval("b = cyl(0.5, 4)", { strict: true });
  assert.ok(s.inspect().text.includes("parts=2"));
  for (const [options, name] of [[{}, "b"], [{ part: "a" }, "a"]]) {
    const bytes = Buffer.from(s.exportBytes("glb", options));
    const gltf = JSON.parse(bytes.toString("utf8", 20, 20 + bytes.readUInt32LE(12)));
    assert.equal(gltf.nodes[0].name, name, "GLB node uses the exported part name");
    assert.equal(gltf.meshes[0].name, name, "GLB mesh uses the exported part name");
  }
  assert.throws(() => s.exportSceneBytes("blend"), (error) => {
    const [message, supported] = error.message.split("(supported: ");
    assert.match(message, /unsupported scene export extension '\.blend'/);
    assert.equal(supported, ".glb, .obj, .stl, .3mf, .step, .stp, .png, .svg)");
    return true;
  });
  assert.ok(s.tx("rollback", "v1").includes("parts=1"));
  const glbMaxX = () => {
    const glb = Buffer.from(s.exportBytes("glb"));
    const doc = JSON.parse(glb.toString("utf8", 20, 20 + glb.readUInt32LE(12)));
    return doc.accessors[doc.meshes[0].primitives[0].attributes.POSITION].max[0];
  };
  const beforeSize = glbMaxX();
  const beforeUnitChange = s.syncStatus();
  assert.throws(() => s.eval("invalid(", { unit: "mm" }));
  assert.deepEqual(s.syncStatus(), beforeUnitChange);
  s.setUnit("mm");
  assert.equal(s.syncStatus().stale_export, true);
  const unitRevision = s.syncStatus().rev;
  s.setUnit("millimeters");
  assert.equal(s.syncStatus().rev, unitRevision);
  assert.ok(Math.abs(glbMaxX() / beforeSize - 0.001) < 1e-9);
  s.tx("undo");
  assert.equal(glbMaxX(), beforeSize);
  assert.doesNotMatch(s.inspect().text, /unit=mm/);
  s.eval("section(a,0)", { unit: "mm" });
  assert.match(s.inspect().text, /unit=mm/);
  s.tx("undo");
  assert.doesNotMatch(s.inspect().text, /unit=mm/);
  s.free();
  console.log("PASS 1/5: JS/WASM ESM API (GLB/STEP/3MF/STL/OBJ/PNG/SVG + stateful tx)");

  // 1b. Cloudflare Workers / Edge / Browser compatibility (zero node:* imports + WebAssembly.Module + Response + trap recovery)
  const edgeSrc = readFileSync(join(ROOT, "lib", "edge.mjs"), "utf-8");
  const workerdSrc = readFileSync(join(ROOT, "lib", "workerd.mjs"), "utf-8");
  const indexSrc = readFileSync(join(ROOT, "lib", "index.mjs"), "utf-8");
  assert.ok(!edgeSrc.includes("node:"), "lib/edge.mjs must contain zero node:* references");
  assert.ok(!workerdSrc.includes("node:"), "lib/workerd.mjs must contain zero node:* references");
  assert.ok(
    workerdSrc.includes("../wasm/sculta.wasm"),
    "lib/workerd.mjs must statically import ../wasm/sculta.wasm (ending in .wasm for Wrangler)"
  );
  assert.ok(
    !/^\s*import\s+.*["']node:/m.test(indexSrc),
    "lib/index.mjs must have zero top-level node:* imports"
  );

  const wasmBytes = readFileSync(join(ROOT, "wasm", "sculta.wasm"));
  const wasmModule = new WebAssembly.Module(wasmBytes);
  const edgeEngine1 = await loadEdgeSculta(wasmModule);
  const edgeEngine2 = await loadEdgeSculta(wasmModule);
  assert.equal(edgeEngine1, edgeEngine2, "WebAssembly.Module engine is cached");
  const edgeFresh = await loadEdgeSculta(wasmModule, { fresh: true });
  assert.notEqual(edgeFresh, edgeEngine1, "{ fresh: true } allocates a distinct WASM instance");

  const edgeObs = await evalEdgePipe(flangeCode, { wasm: wasmModule, strict: true });
  assert.equal(edgeObs.ok, true);
  assert.ok(edgeObs.text.includes("WT=ok") && edgeObs.text.includes("NM=0"), edgeObs.text);
  const edgeGlb = await exportEdgeMesh(flangeCode, "glb", { wasm: wasmModule, strict: true });
  assert.ok(edgeGlb instanceof Uint8Array && edgeGlb.length > 500, "edge GLB non-empty");
  const edgePng = await renderEdgePng(flangeCode, 128, { wasm: wasmModule, strict: true });
  assert.equal(edgePng[0], 0x89);
  assert.equal(edgePng[1], 0x50);
  const edgeSvg = await drawEdgeSvg(flangeCode, { wasm: wasmModule, strict: true });
  assert.ok(edgeSvg.includes("<svg"));
  assert.ok((await getEdgeSpec({ wasm: wasmModule })).includes("Sculta-Pipe"));
  assert.ok((await getEdgeSpecTopic("deform", { wasm: wasmModule })).includes("solidify"));

  const es = edgeEngine1.createSession();
  es.eval("a = box(1,1,1, z0=0)\nb = cyl(0.3, 2, z0=1)", { strict: true });
  const cleanLint = es.lint();
  assert.equal(cleanLint.clean, true, `expected clean lint, got ${JSON.stringify(cleanLint)}`);
  assert.equal(cleanLint.contacts.length, 1);
  assert.equal(cleanLint.contacts[0].kind, "FlushContact");
  es.eval("clash = box(1,1,1, at=(0.2,0,0.5))", { strict: true });
  const badLint = es.lint();
  assert.equal(badLint.clean, false);
  assert.ok(badLint.findings.some((f) => f.code === "PART_INTERSECTION"), JSON.stringify(badLint));
  const sceneGlb = es.exportSceneBytes();
  assert.ok(sceneGlb instanceof Uint8Array && sceneGlb.length > 200, "edge exportSceneBytes non-empty");
  es.free();

  // Browser Response + WebAssembly.Instance loading paths
  for (const contentType of ["application/wasm", "application/wasm; charset=utf-8", "Application/Wasm"]) {
    const response = new Response(wasmBytes, { headers: { "content-type": contentType } });
    const resEngine = await loadEdgeSculta(response, { fresh: true });
    const rs = resEngine.createSession();
    assert.equal(rs.eval("a = box(1,1,1)", { strict: true }).ok, true, contentType);
    rs.free();
  }

  const rawInstance = new WebAssembly.Instance(wasmModule, {});
  const instEngine = await loadSculta(rawInstance, { fresh: true });
  const is = instEngine.createSession();
  assert.equal(is.eval("a = cyl(0.5, 2)", { strict: true }).ok, true);
  is.free();

  // Trap recovery: WebAssembly.RuntimeError evicts cached engine cleanly
  const trapMod = new WebAssembly.Module(wasmBytes);
  const cachedBeforeTrap = await loadEdgeSculta(trapMod);
  cachedBeforeTrap.exports = {
    ...cachedBeforeTrap.exports,
    sculta_spec() {
      throw new WebAssembly.RuntimeError("unreachable");
    },
  };
  assert.throws(() => cachedBeforeTrap.spec(), WebAssembly.RuntimeError);
  const recoveredEngine = await loadEdgeSculta(trapMod);
  assert.notEqual(recoveredEngine, cachedBeforeTrap, "trapped WASM engine is evicted from cache");
  assert.ok(recoveredEngine.spec().includes("Sculta-Pipe"));
  console.log("PASS 2/5: Edge / Cloudflare Workers / Browser API (WebAssembly.Module, Response, trap recovery, zero node:*)");

  // 2. CLI bin/sculta.mjs
  const pkgVersion = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf-8")).version;
  const cli = join(ROOT, "bin", "sculta.mjs");
  const ver = execFileSync(process.execPath, [cli, "--version"], { encoding: "utf-8" }).trim();
  assert.equal(ver, `sculta ${pkgVersion}`, ver);

  const boxInput = { input: "p = box(1,1,1)\n", encoding: "utf-8" };
  const critique = execFileSync(process.execPath, [cli, "eval", "--critique", "--raw-box"], boxInput);
  assert.match(critique, /^lint\[INFO\|RAW_BOX\]: p: .+/m);
  const cleanCritique = execFileSync(process.execPath, [cli, "eval", "--critique"], boxInput);
  assert.doesNotMatch(cleanCritique, /lint/i);

  const cliGlb = join(tmp, "cli.glb");
  const cliPng = join(tmp, "cli.png");
  const cliSvg = join(tmp, "cli.svg");
  const cliOut = execFileSync(
    process.execPath,
    [cli, "eval", "--strict", "--out", cliGlb, "--render", cliPng, "--draw", cliSvg],
    { input: flangeCode, encoding: "utf-8" }
  );
  assert.ok(cliOut.includes("WT=ok") && cliOut.includes("NM=0"), cliOut);
  assert.ok(statSync(cliGlb).size > 500 && statSync(cliPng).size > 1000 && statSync(cliSvg).size > 500);

  // CLI --unit flag and unit-labeled SVG blueprints
  const mmSvg = join(tmp, "mm.svg");
  const mmOut = execFileSync(
    process.execPath,
    [cli, "eval", "--strict", "--unit", "mm", "--draw", mmSvg],
    { input: "p = box(100, 50, 20)\n", encoding: "utf-8" }
  );
  assert.ok(mmOut.includes("unit=mm"), mmOut);
  const mmSvgText = readFileSync(mmSvg, "utf-8");
  assert.ok(mmSvgText.includes("100.000 mm") && mmSvgText.includes("mm^3"), "SVG labels reflect --unit mm");

  // Multi-part CLI --scene parity (.glb/.obj/.3mf/.stl/.step + --render --view iso + --draw) and single-part NOTE
  const multiCode = `
    base = box(3, 3, 0.4, z0=0) | mat("wood", color=(0.25, 0.16, 0.10))
    steam = sphere(0.5, at=(0, 0, 1.2)) | mat("steam", color=(1, 1, 1), alpha=0.3, double_sided=true)
  `;
  const noSceneGlb = join(tmp, "no-scene.glb");
  const noSceneRun = await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [cli, "eval", "--out", noSceneGlb], {
      stdio: ["pipe", "pipe", "pipe"],
    });
    let out = "";
    let err = "";
    child.stdout.on("data", (d) => (out += d.toString()));
    child.stderr.on("data", (d) => (err += d.toString()));
    child.on("error", reject);
    child.on("close", (code) => resolve({ code, out, err }));
    child.stdin.write(multiCode);
    child.stdin.end();
  });
  assert.equal(noSceneRun.code, 0, noSceneRun.err);
  assert.ok(noSceneRun.err.includes("--scene"), `expected --scene hint on stderr, got: ${noSceneRun.err}`);

  const multiSceneObj = join(tmp, "multi-scene.obj");
  const multiSceneGlb = join(tmp, "multi-scene.glb");
  const multiScene3mf = join(tmp, "multi-scene.3mf");
  const multiSceneStl = join(tmp, "multi-scene.stl");
  const multiSceneStep = join(tmp, "multi-scene.step");
  const multiSceneIsoPng = join(tmp, "multi-scene-iso.png");
  const multiSceneSvg = join(tmp, "multi-scene.svg");
  execFileSync(
    process.execPath,
    [cli, "eval", "--scene", "--out", multiSceneObj, "--render", multiSceneIsoPng, "--view", "iso", "--draw", multiSceneSvg],
    { input: multiCode, encoding: "utf-8" }
  );
  const sceneObjText = readFileSync(multiSceneObj, "utf-8");
  assert.ok(sceneObjText.includes("o base") && sceneObjText.includes("o steam"), "CLI --scene .obj exports all parts");
  assert.ok(statSync(multiSceneIsoPng).size > 500 && statSync(multiSceneSvg).size > 500);
  for (const p of [multiSceneGlb, multiScene3mf, multiSceneStl, multiSceneStep]) {
    execFileSync(process.execPath, [cli, "eval", "--scene", "--out", p], {
      input: multiCode,
      encoding: "utf-8",
    });
    assert.ok(statSync(p).size > 200, `CLI --scene export empty: ${p}`);
  }
  assert.deepEqual(sceneNodeNames(multiSceneGlb), ["base", "steam"]);
  const helpText = execFileSync(process.execPath, [cli, "--help"], { encoding: "utf-8" });
  assert.ok(helpText.includes("KEY OPTIONS:") && helpText.includes("--scene"), "CLI --help explains --scene");

  // Unknown CLI flags exit with status 2 (usage error)
  let badFlagCode = 0;
  try {
    execFileSync(process.execPath, [cli, "eval", "--bogus-flag"], { input: "p = box(1,1,1)\n", stdio: "pipe" });
  } catch (err) {
    badFlagCode = err.status;
  }
  assert.equal(badFlagCode, 2, "unknown flag must exit with code 2");

  // An invalid unit is discovered after stdin has been read and the WASM session opened.
  const invalidUnit = spawnSync(process.execPath, [cli, "eval", "--json", "--unit", "invalid", "-"], {
    input: "a = box(1,1,1)\n", encoding: "utf-8",
  });
  assert.equal(invalidUnit.status, 2, invalidUnit.stderr);
  assert.match(invalidUnit.stderr, /^ERR: .*invalid/m);
  assert.equal(invalidUnit.stdout, "", "usage errors are diagnostics on stderr even with --json");

  // Input I/O failures are operational errors, just like export I/O failures.
  const missingScript = join(tmp, "missing.sculta");
  for (const command of ["eval", "lint"]) {
    const missingJson = spawnSync(process.execPath, [cli, command, "--json", missingScript], {
      encoding: "utf-8",
    });
    assert.equal(missingJson.status, 1, missingJson.stderr);
    assert.equal(missingJson.stderr, "");
    const failure = JSON.parse(missingJson.stdout);
    assert.equal(failure.ok, false);
    assert.match(failure.error, /ENOENT.*missing\.sculta/u);
  }
  const missingText = spawnSync(process.execPath, [cli, "eval", missingScript], {
    encoding: "utf-8",
  });
  assert.equal(missingText.status, 1);
  assert.equal(missingText.stdout, "");
  assert.match(missingText.stderr, /^ERR: ENOENT.*missing\.sculta/mu);

  // Issue #306: docs/agent-setup.md smoke test (including features(flange)) works on WASM CLI
  const setupSmoke = spawnSync(process.execPath, [cli, "eval", "--strict", "-"], {
    input: [
      "flange = box(4, 2, 0.4)",
      '  | mat("steel", color=(0.55, 0.68, 0.85), metallic=0.9, roughness=0.25)',
      "  | cut(cyl(0.5, 1))",
      "  | cut(cyl(0.25, 1), at=[(-1.4,-0.5,0), (-1.4,0.5,0), (1.4,-0.5,0), (1.4,0.5,0)])",
      "section(flange, 0.0)",
      "features(flange)",
      "",
    ].join("\n"),
    encoding: "utf-8",
  });
  assert.equal(setupSmoke.status, 0, setupSmoke.stderr);
  assert.ok(
    setupSmoke.stdout.includes("WT=ok") &&
      setupSmoke.stdout.includes("g=5") &&
      setupSmoke.stdout.includes("loops=6") &&
      setupSmoke.stdout.includes("planes(6):") &&
      setupSmoke.stdout.includes("cylinders(5):"),
    setupSmoke.stdout
  );

  // Issue #84: strict invariant violation exits with status 3 (while syntax error exits 1)
  let strictFailCode = 0;
  try {
    execFileSync(process.execPath, [cli, "eval", "--strict", "-"], { input: "a = torus(0.5, 1)\n", stdio: "pipe" });
  } catch (err) {
    strictFailCode = err.status;
  }
  assert.equal(strictFailCode, 3, "strict invariant violation must exit with code 3");

  const strictJson = spawnSync(process.execPath, [cli, "eval", "--strict", "--json", "-"], {
    input: "a = torus(0.5, 1)\n", encoding: "utf-8",
  });
  assert.equal(strictJson.status, 3, strictJson.stderr);
  const strictError = JSON.parse(strictJson.stdout);
  assert.equal(strictError.ok, false);
  assert.match(strictError.error, /invariant violation/);

  let syntaxErrCode = 0;
  try {
    execFileSync(process.execPath, [cli, "eval", "--strict", "-"], { input: "a = box(1,\n", stdio: "pipe" });
  } catch (err) {
    syntaxErrCode = err.status;
  }
  assert.equal(syntaxErrCode, 1, "syntax error must exit with code 1");

  // pow's last bit can differ between native and WASM, so rand rejects such a value instead of moving
  // the part: 2^1.5 is not whole, and 3^33.2 is whole on both targets but a different number and beyond 2^32.
  // crates/sculta-lang/tests/expression_maths.rs pins the same text on native.
  for (const expr of ["pow(2,1.5)", "pow(3,33.2)"]) {
    let randErr = "";
    try {
      execFileSync(process.execPath, [cli, "eval", "--strict", "-"], {
        input: `_p = box(0.05,0.05,0.05)\ninst(_p, at=[(rand(${expr}),0,0)], name="sample")\n`,
        stdio: "pipe",
      });
    } catch (err) {
      randErr = String(err.stderr);
    }
    assert.equal(
      randErr.trim(),
      "ERR: line 2: rand(): i must be a whole number from -2^32 to 2^32, such as a loop index or a literal seed",
      `rand(${expr}) must fail the same way on every target`
    );
  }

  // --render always writes PNG and --draw always writes SVG: a path with another extension exits 2 and writes nothing
  for (const [args, msg, file] of [
    [["eval", "--render", join(tmp, "shot.jpg")], "--render expects a .png path", "shot.jpg"],
    [["eval", "--draw", join(tmp, "sheet.png")], "--draw expects a .svg path", "sheet.png"],
    [["render", "--out", join(tmp, "r.jpg")], "--out expects a .png path", "r.jpg"],
    [["draw", "--out", join(tmp, "d.png")], "--out expects a .svg path", "d.png"],
  ]) {
    let code = 0;
    let stderr = "";
    try {
      execFileSync(process.execPath, [cli, ...args, "-"], { input: "a = box(1, 1, 1)\n", stdio: "pipe" });
    } catch (err) {
      code = err.status;
      stderr = String(err.stderr);
    }
    assert.equal(code, 2, `${args.join(" ")} must exit with code 2`);
    assert.ok(stderr.includes(msg), `${args.join(" ")}: ${stderr}`);
    assert.throws(() => statSync(join(tmp, file)), `${args.join(" ")} must not write ${file}`);
  }

  // Issue #58: --scene renders & draws all named parts, and --view selects single-angle camera
  const twoPartCode = "a = box(1, 1, 1)\nb = sphere(0.5) | move(3, 0, 0)\n";
  const singlePng = join(tmp, "single.png");
  const singleSvg = join(tmp, "single.svg");
  const scenePng = join(tmp, "scene.png");
  const sceneIsoPng = join(tmp, "scene-iso.png");
  const sceneSvg = join(tmp, "scene.svg");
  execFileSync(
    process.execPath,
    [cli, "eval", "--strict", "--render", singlePng, "--draw", singleSvg],
    { input: twoPartCode, encoding: "utf-8" }
  );
  execFileSync(
    process.execPath,
    [cli, "eval", "--strict", "--scene", "--render", scenePng, "--draw", sceneSvg],
    { input: twoPartCode, encoding: "utf-8" }
  );
  execFileSync(
    process.execPath,
    [cli, "render", "--scene", "--size", "256", "--view", "iso", "--out", sceneIsoPng],
    { input: twoPartCode, encoding: "utf-8" }
  );
  const singleSvgText = readFileSync(singleSvg, "utf-8");
  const sceneSvgText = readFileSync(sceneSvg, "utf-8");
  assert.ok(singleSvgText.includes("1.000 m"), "single-part SVG should span only sphere (1.000 m)");
  assert.ok(sceneSvgText.includes("4.000 m"), "scene SVG must span both box and shifted sphere (4.000 m)");
  const singlePngBytes = readFileSync(singlePng);
  const scenePngBytes = readFileSync(scenePng);
  const sceneIsoBytes = readFileSync(sceneIsoPng);
  assert.ok(!singlePngBytes.equals(scenePngBytes), "--scene --render PNG must differ from single-part PNG");
  assert.equal(sceneIsoBytes[0], 0x89);
  assert.equal(sceneIsoBytes[1], 0x50);
  const topViewBytes = await renderPng(twoPartCode, 128, { scene: true, view: "top", strict: true });
  assert.equal(topViewBytes[0], 0x89);
  assert.equal(topViewBytes[1], 0x50);
  console.log("PASS 3/5: CLI bin/sculta.mjs (eval --strict, --unit mm, --scene, --view, exit codes, .glb/.png/.svg)");

  // 3. Test every recipe inside SKILL.md via npm WASM CLI + verify packaged docs/llms.txt links (#102, #103)
  const skillMd = readFileSync(join(ROOT, "SKILL.md"), "utf-8");
  const recipes = [...skillMd.matchAll(/```sculta\r?\n([\s\S]*?)\r?\n```/g)].map((m) => m[1]);
  assert.equal(recipes.length, 5, "SKILL.md has 5 recipes");
  const docsReadme = readFileSync(join(ROOT, "docs", "README.md"), "utf-8");
  assert.ok(docsReadme.includes("five smoke-tested `Sculta-Pipe` recipes"), "docs/README.md recipe count matches SKILL.md");
  const pkgJson = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf-8"));
  assert.ok(pkgJson.files.includes("docs/"), "package.json files must include docs/ so llms.txt links resolve");
  const llmsTxt = readFileSync(join(ROOT, "llms.txt"), "utf-8");
  const docsLinks = [...llmsTxt.matchAll(/\]\((docs\/[^)]+)\)/g)].map((m) => m[1]);
  assert.ok(docsLinks.length >= 6, "llms.txt links docs/ pages");
  for (const rel of docsLinks) {
    assert.ok(statSync(join(ROOT, rel)).isFile(), `llms.txt link target missing: ${rel}`);
  }
  for (let i = 0; i < recipes.length; i++) {
    const out = execFileSync(process.execPath, [cli, "eval", "--strict"], {
      input: recipes[i],
      encoding: "utf-8",
    });
    assert.ok(out.includes("WT=ok") && out.includes("NM=0"), `SKILL.md recipe ${i + 1} failed: ${out}`);
  }
  console.log(`PASS 4/5: SKILL.md (${recipes.length}/${recipes.length} recipes verified on WASM CLI)`);

  // 4. MCP stdio server bin/sculta-mcp.mjs (full native parity: fused eval+out, batch paths[], view, inspect(part), delta-first, staleness, --log)
  const mcpGlb = join(tmp, "mcp.glb");
  const mcpSceneGlb = join(tmp, "mcp-scene.glb");
  const mcpPng = join(tmp, "nested", "mcp.png");
  const mcpIsoPng = join(tmp, "mcp-iso.png");
  const mcpSvg = join(tmp, "mcp-scene.svg");
  const mcpLog = join(tmp, "mcp-session.jsonl");
  const requests = [
    { jsonrpc: "2.0", id: 1, method: "initialize", params: {} },
    { jsonrpc: "2.0", id: 2, method: "tools/list", params: {} },
    {
      jsonrpc: "2.0",
      id: 3,
      method: "tools/call",
      params: {
        name: "eval",
        arguments: {
          code: "p0 = box(2,2,1) | bevel(vertical, 0.2)\np1 = box(1,1,1, at=(4,0,0))\np2 = cyl(0.5, 1, at=(8,0,0))",
          strict: true,
          out: [mcpIsoPng, mcpSceneGlb, mcpSvg],
          scene: true,
          size: 128,
          view: "iso",
        },
      },
    },
    { jsonrpc: "2.0", id: 4, method: "tools/call", params: { name: "inspect", arguments: { topic: "deform" } } },
    { jsonrpc: "2.0", id: 5, method: "tools/call", params: { name: "inspect", arguments: { part: "p2" } } },
    { jsonrpc: "2.0", id: 6, method: "tools/call", params: { name: "tx", arguments: { action: "checkpoint", tag: "base" } } },
    { jsonrpc: "2.0", id: 7, method: "tools/call", params: { name: "eval", arguments: { code: "p1 = p1 | bevel(vertical, 0.1)", strict: true } } },
    { jsonrpc: "2.0", id: 8, method: "tools/call", params: { name: "export", arguments: { paths: [mcpGlb, mcpPng], size: 256, view: "front" } } },
    { jsonrpc: "2.0", id: 9, method: "tools/call", params: { name: "inspect", arguments: { lint: true } } },
    { jsonrpc: "2.0", id: 10, method: "tools/call", params: { name: "eval", arguments: { code: "clash = box(2,2,2, at=(0.5,0,0))" } } },
    { jsonrpc: "2.0", id: 11, method: "tools/call", params: { name: "eval", arguments: { code: "bad = box(1,1,1) | solidify()" } } },
    { jsonrpc: "2.0", id: 12, method: "tools/call", params: { name: "eval", arguments: { code: "extra = box(1,1,1, at=(12,0,0))", out: [join(tmp, "bad.xyz")], scene: true } } },
    { jsonrpc: "2.0", id: 13, method: "tools/call", params: { name: "eval", arguments: { code: "tiny = box(0.012,0.01,0.008)", out: [join(tmp, "tiny.glb")] } } },
  ];
  const mcpResponses = await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [join(ROOT, "bin", "sculta-mcp.mjs"), "--log", mcpLog], {
      stdio: ["pipe", "pipe", "pipe"],
    });
    let out = "";
    let err = "";
    child.stdout.on("data", (d) => (out += d.toString()));
    child.stderr.on("data", (d) => (err += d.toString()));
    child.on("error", reject);
    child.on("close", (code) => {
      if (code !== 0) return reject(new Error(`MCP exited ${code}: ${err}`));
      resolve(out.trim().split("\n").map((l) => JSON.parse(l)));
    });
    child.stdin.write(requests.map((r) => JSON.stringify(r)).join("\n") + "\n");
    child.stdin.end();
  });

  assert.equal(mcpResponses.length, requests.length);
  assert.equal(mcpResponses[1].result.tools.length, 4);
  assert.equal(mcpResponses[1].result.tools[0].inputSchema.properties.part.type, "string");
  const inspectTool = mcpResponses[1].result.tools.find((t) => t.name === "inspect");
  assert.ok(
    inspectTool.inputSchema.properties.topic.enum.includes("normals"),
    `inspect topic enum must advertise normals: ${JSON.stringify(inspectTool.inputSchema.properties.topic.enum)}`
  );
  for (let i = 2; i <= 9; i++) {
    assert.equal(
      mcpResponses[i].result.isError,
      false,
      `MCP tool call ${i} unexpectedly errored: ${JSON.stringify(mcpResponses[i])}`
    );
  }
  // Fused eval + out[] returned text + inline iso PNG (and 0 lint tokens on clean scene)
  assert.ok(mcpResponses[2].result.content[0].text.includes("WT=ok"));
  assert.ok(!mcpResponses[2].result.content[0].text.includes("lint["));
  assert.ok(mcpResponses[2].result.content[0].text.includes("scene iso preview"));
  assert.equal(mcpResponses[2].result.content.length, 2);
  assert.equal(mcpResponses[2].result.content[1].type, "image");
  assert.ok(mcpResponses[3].result.content[0].text.includes("solidify"));
  // Single-part drill-down omits p0/p1, reports sync status, and includes compiled CAD features
  const partText = mcpResponses[4].result.content[0].text;
  assert.ok(partText.includes("- p2:") && !partText.includes("- p0:") && partText.includes("sync: rev=r1"), partText);
  assert.ok(partText.includes("features(p2):") && partText.includes("boss axis=+z r=0.500") && partText.includes("wall_p01="), partText);
  // Delta-first incremental eval collapses unchanged p0, p2 and reports stale render/export
  const incText = mcpResponses[6].result.content[0].text;
  assert.ok(incText.includes("unchanged(2): p0, p2 (all WT=ok)"), incText);
  assert.ok(incText.includes("sync: rev=r2 render=r1(stale) export=r1(stale)"), incText);
  // Batched export(paths[]) auto-creates nested dirs, returns inline front PNG, and warns about single-part multi-part export
  const pngContent = mcpResponses[7].result.content;
  assert.equal(pngContent.length, 2, "PNG export must return text + inline MCP image block");
  assert.ok(pngContent[0].text.includes("NOTE: exported last part 'p1' only (parts=3); pass scene=true for all parts"), pngContent[0].text);
  assert.equal(pngContent[1].type, "image");
  assert.equal(pngContent[1].mimeType, "image/png");
  assert.deepEqual(sceneNodeNames(mcpSceneGlb), ["p0", "p1", "p2"]);
  assert.ok(Buffer.from(pngContent[1].data, "base64").subarray(0, 4).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47])));
  assert.ok(statSync(mcpGlb).size > 200 && statSync(mcpSceneGlb).size > 200 && statSync(mcpPng).size > 1000 && statSync(mcpIsoPng).size > 1000 && statSync(mcpSvg).size > 500);
  // Verify MCP inspect({ lint: true }) reports clean lint
  const lintText = mcpResponses[8].result.content[0].text;
  assert.ok(lintText.includes("OK lint: 0 findings"), lintText);
  // Verify auto-critique piggybacks onto MCP eval when an intersection is introduced
  const clashText = mcpResponses[9].result.content[0].text;
  assert.ok(clashText.includes("lint[WARN|PART_INTERSECTION]"), clashText);
  // Verify progressive-topic op error includes inline usage hint
  assert.equal(mcpResponses[10].result.isError, true);
  assert.ok(mcpResponses[10].result.content[0].text.includes("(usage: solidify(t, offset=-1.0, open_top=false))"), mcpResponses[10].result.content[0].text);
  // Verify partial eval(out=[...]) export failure preserves obs.text and reports committed revision
  assert.equal(mcpResponses[11].result.isError, true);
  const partialText = mcpResponses[11].result.content[0].text;
  assert.ok(partialText.includes("- extra:") && partialText.includes("failed after eval succeeded (scene at r"), partialText);
  assert.match(mcpResponses[12].result.content[0].text, /OK exported [^\n]+ vol=9\.60e-7/);
  // Verify JSONL session journal
  const journal = readFileSync(mcpLog, "utf-8").trim().split("\n").map((l) => JSON.parse(l));
  assert.equal(journal.length, 11);
  assert.equal(journal[0].rec, "r1");
  assert.equal(journal[4].stale_render, true);
  assert.equal(journal[5].stale_render, false);

  // Verify DAG provenance (zero false-positive auto-lint), text3d, --scene helper note, and native parity
  const parityCode = [
    "raw = box(4, 2, 0.5)",
    "bev = raw | bevel(vertical, 0.2, segs=2)",
    "wall = box(4, 0.4, 2, z0=0)",
    "bracket = bev | add(wall)",
    'lbl = text3d("OK", height=0.8, depth=0.1) | move(6, 0, 0)',
  ].join("\n");
  const parityOut = join(tmp, "parity-scene.glb");
  const parityReqs = [
    { jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: "parity", version: "1.0" } } },
    { jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "eval", arguments: { code: parityCode, strict: true, out: [parityOut], scene: true } } },
    { jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "eval", arguments: { code: "clash = box(2, 2, 2, at=(0, 0, 0))", strict: true } } },
  ];
  const runMcpServer = (cmd, argv) =>
    new Promise((resolve, reject) => {
      const child = spawn(cmd, argv, { stdio: ["pipe", "pipe", "pipe"] });
      let out = "";
      let err = "";
      child.stdout.on("data", (d) => (out += d.toString()));
      child.stderr.on("data", (d) => (err += d.toString()));
      child.on("error", reject);
      child.on("close", (code) => {
        if (code !== 0) return reject(new Error(`${cmd} exited ${code}: ${err}`));
        resolve(out.trim().split("\n").map((l) => JSON.parse(l)));
      });
      child.stdin.write(parityReqs.map((r) => JSON.stringify(r)).join("\n") + "\n");
      child.stdin.end();
    });

  const wasmParity = await runMcpServer(process.execPath, [join(ROOT, "bin", "sculta-mcp.mjs")]);
  const w1 = wasmParity[1].result.content[0].text;
  assert.ok(!w1.includes("lint["), `expected 0 auto-lint warnings on clean DAG+text3d scene, got:\n${w1}`);
  assert.ok(w1.includes("note: scene includes") && w1.includes("consumed helper"), `expected --scene helper note, got:\n${w1}`);
  const w2 = wasmParity[2].result.content[0].text;
  assert.ok(w2.includes("lint[WARN|PART_INTERSECTION]"), `expected auto-lint clash, got:\n${w2}`);

  const nativeMcp = join(ROOT, "target", "release", "sculta-mcp");
  if (existsSync(nativeMcp)) {
    const nativeParity = await runMcpServer(nativeMcp, []);
    const n1 = nativeParity[1].result.content[0].text;
    const n2 = nativeParity[2].result.content[0].text;
    assert.ok(!n1.includes("lint["), `native mismatch:\n${n1}`);
    assert.ok(n1.includes("note: scene includes") && n1.includes("consumed helper"), `native missing helper note:\n${n1}`);
    assert.ok(n2.includes("lint[WARN|PART_INTERSECTION]"), `native missing clash:\n${n2}`);
  }
  // Issue #144, #168, #171: tagless rollback, stale render preserved on PNG write error, clamped preview size text
  const mcpRegDir = join(tmp, "mcp-regressions");
  mkdirSync(mcpRegDir, { recursive: true });
  const regOldPng = join(mcpRegDir, "original.png");
  const regBlockedPng = join(mcpRegDir, "nested", "revised.png");
  mkdirSync(regBlockedPng, { recursive: true }); // directory blocks writeFile with EISDIR
  const regGlb = join(mcpRegDir, "revised.glb");
  const regClampedPng = join(mcpRegDir, "clamped.png");
  const regControlPng = join(mcpRegDir, "control.png");
  const regReqs = [
    { jsonrpc: "2.0", id: 1, method: "initialize", params: {} },
    // #168 step 1: initial eval + PNG render at r1
    { jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "eval", arguments: { code: 'units("mm")\nshim = box(12, 8, 2)', out: [regOldPng] } } },
    // #168 step 2: edit at r2 with GLB ok + blocked PNG write (EISDIR)
    { jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "eval", arguments: { code: "shim = box(17, 8, 2)", out: [regGlb, regBlockedPng] } } },
    // #168 step 3: both inspect modes must report render=r1(stale) export=r2(ok)
    { jsonrpc: "2.0", id: 4, method: "tools/call", params: { name: "inspect", arguments: {} } },
    { jsonrpc: "2.0", id: 5, method: "tools/call", params: { name: "inspect", arguments: { part: "shim" } } },
    // #171: size=96 clamps to 128x128 in both text and PNG IHDR; size=192 stays 192x192
    { jsonrpc: "2.0", id: 6, method: "tools/call", params: { name: "export", arguments: { paths: [regClampedPng], scene: true, view: "top", size: 96 } } },
    { jsonrpc: "2.0", id: 7, method: "tools/call", params: { name: "export", arguments: { paths: [regControlPng], scene: true, view: "top", size: 192 } } },
    // #144: tx rollback without tag restores latest named checkpoint ("before")
    { jsonrpc: "2.0", id: 8, method: "tools/call", params: { name: "tx", arguments: { action: "checkpoint", tag: "before" } } },
    { jsonrpc: "2.0", id: 9, method: "tools/call", params: { name: "eval", arguments: { code: "extra = sphere(3)" } } },
    { jsonrpc: "2.0", id: 10, method: "tools/call", params: { name: "tx", arguments: { action: "rollback" } } },
  ];
  const regResps = await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [join(ROOT, "bin", "sculta-mcp.mjs")], {
      stdio: ["pipe", "pipe", "pipe"],
    });
    let out = "";
    let err = "";
    child.stdout.on("data", (d) => (out += d.toString()));
    child.stderr.on("data", (d) => (err += d.toString()));
    child.on("error", reject);
    child.on("close", (code) => {
      if (code !== 0) return reject(new Error(`MCP reg exited ${code}: ${err}`));
      resolve(out.trim().split("\n").map((l) => JSON.parse(l)));
    });
    child.stdin.write(regReqs.map((r) => JSON.stringify(r)).join("\n") + "\n");
    child.stdin.end();
  });
  assert.equal(regResps[1].result.isError, false, JSON.stringify(regResps[1]));
  assert.equal(regResps[2].result.isError, true, "blocked PNG write must error");
  assert.ok(readFileSync(regGlb).subarray(0, 4).equals(Buffer.from("glTF")), "GLB persisted before PNG failure");
  assert.ok(
    regResps[3].result.content[0].text.includes("sync: rev=r2 render=r1(stale) export=r2(ok)"),
    regResps[3].result.content[0].text
  );
  assert.ok(
    regResps[4].result.content[0].text.includes("sync: rev=r2 render=r1(stale) export=r2(ok)"),
    regResps[4].result.content[0].text
  );
  const clampedPngBuf = readFileSync(regClampedPng);
  assert.equal(clampedPngBuf.readUInt32BE(16), 128);
  assert.equal(clampedPngBuf.readUInt32BE(20), 128);
  assert.ok(
    regResps[5].result.content[0].text.includes("OK rendered 128x128 scene top preview"),
    regResps[5].result.content[0].text
  );
  const controlPngBuf = readFileSync(regControlPng);
  assert.equal(controlPngBuf.readUInt32BE(16), 192);
  assert.equal(controlPngBuf.readUInt32BE(20), 192);
  assert.ok(
    regResps[6].result.content[0].text.includes("OK rendered 192x192 scene top preview"),
    regResps[6].result.content[0].text
  );
  assert.equal(regResps[9].result.isError, false, JSON.stringify(regResps[9]));
  assert.ok(
    regResps[9].result.content[0].text.includes("OK rolled back to 'before'") &&
      regResps[9].result.content[0].text.includes("parts=1"),
    regResps[9].result.content[0].text
  );
  console.log("PASS 5/5: MCP stdio server bin/sculta-mcp.mjs (fused eval+out, auto-lint, DAG provenance, inline hints, batch paths[], view, inspect(part+features), delta-first, staleness, --log, native parity, #144/#168/#171)");

  // 6. Opt-in --root confinement: refuse writes/loads outside the root (all-or-nothing), follow symlinks (including dangling)
  const rootDir = join(tmp, "root");
  const outsideDir = join(tmp, "outside");
  mkdirSync(rootDir, { recursive: true });
  mkdirSync(outsideDir, { recursive: true });
  symlinkSync(outsideDir, join(rootDir, "link"));
  symlinkSync(join(outsideDir, "dangling-target.stl"), join(rootDir, "dangling.stl"));
  const rootReqs = [
    { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "eval", arguments: { code: "r = box(1,1,1)", out: [join(rootDir, "in.stl"), join(outsideDir, "out.stl")] } } },
    { jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "export", arguments: { path: join(rootDir, "link", "via-link.stl") } } },
    { jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "export", arguments: { path: rootDir + "/../outside/dotdot.stl" } } },
    { jsonrpc: "2.0", id: 4, method: "tools/call", params: { name: "eval", arguments: { code: `l = load("${join(outsideDir, "t.obj")}")` } } },
    { jsonrpc: "2.0", id: 5, method: "tools/call", params: { name: "export", arguments: { path: join(rootDir, "dangling.stl") } } },
    { jsonrpc: "2.0", id: 6, method: "tools/call", params: { name: "export", arguments: { paths: [join(rootDir, "nested", "ok.glb")] } } },
  ];
  const rootResponses = await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [join(ROOT, "bin", "sculta-mcp.mjs"), "--root", rootDir], {
      stdio: ["pipe", "pipe", "pipe"],
    });
    let out = "";
    let err = "";
    child.stdout.on("data", (d) => (out += d.toString()));
    child.stderr.on("data", (d) => (err += d.toString()));
    child.on("error", reject);
    child.on("close", (code) => {
      if (code !== 0) return reject(new Error(`MCP --root exited ${code}: ${err}`));
      resolve(out.trim().split("\n").map((l) => JSON.parse(l)));
    });
    child.stdin.write(rootReqs.map((r) => JSON.stringify(r)).join("\n") + "\n");
    child.stdin.end();
  });
  for (const i of [0, 1, 2, 3, 4]) {
    assert.equal(rootResponses[i].result.isError, true, rootResponses[i].result.content[0].text);
    assert.ok(rootResponses[i].result.content[0].text.includes("outside the allowed --root"), rootResponses[i].result.content[0].text);
  }
  assert.equal(existsSync(join(rootDir, "in.stl")), false, "mixed in/out request must write nothing");
  assert.equal(existsSync(join(outsideDir, "via-link.stl")), false);
  assert.equal(existsSync(join(outsideDir, "dangling-target.stl")), false);
  assert.equal(rootResponses[5].result.isError, true); // scene empty after refused eval, but path accepted
  assert.ok(rootResponses[5].result.content[0].text.includes("no parts"), rootResponses[5].result.content[0].text);
  console.log("PASS 6/6: MCP --root confinement (writes, symlinks, dangling symlinks, '..', load())");

  // 7. --root values the native server refuses with exit 2: a blank, a bare flag, a missing
  // folder, and a SCULTA_MCP_ROOT that names no folder. Each used to start the server with
  // no limit at all.
  const badRoots = [
    [["--root", ""], {}, "--root '' is not a folder"],
    [["--root="], {}, "--root '' is not a folder"],
    [["--root"], {}, "--root needs a folder"],
    [["--root", join(tmp, "no-such-folder")], {}, "no-such-folder' is not a folder"],
    [[], { SCULTA_MCP_ROOT: delimiter }, "--root '' is not a folder"],
  ];
  for (const [args, env, message] of badRoots) {
    const run = spawnSync(process.execPath, [join(ROOT, "bin", "sculta-mcp.mjs"), ...args], {
      input: "",
      env: { ...process.env, ...env },
      encoding: "utf-8",
    });
    assert.equal(run.status, 2, `bad root ${JSON.stringify([args, env])} must exit 2, got ${run.status}: ${run.stderr}`);
    assert.ok(run.stderr.includes(message), `bad root ${JSON.stringify([args, env])}: ${run.stderr}`);
  }
  // A ".." after a missing folder is refused, not collapsed on paper (it would skip a symlink).
  const dotdotReq = { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "export", arguments: { path: rootDir + "/missing/../x.stl" } } };
  const dotdotRun = spawnSync(process.execPath, [join(ROOT, "bin", "sculta-mcp.mjs"), "--root", rootDir], {
    input: JSON.stringify(dotdotReq) + "\n",
    encoding: "utf-8",
  });
  const dotdotText = JSON.parse(dotdotRun.stdout.trim()).result.content[0].text;
  assert.ok(dotdotText.includes("outside the allowed --root"), dotdotText);
  // A .blend goes where the root check said it would: root/deep links to root/x/y/z, so
  // root/deep/../../newdir is root/x/newdir on disk, not tmp/newdir as read on paper.
  // A stand-in Blender logs its arguments and copies the .glb after "--" to the .blend after it.
  mkdirSync(join(rootDir, "x", "y", "z"), { recursive: true });
  symlinkSync(join(rootDir, "x", "y", "z"), join(rootDir, "deep"));
  const fakeBlender = join(tmp, "fake-blender.cjs");
  writeFileSync(
    fakeBlender,
    "#!/usr/bin/env node\nconst fs = require(\"fs\");\nconst args = process.argv.slice(2);\nconst [glb, out] = args.slice(args.indexOf(\"--\") + 1);\n" +
      "fs.writeFileSync(__filename + \".json\", JSON.stringify({ args, dirMode: fs.statSync(require(\"path\").dirname(glb)).mode & 0o777, fileMode: fs.statSync(glb).mode & 0o777 }));\n" +
      "if (out.endsWith(\"fail.blend\")) process.exit(1);\nfs.copyFileSync(glb, out);\n",
    { mode: 0o755 }
  );
  const blendReqs = [
    { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "eval", arguments: { code: "r = box(1,1,1)" } } },
    { jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "export", arguments: { path: rootDir + "/deep/../../newdir/b.blend" } } },
    // root/link/.. is tmp on disk, though it reads as root on paper.
    { jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "export", arguments: { path: rootDir + "/link/../escape.stl" } } },
  ];
  const blendRun = spawnSync(process.execPath, [join(ROOT, "bin", "sculta-mcp.mjs"), "--root", rootDir], {
    input: blendReqs.map((r) => JSON.stringify(r)).join("\n") + "\n",
    env: { ...process.env, BLENDER_BIN: fakeBlender },
    encoding: "utf-8",
  });
  const [, blendResp, escapeResp] = blendRun.stdout.trim().split("\n").map((l) => JSON.parse(l));
  const blendText = blendResp.result.content[0].text;
  const escapeText = escapeResp.result.content[0].text;
  assert.ok(escapeText.includes("outside the allowed --root"), escapeText);
  assert.equal(existsSync(join(tmp, "escape.stl")), false, escapeText);
  assert.equal(existsSync(join(tmp, "newdir")), false, `.blend export left the root: ${blendText}`);
  assert.ok(existsSync(join(rootDir, "x", "newdir", "b.blend")), blendText);
  // The bridge passes paths as arguments, never inside the Python code, and its temp .glb sits
  // in a private folder that is gone afterwards.
  const bridge = JSON.parse(readFileSync(fakeBlender + ".json", "utf-8"));
  const [glbArg, outArg] = bridge.args.slice(bridge.args.indexOf("--") + 1);
  assert.ok(outArg.endsWith(join("x", "newdir", "b.blend")), JSON.stringify(bridge.args));
  assert.ok(!bridge.args[3].includes(glbArg) && !bridge.args[3].includes("b.blend"), bridge.args[3]);
  assert.notEqual(dirname(glbArg), tmpdir(), "temp .glb not in its own folder");
  assert.equal(existsSync(dirname(glbArg)), false, "temp folder left behind");
  if (process.platform !== "win32") {
    assert.equal(bridge.dirMode, 0o700, "temp folder mode");
    assert.equal(bridge.fileMode, 0o600, "temp .glb mode");
  }
  // A failing Blender still leaves no temp folder behind.
  const failReqs = [blendReqs[0], { jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "export", arguments: { path: rootDir + "/fail.blend" } } }];
  const failRun = spawnSync(process.execPath, [join(ROOT, "bin", "sculta-mcp.mjs"), "--root", rootDir], {
    input: failReqs.map((r) => JSON.stringify(r)).join("\n") + "\n",
    env: { ...process.env, BLENDER_BIN: fakeBlender },
    encoding: "utf-8",
  });
  const failText = JSON.parse(failRun.stdout.trim().split("\n")[1]).result.content[0].text;
  assert.ok(failText.includes("export failed"), failText);
  const failGlb = JSON.parse(readFileSync(fakeBlender + ".json", "utf-8")).args.at(-2);
  assert.notEqual(dirname(failGlb), dirname(glbArg), "each run gets a new temp folder");
  assert.equal(existsSync(dirname(failGlb)), false, "temp folder left behind after a failed run");
  console.log("PASS 7/7: MCP --root refuses blank and missing roots (exit 2), '..' after a missing folder or a symlink, and a .blend written outside the root");
} finally {
  rmSync(tmp, { recursive: true, force: true });
}
