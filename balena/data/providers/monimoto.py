"""Monimoto motorbike tracker (unofficial cloud API).

Monimoto has no public API. This talks to the cloud API the Monimoto phone
app uses, as documented by the community Home Assistant integration
https://github.com/Memphius/monimoto_hassio, so it can break whenever
Monimoto changes their app.

Signing in needs a code that Monimoto emails you, so it's done once on your
computer, with ``kiosk-creds login monimoto`` (tools/creds) or with this file:

    MONIMOTO_APP_BASIC_AUTH='user:pass' \\
        python3 balena/data/providers/monimoto.py login you@example.com

That gives a refresh token for the balena device variable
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
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any, override

if __package__ in (None, ""):  # run as a script for `login`
    sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from providers import Fix, Issue, PollRecord, Provider, ProviderError, Severity

DEFAULT_API_HOST = "https://octopus-lb.monimoto.com"
# The app treats access tokens as good for about 7.5 hours; refresh a bit early.
ACCESS_TOKEN_LIFETIME_S = 7 * 3600
TIMEOUT_S = 20
HTTP_UNAUTHORIZED = 401
HTTP_REJECTED = frozenset({400, 401, 403})
HTTP_ERROR_FROM = 300
LOW_BATTERY_PCT = 20
# Trackers check in at least daily; this long without a report means trouble.
SILENT_AFTER_S = 2 * 24 * 3600


class AuthRejectedError(Exception):
    """Monimoto rejected our credentials or refresh token."""


class ApiError(Exception):
    pass


def _request(method: str, url: str, headers: dict[str, str], body: object = None) -> tuple[int, object]:
    data = None if body is None else json.dumps(body).encode()
    if urllib.parse.urlsplit(url).scheme not in {"https", "http"}:
        msg = "Monimoto API host must be an http(s) URL"
        raise ApiError(msg)
    req = urllib.request.Request(url, data=data, method=method)  # noqa: S310 - scheme checked above
    req.add_header("Accept", "application/json")
    req.add_header("Accept-Language", "en")
    if data is not None:
        req.add_header("Content-Type", "application/json")
    for k, v in headers.items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=TIMEOUT_S) as resp:  # noqa: S310 - scheme checked above
            status, raw = int(resp.status), bytes(resp.read())
    except urllib.error.HTTPError as e:
        status, raw = int(e.code), bytes(e.read())
    try:
        payload: object = json.loads(raw) if raw else None
    except ValueError:
        payload = None
    return status, payload


class MonimotoClient:
    def __init__(self, basic_auth: str, api_host: str = DEFAULT_API_HOST) -> None:
        self.api_host = api_host.rstrip("/")
        self._basic = "Basic " + base64.b64encode(basic_auth.encode()).decode()

    def _auth_post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        status, payload = _request("POST", self.api_host + path, {"Authorization": self._basic}, body)
        if status in HTTP_REJECTED:
            msg = f"{path} returned {status}"
            raise AuthRejectedError(msg)
        if status >= HTTP_ERROR_FROM or not isinstance(payload, dict):
            msg = f"{path} returned {status}"
            raise ApiError(msg)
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

    def get(self, path: str, access_token: str) -> tuple[int, object]:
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


def _num(v: object) -> float | None:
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


def _str(v: object) -> str:
    if not isinstance(v, str) or not v:
        msg = "Monimoto returned no token"
        raise ApiError(msg)
    return v


class MonimotoProvider(Provider):
    name = "monimoto"
    label = "Monimoto bike tracker"
    creds_service = "monimoto"
    token_var = "MONIMOTO_REFRESH_TOKEN"  # noqa: S105 - a variable name, not a secret

    def __init__(self, client: MonimotoClient, refresh_token: str, interval: int) -> None:
        self.client = client
        self.interval = interval
        self.store = TokenStore(self.data_dir / "tokens.json", refresh_token)
        # Facts from the latest good poll that health() reports on, so it needs no network.
        self.devices: list[dict[str, Any]] = []
        self.sim_deactivated: list[str] = []

    def _refresh_access(self) -> str:
        try:
            tokens = self.client.refresh(self.store.state["refresh_token"])
        except AuthRejectedError:
            raise ProviderError(
                "login_needed",
                "Monimoto refused the saved login. Run `kiosk-creds login monimoto`.",
                retry_after=3600,
            ) from None
        access = _str(tokens.get("access_token"))
        self.store.state.update(
            access_token=access,
            # Keep the old refresh token if the server doesn't rotate it.
            refresh_token=tokens.get("refresh_token") or self.store.state["refresh_token"],
            expires_at=time.time() + ACCESS_TOKEN_LIFETIME_S,
        )
        self.store.save()
        return access

    def _access_token(self) -> str:
        s = self.store.state
        access = s.get("access_token")
        if isinstance(access, str) and access and s.get("expires_at", 0) > time.time():
            return access
        return self._refresh_access()

    def _fetch(self) -> dict[str, Any]:
        status, payload = self.client.get("/devices", self._access_token())
        if status == HTTP_UNAUTHORIZED:
            status, payload = self.client.get("/devices", self._refresh_access())
        if status >= HTTP_ERROR_FROM or not isinstance(payload, list):
            msg = f"/devices returned {status}"
            raise ApiError(msg)
        raw = [d for d in payload if isinstance(d, dict)]
        devices = [summarize_device(d) for d in raw]
        self.devices = devices
        self.sim_deactivated = [
            str(s["name"]) for d, s in zip(raw, devices, strict=True) if d.get("sim_is_deactivated")
        ]
        return {"devices": devices}

    @override
    async def poll(self) -> dict[str, Any]:
        return await asyncio.to_thread(self._fetch)

    @override
    def health(self, record: PollRecord) -> list[Issue]:
        return tracker_issues(self.devices, self.sim_deactivated, time.time())


def tracker_issues(devices: list[dict[str, Any]], sim_deactivated: list[str], now: float) -> list[Issue]:
    """Problems only the tracker knows about, from the latest good poll."""
    issues = [
        Issue(
            code="sim_deactivated",
            severity=Severity.NEEDS_YOU,
            title=f"{name}: tracker SIM deactivated",
            detail="The tracker can't report until its subscription or SIM is sorted out.",
            fix=Fix(kind="text", text="Check the subscription in the Monimoto app."),
        )
        for name in sim_deactivated
    ]
    for d in devices:
        name = str(d.get("name"))
        pct = _num(d.get("battery_pct"))
        if d.get("battery_low") or (pct is not None and pct <= LOW_BATTERY_PCT):
            issues.append(
                Issue(
                    code="tracker_battery_low",
                    severity=Severity.SOON,
                    title=f"{name}: tracker battery low",
                    detail=f"{round(pct)}% left" if pct is not None else None,
                    fix=Fix(kind="text", text="Charge the Monimoto tracker."),
                )
            )
        fob = _num(d.get("fob_battery_pct"))
        if fob is not None and fob <= LOW_BATTERY_PCT:
            issues.append(
                Issue(
                    code="fob_battery_low",
                    severity=Severity.SOON,
                    title=f"{name}: key fob battery low",
                    detail=f"{round(fob)}% left",
                    fix=Fix(kind="text", text="Replace the Monimoto key fob battery."),
                )
            )
        last = _num(d.get("last_report_at"))
        if last is not None and now - last > SILENT_AFTER_S:
            days = int((now - last) // 86400)
            issues.append(
                Issue(
                    code="tracker_silent",
                    severity=Severity.SOON,
                    title=f"{name}: no tracker report for {days} days",
                    detail="It may be out of battery or out of mobile coverage.",
                )
            )
    return issues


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
    match sys.argv[1:]:
        case ["login", email]:
            sys.exit(_login(email))
        case _:
            pass
    print(__doc__, file=sys.stderr)
    sys.exit(2)
