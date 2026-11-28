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
  const fetchImpl = makeFetch(fetchCalls, loaded, options);
  const sandbox = {
    document,
    localStorage: makeLocalStorage(options.storage, options),
    fetch: fetchImpl,
    AbortController: globalThis.AbortController,
    navigator: {
      clipboard: {
        writeText: options.clipboardFails
          ? async () => { throw new Error("clipboard unavailable"); }
          : async () => {},
      },
    },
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
  const classes = (el) => String(el.className || "").split(/\s+/).filter(Boolean);
  const matches = (el, selector) => {
    if (!selector) return false;
    if (selector.startsWith(".")) return classes(el).includes(selector.slice(1));
    const attr = selector.match(/^([a-z]+)\[([a-z-]+)\]$/i);
    if (attr) {
      return el.tagName === attr[1].toUpperCase() && el.getAttribute(attr[2]) != null;
    }
    return el.tagName === selector.toUpperCase();
  };
  const mk = (id) => {
    const el = {
      id,
      tagName: String(id).toUpperCase(),
      children: [],
      listeners: {},
      value: "",
      textContent: "",
      innerHTML: "",
      hidden: false,
      disabled: false,
      checked: false,
      style: {},
      dataset: {},
      attributes: {},
      className: "",
      parentEl: null,
      scrollTop: 0,
      scrollHeight: 0,
      clientHeight: 0,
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
      remove() {
        if (!el.parentEl) return;
        const i = el.parentEl.children.indexOf(el);
        if (i >= 0) el.parentEl.children.splice(i, 1);
        el.parentEl = null;
      },
      addEventListener(type, fn) {
        (this.listeners[type] ||= []).push(fn);
      },
      dispatch(type, evt) {
        for (const fn of this.listeners[type] || []) fn({ target: this, preventDefault() {}, ...evt });
      },
      querySelectorAll(selector) {
        const out = [];
        const walk = (node) => {
          for (const c of node.children) {
            if (matches(c, selector)) out.push(c);
            walk(c);
          }
        };
        walk(this);
        return out;
      },
      querySelector(selector) {
        const walk = (node) => {
          for (const c of node.children) {
            if (selector ? matches(c, selector) : classes(c).includes("content")) return c;
            const nested = walk(c);
            if (nested) return nested;
          }
          return null;
        };
        return walk(this);
      },
      setAttribute(name, value) { this.attributes[name] = String(value); },
      getAttribute(name) {
        return Object.prototype.hasOwnProperty.call(this.attributes, name) ? this.attributes[name] : null;
      },
      closest(selector) {
        let node = el;
        while (node) {
          if (matches(node, selector)) return node;
          node = node.parentEl;
        }
        return null;
      },
      insertAdjacentHTML(_pos, html) { this.innerHTML += html; },
      focus() {},
      scrollIntoView() {},
      showModal() { this.open = true; },
      close() { this.open = false; },
    };
    el.classList = {
      add(...names) {
        const set = new Set(classes(el));
        for (const name of names) set.add(name);
        el.className = [...set].join(" ");
      },
      remove(...names) {
        const drop = new Set(names);
        el.className = classes(el).filter((name) => !drop.has(name)).join(" ");
      },
      toggle(name, force) {
        const has = classes(el).includes(name);
        const next = force === undefined ? !has : !!force;
        if (next) el.classList.add(name);
        else el.classList.remove(name);
        return next;
      },
      contains(name) {
        return classes(el).includes(name);
      },
    };
    return el;
  };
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

function makeLocalStorage(seed = {}, opts = {}) {
  const map = new Map(Object.entries(seed));
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => {
      if (opts.storageFails) throw new Error("QuotaExceededError");
      map.set(k, String(v));
    },
    removeItem: (k) => map.delete(k),
    _map: map,
  };
}

// Fetch stub: records every call and returns canned responses.
const LOADED = { name: "model-a", model_path: "/tmp/a.gguf", port: 1245 };

