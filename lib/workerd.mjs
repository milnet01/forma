/**
 * sculta-3d/workerd — Zero-boilerplate Cloudflare Workers entrypoint.
 *
 * Selected automatically via the `workerd` export condition in package.json.
 * Statically imports `../wasm/sculta.wasm` (matching Wrangler's default `.wasm`
 * CompiledWasm bundling rule) so `evalPipe`, `exportMesh`, `renderPng`,
 * `drawSvg`, `getSpec`, and `loadSculta()` work with zero setup.
 */

import scultaWasm from "../wasm/sculta.wasm";
import { _setDefaultWasmModule } from "./edge.mjs";

_setDefaultWasmModule(scultaWasm);

export {
  ScultaEngine,
  ScultaSession,
  loadSculta,
  evalPipe,
  exportMesh,
  renderPng,
  drawSvg,
  getSpec,
  getSpecTopic,
} from "./edge.mjs";
