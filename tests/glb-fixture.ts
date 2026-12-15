// Change the JSON chunk of a generated GLB without touching the binary geometry.
export function editGlb(bytes: Uint8Array, edit: (doc: any) => void) {
  const glb = Buffer.from(bytes);
  const end = 20 + glb.readUInt32LE(12);
  const doc = JSON.parse(glb.toString("utf8", 20, end));
  edit(doc);
  const json = Buffer.from(JSON.stringify(doc));
  const padded = Buffer.alloc(Math.ceil(json.length / 4) * 4, 0x20);
  json.copy(padded);
  const result = Buffer.concat([glb.subarray(0, 20), padded, glb.subarray(end)]);
  result.writeUInt32LE(result.length, 8);
  result.writeUInt32LE(padded.length, 12);
  return result;
}

// Embed a PNG in a UV-mapped box so tests exercise the actual GLB image reader.
export function texturedBox(s: import("../lib/index.mjs").ScultaSession, edit: (doc: any) => void) {
  s.eval('p = box(1,1,1) | unwrap() | mat("label",color=(1,1,1))');
  const png = s.exportBytes("png", { size: 64 });
  const extra = Buffer.alloc(Math.ceil(png.length / 4) * 4);
  extra.set(png);
  const glb = editGlb(s.exportBytes("glb"), doc => {
    const buffer = doc.buffers[0];
    const view = doc.bufferViews.length;
    doc.bufferViews.push({ buffer: 0, byteOffset: buffer.byteLength, byteLength: png.length });
    buffer.byteLength += extra.length;
    doc.images = [{ bufferView: view, mimeType: "image/png" }];
    doc.textures = [{ source: 0 }];
    edit(doc);
  });
  const bin = 20 + glb.readUInt32LE(12);
  glb.writeUInt32LE(glb.readUInt32LE(bin) + extra.length, bin);
  glb.writeUInt32LE(glb.length + extra.length, 8);
  return Buffer.concat([glb, extra]);
}
