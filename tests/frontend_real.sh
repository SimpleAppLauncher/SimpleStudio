#!/bin/sh
# Verification for the no-JavaScript Tauri UI.
# The webview starts on a tiny static loading page, then Tauri navigates to the
# Rust/axum-rendered UI. There must be no client-side JavaScript anywhere.
set -e
cd "$(dirname "$0")/.."

fail=0

for f in frontend/dist/index.html src/api/ui.rs src/api/ui.css; do
    if [ ! -s "$f" ]; then
        echo "FAIL: $f missing or empty"; fail=1
    else
        echo "ok: $f ($(wc -c < "$f") bytes)"
    fi
done

if find frontend -type f -name '*.js' | grep -q .; then
    echo "FAIL: JavaScript files still exist under frontend/"; fail=1
else
    echo "ok: no JavaScript files under frontend/"
fi

if grep -Rqi '<script' frontend; then
    echo "FAIL: a <script> tag remains in the static UI"; fail=1
else
    echo "ok: no <script> tags in static UI"
fi

if grep -RniE 'Ask a question, draft something|Everything stays on this Mac|LOCAL WORKSPACE|Local workspace|empty-state-description' frontend; then
    echo "FAIL: removed copy remains in UI"; fail=1
else
    echo "ok: removed copy is absent"
fi

app_body_css=$(awk '
    /^\.app-body[[:space:]]*\{/ || /^body\.app-body[[:space:]]*\{/ { inside = 1 }
    inside { print }
    inside && /^[[:space:]]*\}/ { inside = 0 }
' src/api/ui.css)
page_css=$(awk '
    /^html[[:space:]]*\{/ || /^body[[:space:]]*\{/ { inside = 1 }
    inside { print }
    inside && /^[[:space:]]*\}/ { inside = 0 }
' src/api/ui.css)

scroll_ok=1
if [ -z "$app_body_css" ]; then
    echo "FAIL: .app-body rule missing (page could scroll)"; fail=1; scroll_ok=0
else
    for decl in 'height: 100vh' 'overflow: hidden'; do
        printf '%s\n' "$app_body_css" | grep -qF "$decl" || {
            echo "FAIL: .app-body is missing '$decl'"; fail=1; scroll_ok=0
        }
    done
fi
printf '%s\n%s\n' "$app_body_css" "$page_css" | grep -qF 'overscroll-behavior: none' || {
    echo "FAIL: page-level overscroll-behavior: none missing"; fail=1; scroll_ok=0
}
if [ "$scroll_ok" -eq 1 ]; then
    echo "ok: .app-body prevents page-level scrolling"
fi

grep -q 'action="/ui/onboarding"' src/api/ui.rs || { echo "FAIL: onboarding form missing"; fail=1; }
grep -q 'class="onboarding-detected"' src/api/ui.rs || { echo "FAIL: onboarding model detection missing"; fail=1; }
grep -q 'name="start_model"' src/api/ui.rs || { echo "FAIL: onboarding start button missing"; fail=1; }
grep -q 'local_model_views' src/models.rs || { echo "FAIL: runtime model discovery missing"; fail=1; }
grep -q '"/ui/chat"' src/api/ui.rs || { echo "FAIL: draft chat form missing"; fail=1; }
grep -q '"/ui/chat/{id}"' src/api/ui.rs || { echo "FAIL: existing chat form missing"; fail=1; }
grep -q 'class="chat-list"' src/api/ui.rs || { echo "FAIL: conversation library list missing"; fail=1; }
grep -q 'aria-current=' src/api/ui.rs || { echo "FAIL: active chat marker missing"; fail=1; }
grep -q 'Export JSON' src/api/ui.rs || { echo "FAIL: JSON export missing"; fail=1; }
grep -q 'Export Markdown' src/api/ui.rs || { echo "FAIL: Markdown export missing"; fail=1; }
grep -q 'name="max_tokens"' src/api/ui.rs || { echo "FAIL: max_tokens control missing"; fail=1; }
grep -q 'name="temperature"' src/api/ui.rs || { echo "FAIL: temperature control missing"; fail=1; }
grep -q 'name="stop"' src/api/ui.rs || { echo "FAIL: stop control missing"; fail=1; }
grep -q 'notice-error' src/api/ui.rs || { echo "FAIL: error notice missing"; fail=1; }
grep -q 'href="/ui/new-chat"' src/api/ui.rs || { echo "FAIL: new-chat link missing"; fail=1; }
grep -q 'action="/ui/model/load"' src/api/ui.rs || { echo "FAIL: model load form missing"; fail=1; }
grep -q 'action="/ui/model/unload"' src/api/ui.rs || { echo "FAIL: model unload form missing"; fail=1; }
grep -q 'server-control' src/api/ui.rs || { echo "FAIL: topbar server control missing"; fail=1; }
grep -q 'server-details' src/api/ui.rs || { echo "FAIL: developer server details missing"; fail=1; }
grep -q 'form="model-form"' src/api/ui.rs || { echo "FAIL: server start does not submit model form"; fail=1; }
grep -q '\.server-details' src/api/ui.css || { echo "FAIL: developer server details CSS missing"; fail=1; }
grep -q 'action="/ui/settings"' src/api/ui.rs || { echo "FAIL: settings form missing"; fail=1; }
grep -q 'name="model_dirs"' src/api/ui.rs || { echo "FAIL: models directory setting missing"; fail=1; }
grep -q '"/ui/docs"' src/api/ui.rs || { echo "FAIL: built-in server docs missing"; fail=1; }
grep -q 'docs-scroll' src/api/ui.css || { echo "FAIL: built-in server docs must scroll internally"; fail=1; }
grep -q 'SHA256SUMS.txt' scripts/build_macos_release.sh || { echo "FAIL: release build must emit checksums"; fail=1; }
grep -q 'action="/ui/download/search"' src/api/ui.rs || { echo "FAIL: model search form missing"; fail=1; }
grep -q 'action="/ui/download/start"' src/api/ui.rs || { echo "FAIL: model download form missing"; fail=1; }
grep -q 'model-card' src/api/ui.rs || { echo "FAIL: curated model catalog missing"; fail=1; }
grep -q 'value="high-contrast"' src/api/ui.rs || { echo "FAIL: high contrast theme option missing"; fail=1; }
grep -q 'theme-high-contrast' src/api/ui.css || { echo "FAIL: high contrast theme CSS missing"; fail=1; }
grep -q 'download-primary' src/api/ui.css || { echo "FAIL: high contrast downloader accent missing"; fail=1; }
# No logo marks; the product is text-only.
grep -Rq 'brand-mark' src/api frontend && { echo "FAIL: brand-mark logo markup/CSS remains"; fail=1; }
grep -Rq 'class="mark"' src/api frontend && { echo "FAIL: mark logo remains"; fail=1; }
grep -Rq '<div class="mark">S</div>' src/api frontend && { echo "FAIL: S logo remains"; fail=1; }

grep -q 'merge(super::ui::router())' src/api/server.rs || { echo "FAIL: UI routes not mounted"; fail=1; }
grep -q 'window.navigate' src/main.rs || { echo "FAIL: Tauri does not navigate to the Rust UI"; fail=1; }

exit $fail
