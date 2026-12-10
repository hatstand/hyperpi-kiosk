"""Wireless Tag OAuth2: sign in in the browser, catch the redirect on localhost."""

from __future__ import annotations

import http.server
import secrets
import urllib.parse
import webbrowser
from dataclasses import dataclass
from typing import TYPE_CHECKING, cast, override

import httpx

if TYPE_CHECKING:
    from collections.abc import Callable

AUTH_HOST = "https://www.mytaglist.com"
API_HOST = "https://wirelesstag.net"
PORT = 8765
REDIRECT = f"http://localhost:{PORT}/"
TIMEOUT_S = 30


class LoginError(Exception):
    pass


@dataclass(frozen=True)
class Tag:
    name: str
    temperature: float


def authorize_url(client_id: str, state: str) -> str:
    query = urllib.parse.urlencode({"client_id": client_id, "state": state, "redirect_uri": REDIRECT})
    return f"{AUTH_HOST}/oauth2/authorize.aspx?{query}"


def wait_for_code(state: str, port: int = PORT) -> str:
    """Serve localhost until the browser comes back with our state and a code."""
    result: dict[str, str] = {}

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            q = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query)
            ok = q.get("state", [""])[0] == state and "code" in q
            self.send_response(200 if ok else 400)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.end_headers()
            if ok:
                result["code"] = q["code"][0]
                self.wfile.write(b"Done. You can close this tab and go back to the terminal.")
            else:
                self.wfile.write(b"Missing code or wrong state; try again.")

        @override
        def log_message(self, format: str, *args: object) -> None:
            pass

    with http.server.HTTPServer(("127.0.0.1", port), Handler) as server:
        while "code" not in result:
            server.handle_request()
    return result["code"]


def exchange(client_id: str, client_secret: str, code: str, transport: httpx.BaseTransport | None = None) -> str:
    with httpx.Client(timeout=TIMEOUT_S, transport=transport) as http:
        resp = http.post(
            f"{AUTH_HOST}/oauth2/access_token.aspx",
            data={"client_id": client_id, "client_secret": client_secret, "code": code},
        )
    try:
        payload: object = resp.json()
    except ValueError:
        payload = None
    token = cast("dict[str, object]", payload).get("access_token") if isinstance(payload, dict) else None
    if resp.is_error or not isinstance(token, str) or not token:
        # Not the body: it may hold the token or the client secret on odd failures.
        msg = f"Wireless Tag didn't return a token ({resp.status_code}). Check the client ID and secret."
        raise LoginError(msg)
    return token


def list_tags(token: str, transport: httpx.BaseTransport | None = None) -> list[Tag]:
    """Check the token works by listing the selected Tag Manager's tags."""
    with httpx.Client(timeout=TIMEOUT_S, transport=transport) as http:
        resp = http.post(
            f"{API_HOST}/ethClient.asmx/GetTagList",
            json={},
            headers={"Authorization": f"Bearer {token}"},
        )
    payload: object = resp.json() if resp.content else None
    rows = cast("dict[str, object]", payload).get("d") if isinstance(payload, dict) else None
    if resp.is_error or not isinstance(rows, list):
        msg = f"The new token didn't work for GetTagList ({resp.status_code})"
        raise LoginError(msg)
    tags: list[Tag] = []
    for row in cast("list[object]", rows):
        if isinstance(row, dict):
            r = cast("dict[str, object]", row)
            temp = r.get("temperature")
            tags.append(Tag(str(r.get("name", "?")), float(temp) if isinstance(temp, int | float) else float("nan")))
    return tags


def login(client_id: str, client_secret: str, say: Callable[[str], None]) -> tuple[str, list[Tag]]:
    state = secrets.token_urlsafe(16)
    url = authorize_url(client_id, state)
    say(f"Opening your browser to sign in to Wireless Tag. If it doesn't open, visit:\n  {url}")
    webbrowser.open(url)
    token = exchange(client_id, client_secret, wait_for_code(state))
    return token, list_tags(token)
