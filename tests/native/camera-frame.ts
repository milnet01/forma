// Build with cargo build --release -p sculta-cli before running the camera models.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const cli = fileURLToPath(new URL("../../target/release/sculta", import.meta.url));

export function renderFrame(input: string, fov: number, options: {
  width?: number; height?: number; eye?: number[]; target?: number[];
} = {}) {
  const dir = mkdtempSync(join(tmpdir(), "sculta-camera-"));
  try {
    const camera = join(dir, "camera.json");
    const out = join(dir, "preview.png");
    writeFileSync(camera, JSON.stringify({
      eye: [0, 0, 0], target: [0, 10, 0], up: [0, 0, 1],
      width: 192, height: 128, fov_y_degrees: fov, ...options,
    }));
    execFileSync(cli, ["render", "--scene", "--camera", camera, "--out", out, "-"], { input });
    return readFileSync(out);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
