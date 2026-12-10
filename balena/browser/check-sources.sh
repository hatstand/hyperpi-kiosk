#!/bin/sh
# All kiosk page code is TypeScript in src/ and all styling is linted .css under
# www/. Fail if hand-written JavaScript creeps back in (committed .js under www/,
# inline <script> blocks), or if styles bypass the CSS files (<style> blocks,
# style="" attributes, or stylesheets built in TypeScript).
# (www/config.js is written at runtime by entrypoint.sh and is never committed.)
set -e
cd "$(dirname "$0")"
status=0

js=$(git ls-files -- 'www/*.js' 'www/**/*.js' '*.mjs' '*.cjs')
if [ -n "$js" ]; then
    echo "Committed JavaScript found; convert it to TypeScript under src/:"
    echo "$js" | sed 's/^/  /'
    status=1
fi

# Every <script> tag must load a file (src=...). Inline code can't be typechecked.
inline=$(grep -rnP '<script(?![^>]*\bsrc=)[^>]*>' www --include='*.html' || true)
if [ -n "$inline" ]; then
    echo "Inline <script> found; move the code to a .ts file under src/:"
    echo "$inline" | sed 's/^/  /'
    status=1
fi

# Styles live in .css files linked from the page, where Stylelint and Prettier see them.
inline_css=$(grep -rnPi '<style\b|\sstyle\s*=' www --include='*.html' || true)
if [ -n "$inline_css" ]; then
    echo "Inline CSS in a page; move it to a .css file and <link> it:"
    echo "$inline_css" | sed 's/^/  /'
    status=1
fi

# No stylesheets from TypeScript: no <style> elements, CSSStyleSheet, insertRule or
# cssText. Setting one computed value (el.style.left = ...) is fine.
ts_css=$(grep -rnP 'createElement\(\s*["'"'"'`]style|<style\b|CSSStyleSheet|adoptedStyleSheets|insertRule|\.cssText\b' src || true)
if [ -n "$ts_css" ]; then
    echo "CSS built in TypeScript; put it in a .css file under www/ and <link> it:"
    echo "$ts_css" | sed 's/^/  /'
    status=1
fi

# Every linked stylesheet must exist (config.js is the only generated file).
for page in www/*.html; do
    for href in $(grep -oP '<link\b[^>]*rel="stylesheet"[^>]*href="\K[^"]+' "$page"); do
        if [ ! -f "www/$href" ]; then
            echo "$page links missing stylesheet $href"
            status=1
        fi
    done
done

exit $status
