"""Local data sidecar for the kiosk page.

Some dashboard tiles need data the page can't fetch itself: APIs that need
secrets, logins or CORS the browser doesn't get. Each such source is a
provider in providers/. This server polls every configured provider on its
own interval and serves its latest result as JSON:

    GET http://127.0.0.1:8081/            -> {"providers": [names]}
    GET http://127.0.0.1:8081/<provider>  -> the provider's latest state
    GET http://127.0.0.1:8081/health      -> every provider's health (see health.py)

A provider's state always has "status" ("starting", "ok", or a provider
specific problem such as "login_needed") and "checked_at". When a poll fails
after an earlier success, the last good reading is kept and "error" is added,
so the page can show stale data with its age rather than nothing.
"""

from __future__ import annotations

import asyncio
import datetime as dt
import json
import logging
import os
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any, override

from health import Tracker
from providers import PollRecord, Provider, ProviderError, configured_providers

LOG = logging.getLogger("data")
PORT = int(os.environ.get("DATA_PORT", "8081"))

states_lock = threading.Lock()
states: dict[str, dict[str, Any]] = {}
records: dict[str, PollRecord] = {}
providers_by_name: dict[str, Provider] = {}
tracker = Tracker()
STARTED_AT = dt.datetime.now(dt.UTC)


def now_iso() -> str:
    return dt.datetime.now(dt.UTC).isoformat(timespec="seconds")


def health_report() -> dict[str, Any]:
    """Call with states_lock held."""
    now = dt.datetime.now(dt.UTC)
    return {
        "checked_at": now.isoformat(timespec="seconds"),
        "sources": [tracker.report(p, records[name], now, STARTED_AT) for name, p in sorted(providers_by_name.items())],
    }


def publish(name: str, state: dict[str, Any]) -> None:
    with states_lock:
        states[name] = state | {"checked_at": now_iso()}


async def run_provider(p: Provider) -> None:
    with states_lock:
        providers_by_name[p.name] = p
        rec = records[p.name] = PollRecord()
    publish(p.name, {"status": "starting"})
    while True:
        delay = p.interval
        started = dt.datetime.now(dt.UTC)
        try:
            state = await p.poll()
        except ProviderError as e:
            LOG.warning("%s: %s", p.name, e.status)
            publish(p.name, {"status": e.status, "message": e.message})
            delay = e.retry_after or delay
            with states_lock:
                rec.last_error, rec.last_failure = e, None
                rec.consecutive_failures += 1
        except Exception as e:  # noqa: BLE001 - one bad poll must not stop the loop
            # Only the type: messages can carry URLs with secrets or personal data.
            LOG.warning("%s: poll failed (%s)", p.name, type(e).__name__)
            with states_lock:
                last = states.get(p.name, {})
                rec.last_error, rec.last_failure = None, type(e).__name__
                rec.consecutive_failures += 1
            publish(p.name, last | {"error": type(e).__name__})
        else:
            publish(p.name, {"status": "ok"} | state)
            with states_lock:
                rec.last_ok_at = started
                rec.last_error, rec.last_failure, rec.consecutive_failures = None, None, 0
        with states_lock:
            rec.last_attempt_at = started
            rec.next_poll_at = dt.datetime.now(dt.UTC) + dt.timedelta(seconds=delay)
        await asyncio.sleep(delay)


class Handler(BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        name = self.path.split("?")[0].strip("/")
        with states_lock:
            if not name:
                body: Any = {"providers": sorted(states)}
            elif name == "health":
                body = health_report()
            elif name in states:
                body = states[name]
            else:
                self.send_error(404)
                return
            data = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Cache-Control", "no-store")
        # The kiosk page is a file:// URL, whose origin is "null".
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    @override
    def log_message(self, format: str, *args: Any) -> None:
        pass


async def main() -> None:
    providers = configured_providers()
    LOG.info("Serving http://127.0.0.1:%d/ with providers: %s", PORT, ", ".join(p.name for p in providers) or "none")
    server = ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    if providers:
        await asyncio.gather(*(run_provider(p) for p in providers))
    else:
        await asyncio.Event().wait()


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO, format="data: %(message)s")
    asyncio.run(main())
