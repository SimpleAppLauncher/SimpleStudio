//! Behavior tests for the chat UI (frontend/app.js) using a minimal DOM stub.
//! Run with: node --test frontend/app_test.mjs

import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));

// Load the real app.js, exposing `send` as window.__send so tests can invoke
// it directly (the DOM-event path is exercised implicitly by other tests).
function loadAppJs(options = {}) {
  let source = fs.readFileSync(path.join(here, "app.js"), "utf8");
  source = source.replace(
    /\}\)\(\);\s*$/,
    "window.__send = send; window.__createChat = createChat; })();"
  );
  const document = makeDocument(path.join(here, "index.html"));
  const fetchCalls = [];
  const loaded = "loaded" in options ? options.loaded : LOADED;
  const fetchImpl = makeFetch(fetchCalls, loaded, options.chat);
  const sandbox = {
    document,
    localStorage: makeLocalStorage(),
    fetch: fetchImpl,
    AbortController: globalThis.AbortController,
    navigator: { clipboard: { writeText: async () => {} } },
    TextDecoder,
    performance: { now: () => Date.now() },
    setTimeout,
    setInterval: () => 0,
    clearInterval: () => {},
    addEventListener: () => {},
    console,
  };
  sandbox.window = sandbox;
  sandbox.self = sandbox;
  const context = vm.createContext(sandbox);
  vm.runInContext(source, context, { filename: "app.js" });
  return { sandbox, context, document, fetchCalls };
}

function makeDocument(indexPath) {
  const html = fs.readFileSync(indexPath, "utf8");
  void html;
  const els = new Map();
  const mk = (id) => ({
    id,
    children: [],
    listeners: {},
    value: "",
    textContent: "",
    innerHTML: "",
    hidden: false,
    disabled: false,
    style: {},
    dataset: {},
    className: "",
    parentEl: null,
    scrollTop: 0,
    scrollHeight: 0,
    get lastElementChild() {
      return this.children[this.children.length - 1] || null;
    },
    get parentElement() {
      return this.parentEl;
    },
    insertBefore(node, ref) {
      node.parentEl = this;
      const i = this.children.indexOf(ref);
      this.children.splice(i < 0 ? this.children.length : i, 0, node);
      return node;
    },
    append(...kids) {
      for (const k of kids) this.appendChild(k);
    },
    appendChild(kid) {
      kid.parentEl = this;
      this.children.push(kid);
      return kid;
    },
    addEventListener(type, fn) {
      (this.listeners[type] ||= []).push(fn);
    },
    dispatch(type, evt) {
      for (const fn of this.listeners[type] || []) fn({ target: this, preventDefault() {}, ...evt });
    },
    querySelectorAll() {
      const out = [];
      const walk = (el) => {
        for (const c of el.children) {
          if ((c.className || "").includes("copy-btn")) out.push(c);
          walk(c);
        }
      };
      walk(this);
      return out;
    },
    querySelector() {
      const walk = (el) => {
        for (const c of el.children) {
          if ((c.className || "").includes("content")) return c;
          const nested = walk(c);
          if (nested) return nested;
        }
        return null;
      };
      return walk(this);
    },
    setAttribute() {},
    insertAdjacentHTML(_pos, html) { this.innerHTML += html; },
    focus() {},
    scrollIntoView() {},
    showModal() { this.open = true; },
    close() { this.open = false; },
  });
  const getEl = (id) => {
    if (!els.has(id)) els.set(id, mk(id));
    return els.get(id);
  };
  const doc = {
    documentElement: getEl("html"),
    getElementById: getEl,
    // Fresh element per call (matches the DOM); getElementById memoizes.
    createElement: (id) => mk(id),
    querySelector: () => null,
    _els: els,
  };
  return doc;
}

function makeLocalStorage() {
  const map = new Map();
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => map.set(k, String(v)),
    removeItem: (k) => map.delete(k),
    _map: map,
  };
}

// Fetch stub: records every call and returns canned responses.
const LOADED = { name: "model-a", model_path: "/tmp/a.gguf", port: 1245 };

