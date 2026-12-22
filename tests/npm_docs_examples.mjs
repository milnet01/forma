// Run the documented examples against the packed npm tarball, the way an agent on the
// zero-install path (`npx -y sculta-3d ...`) would. Catches docs that teach syntax the
// published package rejects (#372): it packs the package, installs nothing, and runs the
// tarball's own `bin/sculta.mjs` on every ```sculta block in SKILL.md plus the
// list-of-mesh forms SKILL.md documents.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const tmp = mkdtempSync(join(tmpdir(), "sculta-npm-docs-"));

function sculta(pkgDir, args, input) {
  const r = spawnSync(process.execPath, [join(pkgDir, "bin", "sculta.mjs"), ...args], {
    input,
    encoding: "utf8",
    cwd: tmp,
  });
  return { code: r.status, out: `${r.stdout}${r.stderr}` };
}

function fencedBlocks(markdown, lang) {
  const re = new RegExp("^```" + lang + "\\s*\\n([\\s\\S]*?)^```", "gm");
  return [...markdown.matchAll(re)].map((m) => m[1]);
}

try {
  // 1. Pack exactly what `npm publish` would ship, and unpack it.
  const tarball = process.env.SCULTA_TARBALL || join(tmp,
    execFileSync("npm", ["pack", "--silent", "--pack-destination", tmp], {
      cwd: ROOT,
      encoding: "utf8",
      shell: process.platform === "win32",
    }).trim()
  );
  execFileSync("tar", ["-xzf", tarball, "-C", tmp]);
  const pkgDir = join(tmp, "package");

  // 2. The packed version, the CLI's reported version, and Cargo.toml must agree.
  const pkgVersion = JSON.parse(readFileSync(join(pkgDir, "package.json"), "utf8")).version;
  const cargoVersion = readFileSync(join(ROOT, "Cargo.toml"), "utf8").match(/^version\s*=\s*"([^"]+)"/m)[1];
  assert.equal(pkgVersion, cargoVersion, "package.json and Cargo.toml versions differ");
  const v = sculta(pkgDir, ["--version"]);
  assert.equal(v.code, 0, v.out);
  assert.equal(v.out.trim(), `sculta ${pkgVersion}`);
  // The CLI reads package.json. Check the compiled engine independently via its GLB stamp.
  const exported = sculta(pkgDir, ["eval", "--strict", "--out", "version.glb"], "a = box(1,1,1)");
  assert.equal(exported.code, 0, exported.out);
  const glb = readFileSync(join(tmp, "version.glb"));
  const { asset } = JSON.parse(glb.toString("utf8", 20, 20 + glb.readUInt32LE(12)));
  assert.equal(asset.extras.sculta_version, pkgVersion, "stale packed WASM engine");

  // 3. Every ```sculta recipe in the shipped skills/sculta/SKILL.md evaluates strictly.
  const skill = readFileSync(join(pkgDir, "skills", "sculta", "SKILL.md"), "utf8");
  const recipes = fencedBlocks(skill, "sculta");
  assert.ok(recipes.length >= 5, `expected >=5 sculta recipes in SKILL.md, found ${recipes.length}`);
  for (const [i, code] of recipes.entries()) {
    const r = sculta(pkgDir, ["eval", "--strict", "-"], code);
    assert.equal(r.code, 0, `SKILL.md recipe #${i + 1} failed:\n${code}\n---\n${r.out}`);
    assert.ok(r.out.startsWith("OK"), `SKILL.md recipe #${i + 1}:\n${r.out}`);
  }

  // 4. "A list of meshes acts as its boolean union wherever a mesh is expected" (SKILL.md, #372).
  const listForms = [
    "a = union([sphere(0.1, at=(k*0.15,0,0)) for k in range(3)])",
    "a = sphere(0.1) | add([sphere(0.1, at=(k*0.15,0,0)) for k in range(1,3)])",
    "a = [sphere(0.1, at=(k*0.15,0,0)) for k in range(3)] | flat()",
    "a = [cyl(0.1, 1, at=(i, 0, 0)) for i in range(5)] | flat()",
    "_holes = [cyl(0.2, 1, at=(-0.6,0,0)), box(0.3,0.3,1, at=(0.6,0,0))]\nplate = box(2, 1, 0.2) | cut(_holes)",
  ];
  for (const code of listForms) {
    const r = sculta(pkgDir, ["eval", "--strict", "-"], code);
    assert.equal(r.code, 0, `list-of-mesh form failed:\n${code}\n---\n${r.out}`);
  }

  console.log(`OK npm docs examples: sculta-3d@${pkgVersion}, ${recipes.length} SKILL.md recipes, ${listForms.length} list-of-mesh forms`);
} finally {
  rmSync(tmp, { recursive: true, force: true });
}
