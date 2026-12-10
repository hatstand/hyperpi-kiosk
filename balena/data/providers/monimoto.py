"""Monimoto motorbike tracker (unofficial cloud API).

Monimoto has no public API. This talks to the cloud API the Monimoto phone
app uses, as documented by the community Home Assistant integration
https://github.com/Memphius/monimoto_hassio, so it can break whenever
Monimoto changes their app.

Signing in needs a code that Monimoto emails you, so it's done once on a
laptop with this same file (standard library only):

    MONIMOTO_APP_BASIC_AUTH='user:pass' \\
        python3 balena/data/providers/monimoto.py login you@example.com

That prints a refresh token for the balena device variable
MONIMOTO_REFRESH_TOKEN. The provider then keeps its tokens refreshed in its
data dir; setting a new MONIMOTO_REFRESH_TOKEN replaces them.

Device variables:
  MONIMOTO_APP_BASIC_AUTH  "user:pass" HTTP basic credentials the Monimoto app
                           sends on its /auth calls (BASIC_AUTH_USER and
                           BASIC_AUTH_PASS in the integration's const.py).
  MONIMOTO_REFRESH_TOKEN   from ``login`` above.
  MONIMOTO_API_HOST        optional, default https://octopus-lb.monimoto.com
  MONIMOTO_INTERVAL        optional poll interval in seconds, default 600
"""

from __future__ import annotations

import asyncio
import base64
import hashlib
import json
import os
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

if __package__ in (None, ""):  # run as a script for `login`
    sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from providers import Provider, ProviderError  # noqa: E402

DEFAULT_API_HOST = "https://octopus-lb.monimoto.com"
# The app treats access tokens as good for about 7.5 hours; refresh a bit early.
ACCESS_TOKEN_LIFETIME_S = 7 * 3600
TIMEOUT_S = 20


class AuthRejected(Exception):
    """Monimoto rejected our credentials or refresh token."""


class ApiError(Exception):
    pass


def _request(method: str, url: str, headers: dict[str, str], body: Any = None) -> tuple[int, Any]:
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(url, data=data, method=method)
    req.add_header("Accept", "application/json")
    req.add_header("Accept-Language", "en")
    if data is not None:
        req.add_header("Content-Type", "application/json")
    for k, v in headers.items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=TIMEOUT_S) as resp:
            status, raw = resp.status, resp.read()
    except urllib.error.HTTPError as e:
        status, raw = e.code, e.read()
    try:
        return status, (json.loads(raw) if raw else None)
    except ValueError:
        return status, None


class MonimotoClient:
    def __init__(self, basic_auth: str, api_host: str = DEFAULT_API_HOST) -> None:
        self.api_host = api_host.rstrip("/")
        self._basic = "Basic " + base64.b64encode(basic_auth.encode()).decode()

    def _auth_post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        status, payload = _request("POST", self.api_host + path, {"Authorization": self._basic}, body)
        if status in (400, 401, 403):
            raise AuthRejected(f"{path} returned {status}")
        if status >= 300 or not isinstance(payload, dict):
            raise ApiError(f"{path} returned {status}")
        return payload

    def request_login(self, email: str) -> dict[str, Any]:
        """Starts email login: Monimoto emails a code. Returns the challenge."""
        return self._auth_post(
            "/auth/login",
            {"email": email.strip().lower(), "firebase_user_id": None, "language": "en", "phone": None},
        )

    def confirm_login(self, challenge: dict[str, Any], code: int) -> dict[str, Any]:
        return self._auth_post(
            "/auth/confirm",
            {
                "uid": challenge["uid"],
                "email_challenge": challenge.get("email_challenge"),
                "email_code": code,
                "sms_challenge": None,
                "sms_code": None,
            },
        )

    def refresh(self, refresh_token: str) -> dict[str, Any]:
        return self._auth_post("/auth/tokens", {"refresh_token": refresh_token})

    def get(self, path: str, access_token: str) -> tuple[int, Any]:
        return _request("GET", self.api_host + path, {"Authorization": f"Bearer {access_token}"})


class TokenStore:
    """The newest tokens, on disk so a rotated refresh token survives restarts.

    Remembers (by hash) which MONIMOTO_REFRESH_TOKEN seeded it, so setting a
    new one after logging in again replaces the stored tokens.
    """

    def __init__(self, path: Path, seed_token: str) -> None:
        self.path = path
        seed = hashlib.sha256(seed_token.encode()).hexdigest()
        try:
            self.state: dict[str, Any] = json.loads(path.read_text())
        except (OSError, ValueError):
            self.state = {}
        if self.state.get("seed") != seed:
            self.state = {"seed": seed, "refresh_token": seed_token}
            self.save()

    def save(self) -> None:
        tmp = self.path.with_suffix(".tmp")
        tmp.write_text(json.dumps(self.state))
        tmp.chmod(0o600)
        tmp.replace(self.path)


