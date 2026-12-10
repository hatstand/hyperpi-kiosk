#!/bin/sh
# Set the fleet's boot splash to splash.png, via the BALENA_HOST_SPLASH_IMAGE fleet
# configuration variable. The balena supervisor on every device writes it to
# /mnt/boot/splash/balena-logo.png, and puts it back after host OS updates.
#
# Changing the variable reboots every device in the fleet once, so this only
# writes it when the value differs.
#
# Usage: BALENA_TOKEN=... BALENA_FLEET=<org>/<fleet> ./set-fleet-splash.sh
# Optional env: BALENA_API (https://api.balena-cloud.com)
set -eu
cd "$(dirname "$0")"

: "${BALENA_TOKEN:?set BALENA_TOKEN to a balena API key}"
: "${BALENA_FLEET:?set BALENA_FLEET to the fleet slug, e.g. myorg/hyperpi}"
API=${BALENA_API:-https://api.balena-cloud.com}/v7
NAME=BALENA_HOST_SPLASH_IMAGE

# The supervisor stores the image as a data URI, so compare against the same form.
VALUE="data:image/png;base64,$(base64 -w0 splash.png)"
# The dashboard caps this variable at about 10 kB; keep well inside it.
if [ "${#VALUE}" -gt 10000 ]; then
    echo "splash.png is too big for $NAME (${#VALUE} chars as base64, max 10000)" >&2
    exit 1
fi

# --fail-with-body: on an HTTP error, print the API's reason before failing.
api() {
    curl -sS --fail-with-body -H "Authorization: Bearer $BALENA_TOKEN" \
        -H 'Content-Type: application/json' "$@"
}

SLUG=$(printf %s "$BALENA_FLEET" | tr '[:upper:]' '[:lower:]')
# Capture each response before parsing it, so a failed request stops the script
# (in a pipeline, set -e only sees the last command's status).
FLEETS=$(api -G "$API/application" --data-urlencode "\$filter=slug eq '$SLUG'" \
    --data-urlencode '$select=id')
FLEET_ID=$(printf %s "$FLEETS" | jq -er '.d[0].id')

# All of the fleet's config variables, filtered as in balena's API docs; pick ours in jq.
VARS=$(api -G "$API/application_config_variable" \
    --data-urlencode "\$filter=application eq $FLEET_ID")
EXISTING=$(printf %s "$VARS" | jq -c --arg name "$NAME" '[.d[] | select(.name == $name)][0] // empty')

if [ -z "$EXISTING" ]; then
    echo "==> setting $NAME on $BALENA_FLEET (devices reboot once to apply it)"
    BODY=$(jq -cn --argjson app "$FLEET_ID" --arg name "$NAME" --arg value "$VALUE" \
        '{application: $app, name: $name, value: $value}')
    api -X POST "$API/application_config_variable" -d "$BODY" >/dev/null
elif [ "$(printf %s "$EXISTING" | jq -r .value)" = "$VALUE" ]; then
    echo "==> $NAME on $BALENA_FLEET is already up to date"
else
    echo "==> updating $NAME on $BALENA_FLEET (devices reboot once to apply it)"
    VAR_ID=$(printf %s "$EXISTING" | jq -r .id)
    BODY=$(jq -cn --arg value "$VALUE" '{value: $value}')
    api -X PATCH "$API/application_config_variable($VAR_ID)" -d "$BODY" >/dev/null
fi
