/**
 * Node.js Blender CLI bridge for exporting `.blend` files from glTF 2.0 (`.glb`) bytes.
 * Used only by CLI/MCP entrypoints in `bin/`; never imported by edge/browser bundles in `lib/`.
 */

import { execFile } from "node:child_process";
import { mkdir, mkdtemp, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

// Fixed Python run by Blender: it reads the .glb and .blend paths from the arguments after "--",
// so no path is ever pasted into code.
const BRIDGE_PY =
  "import bpy, sys; a = sys.argv[sys.argv.index('--') + 1:]; " +
  "bpy.ops.wm.read_factory_settings(use_empty=True); " +
  "bpy.ops.import_scene.gltf(filepath=a[0]); " +
  "bpy.ops.wm.save_as_mainfile(filepath=a[1])";

/** Convert `.glb` bytes into a `.blend` file using a local Blender executable. */
export async function writeBlendFromGlbBytes(glbBytes, outPath) {
  // Resolve the folder on disk, as the --root check does: path.resolve would collapse a ".."
  // after a symlinked folder on paper and save somewhere else.
  await mkdir(dirname(outPath), { recursive: true });
  const absOut = join(await realpath(dirname(outPath)), basename(outPath));

  const envBin = process.env.BLENDER_BIN?.trim();
  const candidates = envBin
    ? [envBin]
    : process.platform === "darwin"
      ? ["blender", "/Applications/Blender.app/Contents/MacOS/Blender"]
      : ["blender"];

  const timeoutMs = Math.min(
    600_000,
    Math.max(5_000, Number(process.env.BLENDER_TIMEOUT_SECS || 60) * 1000 || 60_000)
  );
  // mkdtemp makes a new folder only this user can open; "wx" refuses a file already there.
  let tmpDir = null;
  try {
    tmpDir = await mkdtemp(join(tmpdir(), "sculta_blend_bridge_"));
    const tmpGlb = join(tmpDir, "input.glb");
    await writeFile(tmpGlb, glbBytes, { flag: "wx", mode: 0o600 });
    let lastErr = null;
    for (const bin of candidates) {
      try {
        await execFileAsync(bin, ["--background", "--factory-startup", "--python-exit-code", "1", "--python-expr", BRIDGE_PY, "--", tmpGlb, absOut], {
          timeout: timeoutMs,
        });
        return;
      } catch (err) {
        if (err && err.code === "ENOENT") {
          lastErr = err;
          continue;
        }
        if (err && err.killed) {
          throw new Error(`Blender .blend export timed out after ${Math.round(timeoutMs / 1000)}s (${bin})`);
        }
        const detail = (err?.stderr || err?.stdout || err?.message || String(err)).trim();
        throw new Error(`Blender .blend export failed (${bin}): ${detail}`);
      }
    }
    throw new Error(
      `Blender executable not found for .blend export (tried: ${candidates.join(", ")}; ` +
        `install Blender or set BLENDER_BIN=/path/to/blender)`
    );
  } finally {
    if (tmpDir) await rm(tmpDir, { recursive: true, force: true });
  }
}
