#!/usr/bin/env node
// Offline generator for src/font_map.rs. Requires fontkit, but is never a
// runtime dependency of the Rust crate.

import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

async function loadFontkit() {
  const configured = process.env.FONTKIT_PATH || "fontkit";
  if (!fs.existsSync(configured)) return import(configured);
  const resolved = path.resolve(configured);
  const entry = fs.statSync(resolved).isDirectory()
    ? path.join(resolved, "dist", "node", "index.js")
    : resolved;
  return import(pathToFileURL(entry).href);
}

const fontkit = await loadFontkit();

function arg(name, required = true) {
  const index = process.argv.indexOf(`--${name}`);
  const value = index >= 0 ? process.argv[index + 1] : undefined;
  if (!value && required) {
    throw new Error(`missing --${name}`);
  }
  return value;
}

const fontPath = arg("font");
const referencePath = arg("reference");
const notoPath = arg("noto", false);
const outputPath = arg("output");
const N = 48;

function flatten(commands) {
  const contours = [];
  let current = null;
  let previous = null;
  const add = (point) => {
    if (current) current.push(point);
  };
  for (const command of commands) {
    if (command.command === "moveTo") {
      if (current && current.length > 1) {
        current.push([...current[0]]);
        contours.push(current);
      }
      current = [[command.args[0], command.args[1]]];
      previous = current[0];
    } else if (command.command === "lineTo") {
      const point = [command.args[0], command.args[1]];
      add(point);
      previous = point;
    } else if (command.command === "quadraticCurveTo") {
      const [cx, cy, x, y] = command.args;
      const [x0, y0] = previous;
      for (let i = 1; i <= 8; i += 1) {
        const t = i / 8;
        const u = 1 - t;
        add([
          u * u * x0 + 2 * u * t * cx + t * t * x,
          u * u * y0 + 2 * u * t * cy + t * t * y,
        ]);
      }
      previous = [x, y];
    } else if (command.command === "bezierCurveTo") {
      const [c1x, c1y, c2x, c2y, x, y] = command.args;
      const [x0, y0] = previous;
      for (let i = 1; i <= 10; i += 1) {
        const t = i / 10;
        const u = 1 - t;
        add([
          u * u * u * x0 + 3 * u * u * t * c1x + 3 * u * t * t * c2x + t * t * t * x,
          u * u * u * y0 + 3 * u * u * t * c1y + 3 * u * t * t * c2y + t * t * t * y,
        ]);
      }
      previous = [x, y];
    } else if (command.command === "closePath") {
      if (current) {
        if (current.length > 1) {
          current.push([...current[0]]);
          contours.push(current);
        }
        current = null;
      }
    }
  }
  if (current && current.length > 1) contours.push(current);
  return contours;
}

function signature(glyph) {
  let points = 0;
  let contours = 0;
  for (const command of glyph.path.commands) {
    if (command.command === "moveTo") contours += 1;
    if (command.args) points += command.args.length / 2;
  }
  const box = glyph.bbox;
  return {
    commands: glyph.path.commands,
    contours,
    points,
    box,
    width: box.maxX - box.minX,
    height: box.maxY - box.minY,
    advance: glyph.advanceWidth,
  };
}

function bitmap(signatureValue, cache) {
  if (cache.has(signatureValue)) return cache.get(signatureValue);
  const contours = flatten(signatureValue.commands);
  if (!contours.length) {
    cache.set(signatureValue, null);
    return null;
  }
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const contour of contours) {
    for (const [x, y] of contour) {
      minX = Math.min(minX, x);
      maxX = Math.max(maxX, x);
      minY = Math.min(minY, y);
      maxY = Math.max(maxY, y);
    }
  }
  const width = maxX - minX;
  const height = maxY - minY;
  if (!(width > 0 && height > 0)) {
    cache.set(signatureValue, null);
    return null;
  }
  const bits = new Uint8Array(N * N);
  let count = 0;
  for (let py = 0; py < N; py += 1) {
    for (let px = 0; px < N; px += 1) {
      const x = minX + ((px + 0.5) / N) * width;
      const y = minY + ((py + 0.5) / N) * height;
      let inside = false;
      for (const contour of contours) {
        for (let i = 0, j = contour.length - 1; i < contour.length; j = i, i += 1) {
          const [xi, yi] = contour[i];
          const [xj, yj] = contour[j];
          if (
            yi > y !== yj > y &&
            x < ((xj - xi) * (y - yi)) / (yj - yi) + xi
          ) {
            inside = !inside;
          }
        }
      }
      if (inside) {
        bits[py * N + px] = 1;
        count += 1;
      }
    }
  }
  const result = { bits, count };
  cache.set(signatureValue, result);
  return result;
}