function makeFetch(calls, loaded = LOADED, opts = {}) {
  const chat = opts.chat;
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
        auto_start_mlx: true,
      });
    }
    if (String(url).endsWith("/api/models/unload")) {
      if (opts.unloadFails) {
        return {
          ok: false,
          status: 500,
          json: async () => ({ error: "unload boom" }),
          text: async () => "unload boom",
        };
      }
      return jsonResponse({ ok: true });
    }
    if (String(url).endsWith("/v1/chat/completions")) {
      if (opts.chatError) {
        return {
          ok: false,
          status: opts.chatError.status,
          json: async () => ({
            error: { message: opts.chatError.message, code: opts.chatError.code || "" },
          }),
          text: async () => opts.chatError.message,
        };
      }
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

test("collapsed sidebar can be reopened and the state persists", () => {
  const { document, context } = loadAppJs({
    storage: { "simplestudio.settings": JSON.stringify({ collapsed: true }) },
  });
  const app = document.getElementById("app");
  const openBtn = document.getElementById("open-sidebar");
  const toggleBtn = document.getElementById("toggle-sidebar");

  assert.ok(app.classList.contains("collapsed"), "persisted collapsed state restored");
  assert.equal(openBtn.hidden, false, "reopen control visible while collapsed");
  assert.equal(openBtn.disabled, false, "reopen control enabled while collapsed");
  assert.equal(openBtn.getAttribute("aria-expanded"), "false");
  assert.equal(toggleBtn.getAttribute("aria-expanded"), "false");

  openBtn.dispatch("click");
  assert.equal(app.classList.contains("collapsed"), false, "clicking reopen expands the sidebar");
  assert.equal(openBtn.hidden, true, "reopen control hidden when expanded");
  assert.equal(openBtn.getAttribute("aria-expanded"), "true");
  assert.equal(toggleBtn.getAttribute("aria-expanded"), "true");
  const stored = JSON.parse(context.localStorage.getItem("simplestudio.settings"));
  assert.equal(stored.collapsed, false, "expanded state persisted");

  toggleBtn.dispatch("click");
  assert.ok(app.classList.contains("collapsed"), "toggle still collapses");
  assert.equal(openBtn.hidden, false, "reopen control returns after collapsing");
  assert.equal(openBtn.getAttribute("aria-expanded"), "false");
});

test("settings loads and saves the MLX auto-start setting", async () => {
  const { document, fetchCalls } = loadAppJs();
  await flush();
  document.getElementById("settings-btn").dispatch("click");
  await flush();

  assert.equal(document.getElementById("set-auto-start-mlx").checked, true, "MLX setting loaded");
  assert.equal(document.getElementById("set-autostart").checked, false, "llama setting loaded");

  document.getElementById("set-auto-start-mlx").checked = false;
  document.getElementById("set-autostart").checked = true;
  document.getElementById("settings-form").dispatch("submit");
  await flush();

  const save = fetchCalls.find(
    (c) => c.url.endsWith("/api/settings") && c.options.method === "POST"
  );
  assert.ok(save, "settings POST recorded");
  const patch = JSON.parse(save.options.body);
  assert.equal(patch.auto_start_mlx, false, "MLX setting saved");
  assert.equal(patch.auto_start_llama, true, "llama setting saved");
});

test("logs refresh preserves scroll position when the user scrolled up", async () => {
  const { document } = loadAppJs();
  await flush();
  const body = document.getElementById("logs-body");
  body.scrollHeight = 1000;
  body.clientHeight = 100;
  body.scrollTop = 200;

  document.getElementById("logs-btn").dispatch("click");
  await flush();
  assert.equal(body.scrollTop, 200, "scrolled-up position preserved");
});

test("logs refresh follows the bottom when already near it", async () => {
  const { document } = loadAppJs();
  await flush();
  const body = document.getElementById("logs-body");
  body.scrollHeight = 1000;
  body.clientHeight = 100;
  body.scrollTop = 900;

  document.getElementById("logs-btn").dispatch("click");
  await flush();
  assert.equal(body.scrollTop, 1000, "near-bottom refresh sticks to the bottom");
});

test("failed unload reports an error instead of claiming success", async () => {
  const { document } = loadAppJs({ unloadFails: true });
  await flush();
  document.getElementById("model-action").dispatch("click");
  await flush();
  await flush();

  const notices = document
    .getElementById("messages")
    .querySelectorAll(".notice")
    .map((n) => String(n.textContent));
  assert.ok(notices.some((t) => t.includes("unload boom")), `error shown: ${JSON.stringify(notices)}`);
  assert.ok(
    !notices.some((t) => t.includes("Model unloaded")),
    `must not claim success: ${JSON.stringify(notices)}`
  );
});

test("empty stream shows visible feedback instead of a blank bubble", async () => {
  const { context, document } = loadAppJs({ chat: { content: [], reasoning: [] } });
  await flush();
  document.getElementById("message-input").value = "hi";
  await context.window.__send();
  await flush();
  await flush();

  const messages = document.getElementById("messages");
  const notices = messages.querySelectorAll(".notice").map((n) => String(n.textContent));
  assert.ok(
    notices.some((t) => t.includes("empty response")),
    `notice shown: ${JSON.stringify(notices)}`
  );
  const assistant = messages.children.find(
    (m) => (m.className || "").includes("assistant")
  );
  assert.ok(assistant, "assistant message rendered");
  const content = assistant.querySelector();
  assert.ok(
    content.innerHTML.includes("empty response"),
    `assistant bubble has feedback: ${content.innerHTML}`
  );
});

test("logs copy shows transient Copied feedback", async () => {
  const { document } = loadAppJs();
  await flush();
  document.getElementById("logs-btn").dispatch("click");
  await flush();
  const btn = document.getElementById("logs-copy");
  btn.dispatch("click");
  await flush();
  assert.equal(btn.textContent, "Copied");
});

test("logs copy shows Failed when the clipboard rejects", async () => {
  const { document } = loadAppJs({ clipboardFails: true });
  await flush();
  document.getElementById("logs-btn").dispatch("click");
  await flush();
  const btn = document.getElementById("logs-copy");
  btn.dispatch("click");
  await flush();
  assert.equal(btn.textContent, "Failed");
});

test("external links open outside the app instead of navigating", async () => {
  const { document, sandbox } = loadAppJs();
  await flush();
  const calls = [];
  sandbox.__TAURI__ = {
    core: {
      invoke: async (name, args) => {
        calls.push({ name, args });
        return { port: 1234 };
      },
    },
  };
  const messages = document.getElementById("messages");
  const link = document.createElement("a");
  link.setAttribute("href", "https://example.com/x");
  messages.appendChild(link);

  let prevented = false;
  messages.dispatch("click", {
    target: link,
    preventDefault() { prevented = true; },
  });
  await flush();

  assert.equal(prevented, true, "the webview must not navigate to the link");
  assert.equal(calls.length, 1, "one external-open call");
  assert.equal(calls[0].name, "open_url");
  assert.equal(calls[0].args.url, "https://example.com/x");
});

test("chat HTTP errors explain what to check instead of only showing a code", async () => {
  const { context, document } = loadAppJs({
    chatError: { status: 501, message: "Unsupported method ('POST')" },
  });
  await flush();
  document.getElementById("message-input").value = "hi";
  await context.window.__send();
  await flush();
  await flush();

  const notices = document
    .getElementById("messages")
    .querySelectorAll(".notice")
    .map((n) => String(n.textContent));
  assert.ok(
    notices.some((t) => t.includes("engine") && t.includes("Settings")),
    `actionable error shown: ${JSON.stringify(notices)}`
  );
});

test("assistant reasoning survives persistence", async () => {
  const { context, document } = loadAppJs({
    chat: { reasoning: ["Plan"], content: ["Done"] },
  });
  await flush();
  document.getElementById("message-input").value = "hi";
  await context.window.__send();
  await flush();
  await flush();

  const stored = JSON.parse(context.localStorage.getItem("simplestudio.chats"));
  const assistant = stored[0].messages.find((m) => m.role === "assistant");
  assert.equal(assistant.reasoning, "Plan", "reasoning must be saved with the chat");
});

test("localStorage failures are surfaced instead of silently losing state", async () => {
  const { document } = loadAppJs({ storageFails: true });
  await flush();
  const select = document.getElementById("theme-select");
  select.value = "light";
  select.dispatch("change");

  const notices = document
    .getElementById("messages")
    .querySelectorAll(".notice")
    .map((n) => String(n.textContent));
  assert.ok(
    notices.some((t) => t.includes("Could not save")),
    `storage failure shown: ${JSON.stringify(notices)}`
  );
});

test("dist/app.js is identical to the source under test", () => {
  assert.equal(
    fs.readFileSync(path.join(here, "app.js"), "utf8"),
    fs.readFileSync(path.join(here, "dist", "app.js"), "utf8")
  );
});
