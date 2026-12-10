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

Everything runs on one asyncio event loop: the pollers, the bookkeeping and
the HTTP server. Nothing is shared between threads, so nothing needs a lock.
(Providers that call blocking libraries do so through asyncio.to_thread and
only hand results back to the loop.)
"""

from __future__ import annotations

import asyncio
import contextlib
import datetime as dt
import json
import logging
import os
from http import HTTPStatus
from typing import Any

from pydantic import BaseModel

from health import HealthReport, Tracker
from providers import PollRecord, Provider, ProviderError, configured_providers

LOG = logging.getLogger("data")
PORT = int(os.environ.get("DATA_PORT", "8081"))
REQUEST_TIMEOUT = 5  # seconds to read a request before giving up on the client


def utcnow() -> dt.datetime:
    return dt.datetime.now(dt.UTC).replace(microsecond=0)


class ProviderIndex(BaseModel):
    providers: list[str]


class Sidecar:
    """The providers, their latest states and the bookkeeping behind /health.

    Owned by the event loop: every method runs on it, so state is never
    touched from two places at once.
    """

    def __init__(self, providers: list[Provider]) -> None:
        self.providers = {p.name: p for p in providers}
        self.records = {p.name: PollRecord() for p in providers}
        self.states: dict[str, dict[str, Any]] = {}
        self.tracker = Tracker()
        self.started_at = utcnow()

    def publish(self, name: str, state: dict[str, Any]) -> None:
        self.states[name] = state | {"checked_at": utcnow().isoformat()}

    async def run_provider(self, p: Provider) -> None:
        rec = self.records[p.name]
        self.publish(p.name, {"status": "starting"})
        while True:
            started = utcnow()
            delay = p.interval
            try:
                state = await p.poll()
            except ProviderError as e:
                LOG.warning("%s: %s", p.name, e.status)
                self.publish(p.name, {"status": e.status, "message": e.message})
                delay = e.retry_after or delay
                rec.last_error, rec.last_failure = e, None
                rec.consecutive_failures += 1
            except Exception as e:  # noqa: BLE001 - one bad poll must not stop the loop
                # Only the type: messages can carry URLs with secrets or personal data.
                LOG.warning("%s: poll failed (%s)", p.name, type(e).__name__)
                self.publish(p.name, self.states.get(p.name, {}) | {"error": type(e).__name__})
                rec.last_error, rec.last_failure = None, type(e).__name__
                rec.consecutive_failures += 1
            else:
                self.publish(p.name, {"status": "ok"} | state)
                rec.last_ok_at = started
                rec.last_error, rec.last_failure, rec.consecutive_failures = None, None, 0
            rec.last_attempt_at = started
            rec.next_poll_at = utcnow() + dt.timedelta(seconds=delay)
            await asyncio.sleep(delay)

    def health(self) -> HealthReport:
        now = utcnow()
        return HealthReport(
            checked_at=now,
            sources=tuple(
                self.tracker.report(p, self.records[name], now, self.started_at)
                for name, p in sorted(self.providers.items())
            ),
        )

    def respond(self, method: str, path: str) -> tuple[HTTPStatus, bytes]:
        if method != "GET":
            return HTTPStatus.METHOD_NOT_ALLOWED, b""
        name = path.split("?", 1)[0].strip("/")
        if not name:
            return HTTPStatus.OK, ProviderIndex(providers=sorted(self.states)).model_dump_json().encode()
        if name == "health":
            return HTTPStatus.OK, self.health().model_dump_json(exclude_none=True).encode()
        if name in self.states:
            # Each provider defines its own state; it is plain JSON-able data.
            return HTTPStatus.OK, json.dumps(self.states[name]).encode()
        return HTTPStatus.NOT_FOUND, b""

    async def handle(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        """A minimal HTTP/1.0 GET responder: one request per connection."""
        try:
            async with asyncio.timeout(REQUEST_TIMEOUT):
                request_line = await reader.readline()
                while (await reader.readline()).strip():  # skip headers
                    pass
            method, path, *_ = [*request_line.decode("latin-1").split(), "", ""]
            status, body = self.respond(method, path)
            head = [
                f"HTTP/1.0 {status.value} {status.phrase}",
                "Content-Type: application/json",
                "Cache-Control: no-store",
                # The kiosk page is a file:// URL, whose origin is "null".
                "Access-Control-Allow-Origin: *",
                f"Content-Length: {len(body)}",
                "Connection: close",
            ]
            writer.write(("\r\n".join(head) + "\r\n\r\n").encode() + body)
            await writer.drain()
        except (TimeoutError, ConnectionError):
            pass
        finally:
            writer.close()
            with contextlib.suppress(ConnectionError):
                await writer.wait_closed()

    async def serve(self, host: str = "127.0.0.1", port: int = PORT) -> asyncio.Server:
        return await asyncio.start_server(self.handle, host, port)


async def main() -> None:
    sidecar = Sidecar(configured_providers())
    names = ", ".join(sidecar.providers) or "none"
    LOG.info("Serving http://127.0.0.1:%d/ with providers: %s", PORT, names)
    async with await sidecar.serve(), asyncio.TaskGroup() as tasks:
        for p in sidecar.providers.values():
            tasks.create_task(sidecar.run_provider(p))
        await asyncio.Event().wait()


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO, format="data: %(message)s")
    asyncio.run(main())
