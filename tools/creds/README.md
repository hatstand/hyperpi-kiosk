# kiosk-creds

Log in to the kiosk's services on your own computer and store the resulting
credentials straight into balena as service variables. Nothing to copy and
paste, and nothing secret is printed, logged or written to disk here.

## Setup

You need [uv](https://docs.astral.sh/uv/) and a balena login:

    balena login            # or: export BALENA_API_KEY=<an API key from the dashboard>

kiosk-creds reads the token the balena CLI saved (`~/.balena/token`), or
`BALENA_API_KEY`. It doesn't need the balena CLI itself.

## Use

From this directory (or anywhere, with `uv run --project tools/creds`):

    uv run kiosk-creds status                     # what's set, and where (never the values)
    uv run kiosk-creds login porsche              # PORSCHE_TOKEN (+ PORSCHE_VIN)
    uv run kiosk-creds login monimoto             # MONIMOTO_REFRESH_TOKEN (+ MONIMOTO_APP_BASIC_AUTH)
    uv run kiosk-creds login wirelesstag          # WIRELESSTAG_TOKEN
    uv run kiosk-creds login google-places        # KIOSK_EV_GOOGLE_KEY

Each `login` asks where the variables should go: one device, or every device in
the fleet (default fleet `gh_hatstand/hyperpi`; change it with `--fleet` or
`KIOSK_BALENA_FLEET`). Skip the question with `--device <name or uuid>` or
`--all-devices`. `--dry-run` logs in but changes nothing.

Variables are scoped to the service that reads them (`data` for the provider
tokens, `browser` for `KIOSK_*`). balena restarts that service when a value
changes. Each token login also sets `<SERVICE>_TOKEN_ISSUED_AT` (ISO 8601, UTC)
so the kiosk can show how long ago you logged in.

| Command | Needs from you |
| --- | --- |
| `login porsche` | Porsche ID email and password (sent only to Porsche; 2FA accounts aren't supported), and a captcha if Porsche asks, shown in your browser |
| `login monimoto` | The Monimoto app's API credentials (`user:pass`, reused from balena if already set), your account email, and the code Monimoto emails you |
| `login wirelesstag` | Client ID and secret of an app you register at <https://www.wirelesstag.net/eth/oauth2_apps.html> with redirect URI `http://localhost:8765/`; you then sign in in your browser |
| `login google-places` | A Google Cloud API key restricted to the Places API (New) |

## Development

    uv sync
    uv run ruff format --check . && uv run ruff check .   # ruff with every rule on
    uv run ty check                                       # every ty rule is an error
    uv run pytest

The tests run against an in-memory fake of the balena API
(`tests/fake_balena.py`), so they need no network or balena account.
