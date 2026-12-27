'use strict';
/* Shared parsers for Rust pinned-constant blocks (COMPONENTS, CUDA_FILES,
 * CUDA_FILE_SHA256, ASSET_BASE). Pure functions with zero npm dependencies. */

function sliceConst(source, decl, { allowUnlinedEnd = false } = {}) {
  const start = source.indexOf(decl);
  if (start === -1) return null;
  let end = source.indexOf('\n];', start);
  if (end === -1 && allowUnlinedEnd) end = source.indexOf('];', start);
  if (end === -1) return null;
  return source.slice(start, end);
}

function readField(block, name) {
  const m = new RegExp(`\\b${name}\\s*:\\s*"([^"]*)"`).exec(block);
  return m ? m[1] : null;
}

function parseAssetBase(source) {
  const m = /pub const ASSET_BASE\s*:\s*&str\s*=\s*"([^"]+)"/.exec(source);
  return m ? m[1] : null;
}

function parseRepairComponents(source) {
  const block = sliceConst(source, 'pub const COMPONENTS');
  if (block === null) return { found: false, components: [], missingField: null };
  const components = [];
  for (const m of block.matchAll(/Component\s*\{([\s\S]*?)\}/g)) {
    const body = m[1];
    const c = {
      key: readField(body, 'key'),
      asset: readField(body, 'asset'),
      local: readField(body, 'local'),
      sha256: readField(body, 'sha256'),
      subdir: readField(body, 'subdir'),
    };
    for (const [k, v] of Object.entries(c)) {
      if (!v) return { found: true, components, missingField: k };
    }
    components.push(c);
  }
  return { found: true, components, missingField: null };
}

function parseCudaFiles(source, { stripComments = true, allowUnlinedEnd = false } = {}) {
  const cleaned = stripComments ? source.replace(/^\s*\/\/.*$/gm, '') : source;
  const block = sliceConst(cleaned, 'pub const CUDA_FILES', { allowUnlinedEnd });
  if (block === null) return { found: false, files: [] };
  const files = [...block.matchAll(/"([^"]+)"/g)].map((m) => m[1]);
  return { found: true, files };
}

function parseCudaFileSha256(source, { stripComments = true } = {}) {
  const cleaned = stripComments ? source.replace(/^\s*\/\/.*$/gm, '') : source;
  const block = sliceConst(cleaned, 'pub const CUDA_FILE_SHA256');
  if (block === null) return { found: false, entries: [] };
  const entries = [];
  for (const m of block.matchAll(/\(\s*"([^"]+)"\s*,\s*"([0-9a-fA-F]{64})"\s*,?\s*\)/g)) {
    entries.push([m[1], m[2]]);
  }
  return { found: true, entries };
}

module.exports = {
  sliceConst,
  readField,
  parseAssetBase,
  parseRepairComponents,
  parseCudaFiles,
  parseCudaFileSha256,
};
