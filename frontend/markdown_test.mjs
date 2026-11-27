//! Regression tests for the tiny Markdown renderer. Run with:
//! node --test frontend/markdown_test.mjs

import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));

function load(file) {
  const source = fs.readFileSync(path.join(here, file), "utf8");
  const sandbox = { window: {} };
  vm.runInNewContext(source, sandbox, { filename: file });
  return sandbox.window.md.render;
}

for (const file of ["markdown.js", "dist/markdown.js"]) {
  test(`${file}: normal links render`, () => {
    const render = load(file);
    const html = render("[example](https://example.com/path)");
    assert.ok(html.includes('href="https://example.com/path"'), html);
    assert.ok(html.includes(">example</a>"), html);
  });

  test(`${file}: attribute injection is blocked`, () => {
    const render = load(file);
    const html = render('[x](https://e.com" onmouseover="alert(1))');
    assert.ok(!html.includes("onmouseover"), `attribute injection leaked: ${html}`);
    assert.ok(!html.includes('href="https://e.com"'), `raw quote survived: ${html}`);
  });

  test(`${file}: javascript and data URLs are not links`, () => {
    const render = load(file);
    for (const url of ["javascript:alert(1)", "data:text/html,<script>alert(1)</script>", "file:///etc/passwd"]) {
      const html = render(`[x](${url})`);
      assert.ok(!html.includes("<a "), `${url} must not become a link: ${html}`);
    }
  });

  test(`${file}: quotes and angle brackets in link text stay escaped`, () => {
    const render = load(file);
    const html = render('[<img src=x onerror=alert(1)>](https://example.com)');
    assert.ok(!html.includes("<img"), `raw HTML leaked: ${html}`);
    assert.ok(html.includes("&lt;img"), html);
  });
}