function distance(left, right) {
  let value = 0;
  for (let i = 0; i < left.length; i += 1) value += left[i] ^ right[i];
  return value;
}

function rank(codePoint) {
  if (codePoint >= 0x20 && codePoint <= 0x7e) return 0;
  if (codePoint >= 0x4e00 && codePoint <= 0x9fff) return 0;
  if (codePoint >= 0x3400 && codePoint <= 0x4dbf) return 8;
  if (codePoint >= 0xf900 && codePoint <= 0xfaff) return 20;
  if (codePoint >= 0x2e80 && codePoint <= 0x2fdf) return 55;
  if (codePoint >= 0x0370 && codePoint <= 0x04ff) return 30;
  return 25;
}

function rustChar(character) {
  if (character === "'") return "'\\''";
  if (character === "\\") return "'\\\\'";
  if (character === "\n") return "'\\n'";
  if (character === "\r") return "'\\r'";
  if (character === "\t") return "'\\t'";
  return `'${character}'`;
}

const font = fontkit.openSync(fontPath);
const references = [["source", fontkit.openSync(referencePath)]];
if (notoPath) references.push(["noto", fontkit.openSync(notoPath)]);

const candidates = [];
const seen = new Set();
for (const [name, reference] of references) {
  for (const codePoint of reference.characterSet) {
    if (codePoint >= 0xe000 && codePoint <= 0xf8ff) continue;
    const character = String.fromCodePoint(codePoint);
    if (seen.has(character)) continue;
    const glyph = reference.glyphForCodePoint(codePoint);
    if (!glyph || glyph.id === 0) continue;
    seen.add(character);
    candidates.push({ name, codePoint, character, signature: signature(glyph) });
  }
}

const result = {};
const cache = new Map();
let missing = 0;
for (const codePoint of font.characterSet) {
  if (codePoint < 0xe000 || codePoint > 0xf8ff) continue;
  const glyph = font.glyphForCodePoint(codePoint);
  if (!glyph || glyph.id === 0) continue;
  const source = signature(glyph);
  const sourceBitmap = bitmap(source, cache);
  if (!sourceBitmap) {
    missing += 1;
    continue;
  }
  const possible = candidates.filter(
    (candidate) =>
      Math.abs(candidate.signature.advance - source.advance) <= 3 &&
      Math.abs(candidate.signature.width - source.width) <= 25 &&
      Math.abs(candidate.signature.height - source.height) <= 25 &&
      Math.abs(candidate.signature.contours - source.contours) <= 2 &&
      Math.abs(candidate.signature.points - source.points) <=
        Math.max(12, Math.round(source.points * 0.4)),
  );
  let best = null;
  for (const candidate of possible) {
    const candidateBitmap = bitmap(candidate.signature, cache);
    if (!candidateBitmap) continue;
    if (Math.abs(candidateBitmap.count - sourceBitmap.count) > Math.max(15, sourceBitmap.count * 0.22)) {
      continue;
    }
    const mismatch = distance(sourceBitmap.bits, candidateBitmap.bits);
    const score = mismatch + rank(candidate.codePoint) * 1.5;
    if (!best || score < best.score || (score === best.score && mismatch < best.mismatch)) {
      best = { ...candidate, mismatch, score };
    }
  }
  if (best) {
    result[codePoint] = best.character;
  } else {
    missing += 1;
  }
}

const entries = Object.entries(result)
  .map(([codePoint, character]) => [Number(codePoint), character])
  .sort((left, right) => left[0] - right[0]);
if (entries.length !== 362 || missing !== 0) {
  throw new Error(`expected 362 mappings with no missing glyphs, got ${entries.length} / ${missing}`);
}

const header = `//! GENERATED from the official Fanqie awesome-font WOFF2 (cmap glyph matching).
//!
//! Font: <https://lf6-awef.bytetos.com/obj/awesome-font/c/dc027189e0ba4cd.woff2>
//! SHA256: 60e1f33d3513967fc0ef35cf2aafbfd062a3cbffb53cd405a8a60b2ab1834bd4
//! Generated: 2026-12-24
//! Generator: \`tools/gen_font_map.mjs\` (offline only; see \`fonts/README.md\`).
//!
//! Do not edit by hand. The table is sorted by PUA code point so the runtime
//! can use a binary search.

pub static FONT_MAP: &[(u32, char)] = &[
`;
const body = entries
  .map(([codePoint, character]) => `    (0x${codePoint.toString(16).toUpperCase()}, ${rustChar(character)}),`)
  .join("\n");
fs.mkdirSync(path.dirname(outputPath), { recursive: true });
fs.writeFileSync(outputPath, `${header}${body}\n];\n`);
console.log(`wrote ${entries.length} mappings to ${outputPath}`);