def _num(v: Any) -> float | None:
    return v if isinstance(v, (int, float)) and not isinstance(v, bool) else None


def summarize_device(d: dict[str, Any]) -> dict[str, Any]:
    """Reduces a /devices entry to what the tile shows."""
    keys = d.get("keys") or []
    last_known = d.get("last_known_location") or {}
    coords = ((last_known.get("location") or {}).get("gps") or {}).get("coordinates") or {}
    reports = d.get("reports") or []
    report = reports[0] if reports else {}
    return {
        "name": d.get("mm_name") or d.get("blename") or "Monimoto",
        "state": d.get("device_status_label"),
        "tracking": bool(d.get("tracking")),
        "battery_pct": _num(d.get("battery_percentage")),
        "battery_low": bool(d.get("battery_low")),
        "charging": bool(d.get("battery_charging")),
        "fob_battery_pct": _num(keys[0].get("battery")) if keys else None,
        "temperature_c": _num(d.get("temperature")),
        "last_report_at": _num(report.get("time")),  # unix seconds
        "last_message": report.get("message_text"),
        "location": {
            "lat": _num(coords.get("latitude")),
            "lon": _num(coords.get("longitude")),
            "updated_at": last_known.get("updated_at"),  # ISO 8601
        }
        if coords
        else None,
    }


class MonimotoProvider(Provider):
    name = "monimoto"

    def __init__(self, client: MonimotoClient, refresh_token: str, interval: int) -> None:
        self.client = client
        self.interval = interval
        self.store = TokenStore(self.data_dir / "tokens.json", refresh_token)

    def _refresh_access(self) -> str:
        try:
            tokens = self.client.refresh(self.store.state["refresh_token"])
        except AuthRejected:
            raise ProviderError(
                "login_needed",
                "Monimoto sign-in expired: run the login script and update MONIMOTO_REFRESH_TOKEN",
                retry_after=3600,
            ) from None
        self.store.state.update(
            access_token=tokens["access_token"],
            # Keep the old refresh token if the server doesn't rotate it.
            refresh_token=tokens.get("refresh_token") or self.store.state["refresh_token"],
            expires_at=time.time() + ACCESS_TOKEN_LIFETIME_S,
        )
        self.store.save()
        return tokens["access_token"]

    def _access_token(self) -> str:
        s = self.store.state
        if s.get("access_token") and s.get("expires_at", 0) > time.time():
            return s["access_token"]
        return self._refresh_access()

    def _fetch(self) -> dict[str, Any]:
        status, payload = self.client.get("/devices", self._access_token())
        if status == 401:
            status, payload = self.client.get("/devices", self._refresh_access())
        if status >= 300 or not isinstance(payload, list):
            raise ApiError(f"/devices returned {status}")
        return {"devices": [summarize_device(d) for d in payload]}

    async def poll(self) -> dict[str, Any]:
        return await asyncio.to_thread(self._fetch)


def _client_from_env() -> MonimotoClient | None:
    basic = os.environ.get("MONIMOTO_APP_BASIC_AUTH", "").strip()
    if ":" not in basic:
        return None
    return MonimotoClient(basic, os.environ.get("MONIMOTO_API_HOST") or DEFAULT_API_HOST)


def create() -> MonimotoProvider | None:
    client = _client_from_env()
    refresh_token = os.environ.get("MONIMOTO_REFRESH_TOKEN", "").strip()
    if client is None or not refresh_token:
        return None
    return MonimotoProvider(client, refresh_token, int(os.environ.get("MONIMOTO_INTERVAL", "600")))


def _login(email: str) -> int:
    client = _client_from_env()
    if client is None:
        print("Set MONIMOTO_APP_BASIC_AUTH='user:pass' first (see this file's docstring).", file=sys.stderr)
        return 2
    challenge = client.request_login(email)
    print(f"Monimoto has emailed a code to {email}.", file=sys.stderr)
    tokens = client.confirm_login(challenge, int(input("Code: ").strip()))
    if not tokens.get("refresh_token"):
        print("Login worked but Monimoto returned no refresh token.", file=sys.stderr)
        return 1
    print("\nSet this as the balena device variable MONIMOTO_REFRESH_TOKEN:\n", file=sys.stderr)
    print(tokens["refresh_token"])
    return 0


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "login":
        sys.exit(_login(sys.argv[2]))
    print(__doc__, file=sys.stderr)
    sys.exit(2)