function makeFetch(calls, loaded = LOADED, chat) {
  return async (url, options = {}) => {
    calls.push({ url: String(url), options });
    if (String(url).endsWith("/api/models")) {
      return jsonResponse({
        llama_build: "b12359",
        models: [
          { name: "model-a", format: "gguf", runnable: true, reason: "", weights_path: "/tmp/a.gguf", loaded: false },
          { name: "model-b", format: "mlx", runnable: false, reason: "MLX backend lands in a later session" },
        ],
        loaded,
      });
    }
    if (String(url).includes("/api/logs")) {
      return jsonResponse({
        lines: [
          { ts: "2026-11-26T11:00:00.000Z", source: "app", line: "SimpleStudio started" },
          { ts: "2026-11-26T11:00:01.000Z", source: "llama", line: "model loaded" },
        ],
      });
    }
    if (String(url).endsWith("/api/settings")) {
      return jsonResponse({
        llama_server_path: "/opt/llama-server",
        llama_port: 1245,
        llama_threads: 4,
        mlx_python_path: "/opt/mlx-venv/bin/python",
        mlx_port: 1246,
        server_port: 1234,
        auto_start_llama: false,
      });
    }
    if (String(url).endsWith("/v1/chat/completions")) {
      // A small SSE stream that the real consumeStream parses.
      const encoder = new TextEncoder();
      const chunks = chat
        ? [
            ...(chat.reasoning || []).map(
              (r) => `data: ${JSON.stringify({ choices: [{ delta: { reasoning: r } }] })}\n\n`
            ),
            ...(chat.content || []).map(
              (c) => `data: ${JSON.stringify({ choices: [{ delta: { content: c } }] })}\n\n`
            ),
            "data: [DONE]\n\n",
          ]
        : [
            'data: {"choices":[{"delta":{"content":"Hel"}}]}\n\n',
            'data: {"choices":[{"delta":{"content":"lo!"}}],"usage":{"completion_tokens":2}}\n\n',
            "data: [DONE]\n\n",
          ];
      let i = 0;
      const reader = {
        async read() {
          if (i < chunks.length) return { value: encoder.encode(chunks[i++]), done: false };
          return { value: undefined, done: true };
        },
        cancel: async () => {},
      };
      return { ok: true, status: 200, body: { getReader: () => reader } };
    }
    return jsonResponse({});
  };
}

function jsonResponse(value) {
  return {
    ok: true,
    status: 200,
    json: async () => value,
    text: async () => JSON.stringify(value),
  };
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 50));

test("app.js loads and initializes without throwing", () => {
  const { context } = loadAppJs();
  assert.ok(context.window, "window exists");
  assert.equal(typeof context.window.__send, "function", "send exposed for tests");
});

test("refreshModels fetches /api/models and populates the model select", async () => {
  const { document, fetchCalls } = loadAppJs();
  await flush(); // let init's refreshModels run
  const select = document.getElementById("model-select");
  const values = select.children.map((c) => c.value);
  assert.deepEqual(values, ["model-a", "model-b"], `expected model options, got ${JSON.stringify(values)}`);
  assert.ok(fetchCalls.some((c) => c.url.endsWith("/api/models")), "fetch of /api/models recorded");
  // A loaded backend wins the initial selection and turns the button into Stop.
  assert.equal(select.value, "model-a");
  const action = document.getElementById("model-action");
  assert.equal(action.dataset.action, "stop");
  assert.equal(action.disabled, false);
});

test("selecting an unsupported model disables Load and explains why", async () => {
  const { document } = loadAppJs({ loaded: null });
  await flush();
  const select = document.getElementById("model-select");
  const action = document.getElementById("model-action");

  select.value = "model-b";
  select.dispatch("change");
  assert.equal(action.dataset.action, "load");
  assert.equal(action.disabled, true, "unsupported model cannot be loaded");
  assert.ok(String(action.title).includes("MLX"), `tooltip explains the reason: ${action.title}`);

  select.value = "model-a";
  select.dispatch("change");
  assert.equal(action.disabled, false, "runnable GGUF can be loaded");
});

