#!/bin/sh
# All kiosk page code is TypeScript in src/. Fail if hand-written JavaScript
# creeps back in: committed .js under www/, or inline <script> blocks in pages.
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

exit $status
