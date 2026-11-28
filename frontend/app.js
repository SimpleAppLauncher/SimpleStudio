(() => {
  "use strict";

  const KEYS = {
    chats: "simplestudio.chats",
    active: "simplestudio.activeChat",
    settings: "simplestudio.settings",
  };
  const DEFAULTS = { theme: "dark", model: "", collapsed: false };
  // In the Tauri webview the UI is served from `tauri://localhost`, so API
  // calls must be absolute. The real port comes from the backend settings.
  const DEFAULT_API_BASE = "http://127.0.0.1:1234";
  let apiBase = DEFAULT_API_BASE;
  const chatEndpoint = () => apiBase + "/v1/chat/completions";

  async function resolveApiBase() {
    try {
      const invoke =
        window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke;
      if (invoke) {
        const status = await invoke("server_status");
        if (status && status.port) apiBase = "http://127.0.0.1:" + status.port;
      }
    } catch (_) {
      // Plain-browser/dev fallback keeps the default loopback base.
    }
  }

  const $ = (id) => document.getElementById(id);
  const root = document.documentElement;
  const app = $("app");
  const chatList = $("chat-list");
  const messagesEl = $("messages");
  const form = $("chat-form");
  const input = $("message-input");
  const sendBtn = $("send-btn");
  const stopBtn = $("stop-btn");
  const attachBtn = $("attach-btn");
  const imageInput = $("image-input");
  const attachPreview = $("attach-preview");
  const modelSelect = $("model-select");
  const modelAction = $("model-action");
  const statusEl = $("server-status");
  const themeSelect = $("theme-select");
  const settingsBtn = $("settings-btn");
  const settingsDialog = $("settings-dialog");
  const settingsForm = $("settings-form");
  const settingsError = $("settings-error");
  const setLlamaPath = $("set-llama-path");
  const setLlamaPort = $("set-llama-port");
  const setThreads = $("set-threads");
  const setMlxPython = $("set-mlx-python");
  const setMlxPort = $("set-mlx-port");
  const setServerPort = $("set-server-port");
  const setAutostart = $("set-autostart");
  const setAutoStartMlx = $("set-auto-start-mlx");
  const toggleSidebarBtn = $("toggle-sidebar");
  const openSidebarBtn = $("open-sidebar");
  const logsBtn = $("logs-btn");
  const logsDialog = $("logs-dialog");
  const logsBody = $("logs-body");

  let chats = read(KEYS.chats, []);
  if (!Array.isArray(chats)) chats = [];
  let activeId = read(KEYS.active, null);
  let settings = { ...DEFAULTS, ...read(KEYS.settings, {}) };
  let controller = null;
  let pendingImages = [];
  let logsTimer = null;
  /** Inventory entries from `/api/models`. */
  let models = [];
  /** Live backend from `/api/models`, or null when nothing is loaded. */
  let loaded = null;

  function read(key, fallback) {
    try {
      const raw = localStorage.getItem(key);
      return raw == null ? fallback : JSON.parse(raw);
    } catch (_) {
      return fallback;
    }
  }

  function write(key, value) {
    try {
      localStorage.setItem(key, JSON.stringify(value));
    } catch (_) {
      showNotice("Could not save UI state — local storage is full or unavailable.");
    }
  }

  function uid() {
    return Date.now().toString(36) + Math.random().toString(36).slice(2, 7);
  }

  function activeChat() {
    return chats.find((c) => c.id === activeId) || null;
  }

  function setStatus(text, ok = true) {
    if (!statusEl) return;
    statusEl.textContent = text;
    statusEl.dataset.ok = ok ? "true" : "false";
  }

  function applyTheme(name) {
    root.setAttribute("data-theme", ["light", "dark", "auto"].includes(name) ? name : "dark");
  }

  function setSidebarCollapsed(collapsed) {
    app.classList.toggle("collapsed", collapsed);
    settings.collapsed = collapsed;
    write(KEYS.settings, settings);
    if (openSidebarBtn) {
      openSidebarBtn.hidden = !collapsed;
      openSidebarBtn.disabled = !collapsed;
      openSidebarBtn.setAttribute("aria-expanded", String(!collapsed));
    }
    if (toggleSidebarBtn) {
      toggleSidebarBtn.setAttribute("aria-expanded", String(!collapsed));
    }
  }

  function clock(ts) {
    return new Date(ts || Date.now()).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  }

  function mdRender(text) {
    if (window.md) return window.md.render(text);
    return String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;")
      .replace(/>/g, "&gt;").replace(/\n/g, "<br>");
  }

  function scrollBottom() {
    messagesEl.scrollTop = messagesEl.scrollHeight;
  }

  // Image data URLs are session-only: don't bloat localStorage with them.
  function serializeChats() {
    return chats.map((c) => ({
      id: c.id,
      title: c.title,
      createdAt: c.createdAt,
      messages: c.messages.map((m) => {
        const copy = { role: m.role, content: m.content, ts: m.ts };
        if (m.reasoning) copy.reasoning = m.reasoning;
        if (m.tps) copy.tps = m.tps;
        return copy;
      }),
    }));
  }

  function renderSidebar() {
    chatList.textContent = "";
    if (!chats.length) {
      const empty = document.createElement("div");
      empty.className = "chat-empty";
      empty.textContent = "No chats yet — start one above.";
      chatList.appendChild(empty);
      return;
    }
    const ordered = chats.slice().sort((a, b) => (b.createdAt || 0) - (a.createdAt || 0));
    for (const chat of ordered) {
      const el = document.createElement("div");
      el.className = "chat-item" + (chat.id === activeId ? " active" : "");
      const title = document.createElement("span");
      title.className = "title";
      title.textContent = chat.title || "New chat";
      const time = document.createElement("span");
      time.className = "time";
      const last = chat.messages.length ? chat.messages[chat.messages.length - 1].ts : chat.createdAt;
      time.textContent = clock(last);
      el.append(title, time);
      el.addEventListener("click", () => {
        activeId = chat.id;
        write(KEYS.active, activeId);
        renderSidebar();
        renderMessages();
      });
      chatList.appendChild(el);
    }
  }

  function createChat() {
    const chat = { id: uid(), title: "New chat", createdAt: Date.now(), messages: [] };
    chats.push(chat);
    activeId = chat.id;
    write(KEYS.active, activeId);
    write(KEYS.chats, serializeChats());
    renderSidebar();
    renderMessages();
    input.focus();
    return chat;
  }

  function messageEl(m) {
    const wrap = document.createElement("div");
    wrap.className = "msg " + (m.role === "user" ? "user" : "assistant");

    const role = document.createElement("div");
    role.className = "role";
    role.textContent = m.role === "user" ? "You" : "Assistant";

    const bubble = document.createElement("div");
    bubble.className = "bubble" + (m.role === "assistant" ? " md" : "");

    const content = document.createElement("div");
    content.className = "content";
    if (m.role === "user") {
      content.textContent = m.content || "";
      if (m.images && m.images.length) {
        const imgs = document.createElement("div");
        imgs.className = "attachments";
        for (const src of m.images) {
          const img = document.createElement("img");
          img.src = src;
          imgs.appendChild(img);
        }
        content.appendChild(imgs);
      }
    } else {
      if (m.reasoning) {
        const think = document.createElement("div");
        think.className = "reasoning";
        think.textContent = m.reasoning;
        content.appendChild(think);
      }
      content.insertAdjacentHTML("beforeend", mdRender(m.content || ""));
    }

    const meta = document.createElement("div");
    meta.className = "meta";
    if (m.tps) meta.textContent = m.tps.toFixed(1) + " tok/s";

    bubble.append(content, meta);
    wrap.append(role, bubble);
    return wrap;
  }

  function renderMessages() {
    messagesEl.textContent = "";
    const chat = activeChat();
    if (!chat || !chat.messages.length) {
      const empty = document.createElement("div");
      empty.className = "empty";
      empty.innerHTML = "<h1>SimpleStudio</h1><p>A small, local chat studio. " +
        "Everything stays on this device.</p>";
      if (!loaded) {
        const hint = document.createElement("p");
        hint.className = "empty-hint";
        hint.textContent = "Load a model in the top bar to start chatting.";
        empty.appendChild(hint);
      }
      messagesEl.appendChild(empty);
      return;
    }
    for (const m of chat.messages) messagesEl.appendChild(messageEl(m));
    scrollBottom();
  }

  // Text-only until the image pipeline exists; the attach button is hidden.
  function toApiMessage(m) {
    return { role: m.role, content: m.content || "" };
  }

  async function consumeStream(body, onChunk) {
    const reader = body.getReader();
    const decoder = new TextDecoder();
    let buffer = "";
    let finished = false;
    try {
      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        let i;
        while ((i = buffer.indexOf("\n")) !== -1) {
          const line = buffer.slice(0, i).replace(/\r$/, "");
          buffer = buffer.slice(i + 1);
          if (!line.startsWith("data:")) continue;
          const data = line.slice(5).trim();
          if (data === "[DONE]") { finished = true; break; }
          try {
            const evt = JSON.parse(data);
            const choice = evt.choices && evt.choices[0];
            const delta = choice && choice.delta;
            onChunk(
              (delta && delta.content) || "",
              evt.usage,
              (delta && (delta.reasoning_content || delta.reasoning)) || ""
            );
          } catch (_) {
            // Ignore malformed / non-JSON events.
          }
        }
        if (finished) break;
      }
    } finally {
      try { reader.cancel(); } catch (_) {}
    }
  }

  function showNotice(text) {
    messagesEl.querySelectorAll(".notice").forEach((n) => n.remove());
    const el = document.createElement("div");
    el.className = "notice";
    el.textContent = text;
    messagesEl.appendChild(el);
    scrollBottom();
  }

  function setBusy(busy) {
    if (sendBtn) sendBtn.hidden = busy;
    if (stopBtn) stopBtn.hidden = !busy;
    // Do not let the model action kill the engine mid-stream.
    if (modelAction) modelAction.disabled = busy;
  }

  function chatErrorText(status, detail) {
    let message;
    if (status === 404 || status === 501) {
      message = "The configured engine did not accept the chat request. Check llama_server_path or the MLX Python path in Settings.";
    } else if (status === 502 || status === 503) {
      message = "The engine is unavailable. Check Settings and the Logs drawer.";
    } else if (status === 400) {
      message = "The engine rejected the request.";
    } else {
      message = "The chat request failed (HTTP " + status + "). Check Settings and the Logs drawer.";
    }
    return detail ? message + " " + detail : message;
  }

  async function send() {
    if (controller) return;
    if (!loaded) {
      showNotice("No model loaded — pick one in the top bar and press Load.");
      return;
    }
    const text = input.value.trim();
    if (!text && !pendingImages.length) return;
    controller = new AbortController();

    let chat = activeChat();
    if (!chat) chat = createChat();

    const userMsg = { role: "user", content: text, ts: Date.now() };
    if (pendingImages.length) userMsg.images = pendingImages.slice();
    chat.messages.push(userMsg);
    if ((!chat.title || chat.title === "New chat") && text) {
      chat.title = text.slice(0, 40);
    }
    const assistantMsg = { role: "assistant", content: "", ts: Date.now() };
    chat.messages.push(assistantMsg);

    input.value = "";
    autoGrow();
    clearImages();
    renderSidebar();
    renderMessages();
    setBusy(true);
    setStatus("Generating…");

    const last = messagesEl.lastElementChild;
    const contentEl = last && last.querySelector(".content");
    const metaEl = last && last.querySelector(".meta");
    // Reasoning models stream `reasoning_content` before any `content`; show
    // it so the UI doesn't look frozen while the model thinks.
    const reasoningEl = document.createElement("div");
    reasoningEl.className = "reasoning";
    reasoningEl.hidden = true;
    if (contentEl) contentEl.parentElement.insertBefore(reasoningEl, contentEl);
    const started = performance.now();
    let failed = false;
    let stopped = false;

    try {
      const payload = chat.messages.slice(0, -1).map(toApiMessage);
      const res = await fetch(chatEndpoint(), {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          model: loaded.name,
          messages: payload,
          stream: true,
        }),
        signal: controller.signal,
      });
      if (!res.ok || !res.body) {
        let detail = "";
        let code = "";
        try {
          const body = await res.json();
          detail = (body.error && body.error.message) || "";
          code = (body.error && body.error.code) || "";
        } catch (_) {}
        if (code === "no_model") refreshModels();
        throw new Error(
          code === "no_model"
            ? "No model is loaded. Pick one in the top bar and press Load."
            : chatErrorText(res.status, detail)
        );
      }
      await consumeStream(res.body, (delta, usage, reasoning) => {
        if (reasoning) {
          assistantMsg.reasoning = (assistantMsg.reasoning || "") + reasoning;
          reasoningEl.hidden = false;
          reasoningEl.textContent = assistantMsg.reasoning;
          scrollBottom();
        }
        if (delta) {
          assistantMsg.content += delta;
          if (contentEl) contentEl.innerHTML = mdRender(assistantMsg.content);
          scrollBottom();
        }
        if (usage) {
          const secs = (performance.now() - started) / 1000;
          const tokens = usage.completion_tokens ||
            (usage.completion_tokens_details && usage.completion_tokens_details.completion_tokens) || 0;
          if (tokens > 0 && secs > 0) {
            assistantMsg.tps = tokens / secs;
            if (metaEl) metaEl.textContent = assistantMsg.tps.toFixed(1) + " tok/s";
          }
        }
      });
      if (!assistantMsg.content && !assistantMsg.reasoning) {
        const notice = "The engine returned an empty response.";
        setStatus("Empty response", false);
        showNotice(notice);
        assistantMsg.content = "⚠ " + notice;
        if (contentEl) contentEl.innerHTML = mdRender(assistantMsg.content);
      }
    } catch (err) {
      if (err.name === "AbortError") {
        stopped = true;
      } else {
        failed = true;
        const message = err.message || "Request failed";
        setStatus("Error", false);
        showNotice(message);
        assistantMsg.content += (assistantMsg.content ? "\n\n" : "") + "⚠ " + message;
        if (contentEl) contentEl.innerHTML = mdRender(assistantMsg.content);
      }
    } finally {
      controller = null;
      setBusy(false);
      write(KEYS.chats, serializeChats());
      renderSidebar();
      updateModelControls();
      if (stopped) setStatus("Stopped", false);
      input.focus();
    }
  }

  function stop() {
    if (controller) controller.abort();
  }

  function autoGrow() {
    input.style.height = "auto";
    input.style.height = Math.min(input.scrollHeight, 160) + "px";
  }

  function clearImages() {
    pendingImages = [];
    attachPreview.textContent = "";
    attachPreview.hidden = true;
  }

  function renderImages() {
    attachPreview.textContent = "";
    attachPreview.hidden = pendingImages.length === 0;
    for (const src of pendingImages) {
      const img = document.createElement("img");
      img.src = src;
      attachPreview.appendChild(img);
    }
  }

  function selectedModel() {
    return models.find((model) => model.name === modelSelect.value) || null;
  }

  function renderModelOptions() {
    modelSelect.textContent = "";
    if (!models.length) {
      const option = document.createElement("option");
      option.value = "";
      option.textContent = "No models discovered";
      modelSelect.appendChild(option);
      return;
    }
    for (const model of models) {
      const option = document.createElement("option");
      option.value = model.name;
      const format = model.format ? " · " + String(model.format).toUpperCase() : "";
      const bad = model.runnable ? "" : " (unsupported)";
      option.textContent = model.name + format + bad;
      option.dataset.runnable = String(!!model.runnable);
      modelSelect.appendChild(option);
    }
    const preferred = loaded ? loaded.name : settings.model;
    const known = models.some((model) => model.name === preferred);
    if (known) {
      modelSelect.value = preferred;
    } else {
      const firstRunnable = models.find((model) => model.runnable) || models[0];
      modelSelect.value = firstRunnable.name;
    }
  }

  function updateModelControls() {
    if (!modelAction) return;
    const model = selectedModel();
    if (loaded) {
      modelAction.textContent = "Stop";
      modelAction.dataset.action = "stop";
      modelAction.disabled = false;
      modelAction.title = "Stop " + loaded.name;
      setStatus("● " + loaded.name + " loaded", true);
      return;
    }
    modelAction.textContent = "Load";
    modelAction.dataset.action = "load";
    modelAction.disabled = !(model && model.runnable);
    modelAction.title = model && !model.runnable
      ? model.reason || "This model cannot run with the bundled engine"
      : "Load the selected model";
    setStatus(models.length ? "No model loaded" : "No models discovered", false);
  }

  async function refreshModels() {
    try {
      const res = await fetch(apiBase + "/api/models", { cache: "no-store" });
      if (!res.ok) throw new Error("HTTP " + res.status);
      const data = await res.json();
      models = Array.isArray(data.models) ? data.models : [];
      loaded = data.loaded || null;
      renderModelOptions();
      updateModelControls();
    } catch (_) {
      models = [];
      loaded = null;
      modelSelect.textContent = "";
      const option = document.createElement("option");
      option.value = "";
      option.textContent = "API server offline";
      modelSelect.appendChild(option);
      updateModelControls();
      setStatus("API server offline — is SimpleStudio running?", false);
    }
  }

  async function toggleModel() {
    const action = modelAction.dataset.action;
    modelAction.disabled = true;
    try {
      if (action === "stop") {
        setStatus("Stopping…");
        const res = await fetch(apiBase + "/api/models/unload", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: "{}",
        });
        if (!res.ok) {
          const detail = await res.text().catch(() => "");
          throw new Error(detail || ("HTTP " + res.status));
        }
        showNotice("Model unloaded.");
      } else {
        const model = selectedModel();
        if (!model) return;
        if (!model.runnable) {
          showNotice(model.reason || "This model cannot run with the bundled engine.");
          return;
        }
        modelAction.textContent = "Loading…";
        setStatus("Loading " + model.name + "…");
        const res = await fetch(apiBase + "/api/models/load", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ name: model.name }),
        });
        const body = await res.json().catch(() => ({}));
        if (!res.ok) {
          throw new Error((body.error && (body.error.message || body.error)) || ("HTTP " + res.status));
        }
        settings.model = model.name;
        write(KEYS.settings, settings);
      }
      await refreshModels();
    } catch (err) {
      const message = typeof err.message === "string" ? err.message : "Model action failed";
      showNotice(message);
      setStatus(message, false);
      await refreshModels();
    } finally {
      updateModelControls();
    }
  }

  async function refreshLogs() {
    const nearBottom = logsBody.scrollHeight - logsBody.scrollTop - logsBody.clientHeight < 40;
    try {
      const res = await fetch(apiBase + "/api/logs?limit=300", { cache: "no-store" });
      if (!res.ok) throw new Error("HTTP " + res.status);
      const data = await res.json();
      const lines = Array.isArray(data.lines) ? data.lines : [];
      logsBody.textContent = lines
        .map((entry) => String(entry.ts || "").slice(11, 23) + " " +
          String(entry.source || "app").padEnd(5) + " " + (entry.line || ""))
        .join("\n");
      if (nearBottom) logsBody.scrollTop = logsBody.scrollHeight;
    } catch (err) {
      logsBody.textContent = "Could not read logs: " + (err.message || "unknown error");
    }
  }

  function openLogs() {
    refreshLogs();
    if (!logsDialog.open) logsDialog.showModal();
    if (!logsTimer) logsTimer = setInterval(refreshLogs, 2000);
  }

  function closeLogs() {
    if (logsTimer) {
      clearInterval(logsTimer);
      logsTimer = null;
    }
    if (logsDialog.open) logsDialog.close();
  }

  async function openSettings() {
    settingsError.hidden = true;
    try {
      const res = await fetch(apiBase + "/api/settings", { cache: "no-store" });
      if (!res.ok) throw new Error("HTTP " + res.status);
      const current = await res.json();
      setLlamaPath.value = current.llama_server_path || "";
      setLlamaPort.value = current.llama_port;
      setThreads.value = current.llama_threads;
      setMlxPython.value = current.mlx_python_path || "";
      setMlxPort.value = current.mlx_port;
      setServerPort.value = current.server_port;
      setAutostart.checked = !!current.auto_start_llama;
      setAutoStartMlx.checked = !!current.auto_start_mlx;
      settingsDialog.dataset.originalServerPort = String(current.server_port);
    } catch (err) {
      settingsError.textContent = "Could not read settings: " + (err.message || "unknown error");
      settingsError.hidden = false;
    }
    settingsDialog.showModal();
  }

  async function saveSettings() {
    settingsError.hidden = true;
    const patch = {
      llama_server_path: setLlamaPath.value.trim() || null,
      llama_port: Number(setLlamaPort.value),
      llama_threads: Number(setThreads.value),
      mlx_python_path: setMlxPython.value.trim() || null,
      mlx_port: Number(setMlxPort.value),
      server_port: Number(setServerPort.value),
      auto_start_llama: setAutostart.checked,
      auto_start_mlx: setAutoStartMlx.checked,
    };
    try {
      const res = await fetch(apiBase + "/api/settings", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(patch),
      });
      const body = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(body.error || ("HTTP " + res.status));
      const restart = String(patch.server_port) !== settingsDialog.dataset.originalServerPort;
      settingsDialog.close();
      showNotice(restart
        ? "Settings saved. Restart SimpleStudio to apply the new API port."
        : "Settings saved.");
    } catch (err) {
      settingsError.textContent = err.message || "Save failed";
      settingsError.hidden = false;
    }
  }

  // Wiring
  form.addEventListener("submit", (e) => { e.preventDefault(); send(); });
  stopBtn.addEventListener("click", stop);
  $("new-chat").addEventListener("click", createChat);
  toggleSidebarBtn.addEventListener("click", () => {
    setSidebarCollapsed(!app.classList.contains("collapsed"));
  });
  openSidebarBtn.addEventListener("click", () => setSidebarCollapsed(false));

  input.addEventListener("input", autoGrow);
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      send();
    }
  });

  messagesEl.addEventListener("click", async (e) => {
    const link = e.target.closest ? e.target.closest("a[href]") : null;
    if (link) {
      e.preventDefault();
      const href = link.getAttribute("href");
      if (!href) return;
      try {
        const invoke =
          window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke;
        if (invoke) await invoke("open_url", { url: href });
        else window.open(href, "_blank", "noopener,noreferrer");
      } catch (err) {
        showNotice("Could not open link: " + (err.message || err));
      }
      return;
    }

    const btn = e.target.closest(".copy-btn");
    if (!btn) return;
    const code = btn.parentElement.querySelector("pre code");
    if (!code) return;
    try {
      await navigator.clipboard.writeText(code.textContent);
      btn.textContent = "Copied";
    } catch (_) {
      btn.textContent = "Failed";
    }
    setTimeout(() => { btn.textContent = "Copy"; }, 1300);
  });

  attachBtn.addEventListener("click", () => imageInput.click());
  imageInput.addEventListener("change", async () => {
    for (const file of imageInput.files) {
      if (!file.type.startsWith("image/")) continue;
      pendingImages.push(await new Promise((resolve) => {
        const reader = new FileReader();
        reader.onload = () => resolve(reader.result);
        reader.readAsDataURL(file);
      }));
    }
    imageInput.value = "";
    renderImages();
  });

  themeSelect.addEventListener("change", (e) => {
    settings.theme = e.target.value;
    write(KEYS.settings, settings);
    applyTheme(settings.theme);
  });
  modelSelect.addEventListener("change", () => {
    settings.model = modelSelect.value;
    write(KEYS.settings, settings);
    updateModelControls();
  });

  modelAction.addEventListener("click", toggleModel);
  settingsBtn.addEventListener("click", openSettings);
  $("settings-cancel").addEventListener("click", () => settingsDialog.close());
  settingsForm.addEventListener("submit", (e) => {
    e.preventDefault();
    saveSettings();
  });
  logsBtn.addEventListener("click", openLogs);
  $("logs-close").addEventListener("click", closeLogs);
  logsDialog.addEventListener("close", closeLogs);
  $("logs-copy").addEventListener("click", async () => {
    const btn = $("logs-copy");
    try {
      await navigator.clipboard.writeText(logsBody.textContent || "");
      btn.textContent = "Copied";
    } catch (_) {
      btn.textContent = "Failed";
    }
    setTimeout(() => { btn.textContent = "Copy"; }, 1200);
  });

  // Init
  applyTheme(settings.theme);
  themeSelect.value = settings.theme;
  setSidebarCollapsed(!!settings.collapsed);
  renderSidebar();
  renderMessages();
  resolveApiBase().then(refreshModels);
  setInterval(() => {
    if (!controller) refreshModels();
  }, 15000);
  window.addEventListener("focus", () => {
    if (!controller) refreshModels();
  });
})();
