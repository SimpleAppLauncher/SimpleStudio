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

grep -q 'action="/ui/onboarding"' src/api/ui.rs || { echo "FAIL: onboarding form missing"; fail=1; }
grep -q 'action="/ui/chat"' src/api/ui.rs || { echo "FAIL: chat form missing"; fail=1; }
grep -q 'action="/ui/new-chat"' src/api/ui.rs || { echo "FAIL: new-chat form missing"; fail=1; }
grep -q 'action="/ui/model/load"' src/api/ui.rs || { echo "FAIL: model load form missing"; fail=1; }
grep -q 'action="/ui/model/unload"' src/api/ui.rs || { echo "FAIL: model unload form missing"; fail=1; }
grep -q 'action="/ui/settings"' src/api/ui.rs || { echo "FAIL: settings form missing"; fail=1; }
grep -q 'action="/ui/download/search"' src/api/ui.rs || { echo "FAIL: model search form missing"; fail=1; }
grep -q 'action="/ui/download/start"' src/api/ui.rs || { echo "FAIL: model download form missing"; fail=1; }
grep -q 'class="model-card"' src/api/ui.rs || { echo "FAIL: curated model catalog missing"; fail=1; }
grep -q 'merge(super::ui::router())' src/api/server.rs || { echo "FAIL: UI routes not mounted"; fail=1; }
grep -q 'window.navigate' src/main.rs || { echo "FAIL: Tauri does not navigate to the Rust UI"; fail=1; }

exit $fail
