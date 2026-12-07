#!/usr/bin/env node
// Knope copies a change file's body into the changelog verbatim. GitHub renders
// single newlines as hard breaks, so hand-wrapped prose turns into ragged lines
// in the release pull request and on the changelog page. This script joins
// prose lines in change files before `PrepareRelease` runs, while leaving
// headings, lists, tables, blockquotes and fenced code alone.

import { readdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const FENCE = /^ {0,3}(`{3,}|~{3,})/;

export function normalizeChangeFile(text) {
  const frontmatter = text.match(/^---\r?\n[\s\S]*?\r?\n---\r?\n?/);
  if (!frontmatter) return normalizeBody(text);
  return frontmatter[0] + normalizeBody(text.slice(frontmatter[0].length));
}

function normalizeBody(body) {
  const lines = body.split(/\r?\n/);
  const out = [];
  let paragraph = [];
  let fence = null;
  let listItem = null;

  const flush = () => {
    if (paragraph.length === 0) return;
    out.push(joinParagraph(paragraph));
    paragraph = [];
  };

  const flushListItem = () => {
    if (!listItem) return;
    out.push(joinListItem(listItem));
    listItem = null;
  };

  for (const line of lines) {
    if (fence) {
      out.push(line);
      if (isFenceClose(line, fence)) fence = null;
      continue;
    }

    const opening = FENCE.exec(line);
    if (opening) {
      flushListItem();
      flush();
      out.push(line);
      fence = { char: opening[1][0], length: opening[1].length };
      continue;
    }

    if (listItem) {
      if (line.trim() === "") {
        flushListItem();
        out.push("");
        continue;
      }
      const item = /^(\s*)(?:[-*+]|\d{1,9}[.)])(?:\s|$)/.exec(line);
      if (item) {
        flushListItem();
        listItem = [line];
        continue;
      }
      if (/^\s+/.test(line)) {
        listItem.push(line);
        continue;
      }
      flushListItem();
    }

    if (line.trim() === "") {
      flush();
      out.push("");
      continue;
    }

    const item = /^(\s*)(?:[-*+]|\d{1,9}[.)])(?:\s|$)/.exec(line);
    if (item) {
      flush();
      listItem = [line];
      continue;
    }

    if (isBlockLine(line)) {
      flush();
      out.push(line);
      continue;
    }

    paragraph.push(line);
  }

  flushListItem();
  flush();
  return out.join("\n");
}

function joinListItem(lines) {
  const first = lines[0].trimEnd();
  const continuation = joinParagraph(lines.slice(1).map((line) => line.trim()));
  return continuation ? `${first} ${continuation}` : first;
}

function isBlockLine(line) {
  if (/^ {0,3}#{1,6}(?:\s|$)/.test(line)) return true;
  if (/^ {0,3}>/.test(line)) return true;
  if (/^ {0,3}\|/.test(line)) return true;
  if (/^ {0,3}([-*_])(?:\s*\1){2,}\s*$/.test(line)) return true;
  if (/^ {0,3}(?:=+|-+)\s*$/.test(line)) return true;
  if (/^(?: {4}|\t)/.test(line)) return true;
  if (/^ {0,3}<[A-Za-z!/]/.test(line)) return true;
  return false;
}

function isFenceClose(line, fence) {
  const match = /^ {0,3}(`{3,}|~{3,})\s*$/.exec(line);
  return Boolean(
    match && match[1][0] === fence.char && match[1].length >= fence.length,
  );
}

function joinParagraph(lines) {
  let out = "";
  for (let i = 0; i < lines.length; i++) {
    if (i > 0) {
      const previous = lines[i - 1];
      out += /(?: {2,}|\\)$/.test(previous) ? "  \n" : " ";
    }
    out += lines[i].replace(/ {2,}$/, "").replace(/\\$/, "");
  }
  return out;
}

async function main() {
  const root = path.resolve(
    path.dirname(fileURLToPath(import.meta.url)),
    "..",
  );
  const args = process.argv.slice(2);
  const files =
    args.length > 0
      ? args.map((file) => path.resolve(process.cwd(), file))
      : (await readdir(path.join(root, ".changeset")))
          .filter((name) => name.endsWith(".md"))
          .map((name) => path.join(root, ".changeset", name));

  let changed = 0;
  for (const file of files) {
    const before = await readFile(file, "utf8");
    const after = normalizeChangeFile(before);
    if (after !== before) {
      await writeFile(file, after);
      changed++;
    }
  }
  console.log(
    `normalized ${changed} of ${files.length} file${files.length === 1 ? "" : "s"}`,
  );
}

if (
  process.argv[1] &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  await main();
}