test("settings dialog loads real values from /api/settings", async () => {
  const { document } = loadAppJs();
  await flush();
  document.getElementById("settings-btn").dispatch("click");
  await flush();
  const dialog = document.getElementById("settings-dialog");
  assert.equal(dialog.open, true, "dialog opened");
  assert.equal(document.getElementById("set-llama-path").value, "/opt/llama-server");
  assert.equal(String(document.getElementById("set-llama-port").value), "1245");
  assert.equal(String(document.getElementById("set-threads").value), "4");
  assert.equal(document.getElementById("set-mlx-python").value, "/opt/mlx-venv/bin/python");
  assert.equal(String(document.getElementById("set-mlx-port").value), "1246");
});

test("logs drawer shows captured engine output", async () => {
  const { document } = loadAppJs();
  await flush();
  document.getElementById("logs-btn").dispatch("click");
  await flush();
  const dialog = document.getElementById("logs-dialog");
  assert.equal(dialog.open, true, "logs dialog opened");
  const body = document.getElementById("logs-body");
  assert.ok(String(body.textContent).includes("model loaded"), `logs rendered: ${body.textContent}`);
});

test("send() posts to /v1/chat/completions and appends the streamed assistant message", async () => {
  const { context, document, fetchCalls } = loadAppJs();
  await flush();
  document.getElementById("message-input").value = "hi there";
  await context.window.__send();
  await flush();
  await flush();

  const chatCalls = fetchCalls.filter((c) => c.url.endsWith("/v1/chat/completions"));
  assert.equal(chatCalls.length, 1, "exactly one chat POST");
  const body = JSON.parse(chatCalls[0].options.body);
  assert.equal(body.stream, true);
  assert.ok(Array.isArray(body.messages) && body.messages.length >= 1);

  const messages = document.getElementById("messages");
  const assistant = messages.children.find((m) => (m.className || "").includes("msg") && (m.className || "").includes("assistant"));
  assert.ok(assistant, "assistant message element rendered");
  const content = assistant.querySelector();
  assert.ok(content, "assistant content element exists");
  assert.ok(content.innerHTML.includes("Hello"), `streamed content rendered, got: ${content.innerHTML}`);
});

test("MLX-style delta.reasoning is shown before the answer", async () => {
  const { context, document } = loadAppJs({
    chat: { reasoning: ["Thinking", "..."], content: ["Done"] },
  });
  await flush();
  document.getElementById("message-input").value = "hi";
  await context.window.__send();
  await flush();
  await flush();

  const assistant = document
    .getElementById("messages")
    .children.find((m) => (m.className || "").includes("assistant"));
  assert.ok(assistant, "assistant message rendered");
  const findClass = (el, cls) => {
    for (const child of el.children) {
      if (child.className === cls) return child;
      const nested = findClass(child, cls);
      if (nested) return nested;
    }
    return null;
  };
  const reasoning = findClass(assistant, "reasoning");
  assert.ok(
    reasoning,
    `reasoning block rendered; children=${assistant.children.map((c) => c.className).join(",")}`
  );
  assert.equal(reasoning.hidden, false);
  assert.ok(reasoning.textContent.includes("Thinking"), `reasoning shown: ${reasoning.textContent}`);
  const content = assistant.querySelector();
  assert.ok(content.innerHTML.includes("Done"), `answer shown: ${content.innerHTML}`);
});

test("theme select persists the theme to localStorage", () => {
  const { document, context } = loadAppJs();
  const select = document.getElementById("theme-select");
  select.value = "light";
  select.dispatch("change");
  const stored = context.localStorage.getItem("simplestudio.settings");
  assert.ok(stored && JSON.parse(stored).theme === "light");
});

test("dist/app.js is identical to the source under test", () => {
  assert.equal(
    fs.readFileSync(path.join(here, "app.js"), "utf8"),
    fs.readFileSync(path.join(here, "dist", "app.js"), "utf8")
  );
});
