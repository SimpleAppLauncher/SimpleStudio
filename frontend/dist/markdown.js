/* Tiny markdown renderer: headings, emphasis, code, links, lists, quotes. */
(function () {
  "use strict";

  function escapeHtml(s) {
    return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  }

  function escapeAttr(s) {
    return String(s).replace(/"/g, "&quot;").replace(/'/g, "&#39;");
  }

  // Inline formatting. `s` is already HTML-escaped.
  function inline(s) {
    var codes = [];
    s = s.replace(/`([^`]+)`/g, function (m, c) {
      codes.push(c);
      return "\u0000" + (codes.length - 1) + "\u0000";
    });
    s = s
      .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
      .replace(/(^|[^*])\*([^*]+)\*/g, "$1<em>$2</em>")
      .replace(/\[([^\]]+)\]\(((?:[^()]|\([^()]*\))*)\)/g, function (m, t, u) {
        var safe = /^(https?:\/\/|\/|#|mailto:)/i.test(u) && !/[\s"'<>]/.test(u);
        return safe
          ? '<a href="' + escapeAttr(u) + '" target="_blank" rel="noopener noreferrer">' + t + "</a>"
          : t;
      });
    return s.replace(/\u0000(\d+)\u0000/g, function (m, i) {
      return "<code>" + codes[+i] + "</code>";
    });
  }

  // Block formatting for text outside fenced code blocks.
  function block(lines) {
    var out = [], para = [], list = null, quote = false;

    function flushPara() {
      if (para.length) {
        out.push("<p>" + para.map(inline).join("<br>") + "</p>");
        para = [];
      }
    }
    function closeList() {
      if (list) { out.push("</" + list + ">"); list = null; }
    }
    function closeQuote() {
      if (quote) { out.push("</blockquote>"); quote = false; }
    }
    function flushAll() { flushPara(); closeList(); closeQuote(); }

    for (var i = 0; i < lines.length; i++) {
      var line = lines[i];
      if (!line.trim()) { flushAll(); continue; }

      var h = line.match(/^(#{1,6})[ \t]+(.*)$/);
      if (h) {
        flushAll();
        var n = h[1].length;
        out.push("<h" + n + ">" + inline(escapeHtml(h[2])) + "</h" + n + ">");
        continue;
      }

      var q = line.match(/^>[ \t]?(.*)$/);
      if (q) {
        flushPara(); closeList();
        if (!quote) { out.push("<blockquote>"); quote = true; }
        out.push("<p>" + inline(escapeHtml(q[1])) + "</p>");
        continue;
      }

      var ul = line.match(/^[\t ]*[-*+][ \t]+(.*)$/);
      var ol = line.match(/^[\t ]*\d+[.)][ \t]+(.*)$/);
      if (ul || ol) {
        flushPara(); closeQuote();
        var tag = ul ? "ul" : "ol";
        if (list !== tag) { closeList(); out.push("<" + tag + ">"); list = tag; }
        out.push("<li>" + inline(escapeHtml((ul || ol)[1])) + "</li>");
        continue;
      }

      closeList(); closeQuote();
      para.push(escapeHtml(line));
    }
    flushAll();
    return out.join("");
  }

  function render(src) {
    if (src == null) return "";
    var text = String(src).replace(/\r\n?/g, "\n");
    // Split on fenced blocks: [text, lang, body, text, lang, body, ...]
    var parts = text.split(/^```([A-Za-z0-9_+#.-]*)[^\n]*\n([\s\S]*?)^```[ \t]*$/m);
    var html = "";
    for (var i = 0; i < parts.length; i += 3) {
      html += block(parts[i].split("\n"));
      if (i + 2 < parts.length) {
        var lang = parts[i + 1] || "";
        var body = parts[i + 2].replace(/\n$/, "");
        html += '<div class="code-block"><button class="copy-btn" type="button">Copy</button>' +
          "<pre><code" + (lang ? ' class="lang-' + lang + '"' : "") + ">" +
          escapeHtml(body) + "</code></pre></div>";
      }
    }
    return html;
  }

  window.md = { render: render };
  window.renderMarkdown = render;
})();
