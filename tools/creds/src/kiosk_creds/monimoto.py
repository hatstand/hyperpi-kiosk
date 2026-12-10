"""Monimoto's emailed-code login (unofficial app API; see balena/data/providers/monimoto.py)."""

from __future__ import annotations

from dataclasses import dataclass
from typing import cast

import httpx

API_HOST = "https://octopus-lb.monimoto.com"
TIMEOUT_S = 20


class LoginError(Exception):
    pass


def server_message(resp: httpx.Response) -> str:
    """Monimoto's own error text, if its JSON body has one (never the raw body)."""
    try:
        payload: object = resp.json()
    except ValueError:
        return ""
    if not isinstance(payload, dict):
        return ""
    for key in ("message", "error_description", "error", "detail", "msg"):
        value = payload.get(key)
        if isinstance(value, str) and value.strip():
            return f": {value.strip()[:160]}"
    return ""


@dataclass(frozen=True)
class Challenge:
    uid: object
    email_challenge: object


class MonimotoAuth:
    def __init__(
        self, app_basic_auth: str, api_host: str = API_HOST, transport: httpx.BaseTransport | None = None
    ) -> None:
        user, sep, password = app_basic_auth.partition(":")
        if not sep:
            msg = "The Monimoto app credentials must look like user:pass"
            raise LoginError(msg)
        self._http = httpx.Client(
            base_url=api_host,
            auth=httpx.BasicAuth(user, password),
            headers={"Accept": "application/json", "Accept-Language": "en"},
            timeout=TIMEOUT_S,
            transport=transport,
        )

    def close(self) -> None:
        self._http.close()

    def _post(self, path: str, body: dict[str, object]) -> dict[str, object]:
        try:
            resp = self._http.post(path, json=body)
        except httpx.HTTPError as e:
            msg = f"Could not reach Monimoto ({type(e).__name__})"
            raise LoginError(msg) from e
        if resp.status_code in {400, 401, 403}:
            msg = (
                f"Monimoto refused {path} ({resp.status_code}{server_message(resp)}). "
                "Check the app credentials, email or code."
            )
            raise LoginError(msg)
        if resp.is_error:
            msg = f"Monimoto {path} returned {resp.status_code}{server_message(resp)}"
            raise LoginError(msg)
        try:
            payload: object = resp.json() if resp.content else None
        except ValueError:
            payload = None
        if not isinstance(payload, dict):
            msg = f"Monimoto {path} returned {resp.status_code} without a JSON object"
            raise LoginError(msg)
        return cast("dict[str, object]", payload)

    def request_code(self, email: str) -> Challenge:
        """Monimoto emails a code to the address."""
        body: dict[str, object] = {
            "email": email.strip().lower(),
            "firebase_user_id": None,
            "language": "en",
            "phone": None,
        }
        payload = self._post("/auth/login", body)
        if "uid" not in payload:
            msg = "Monimoto didn't start a login for that email"
            raise LoginError(msg)
        return Challenge(payload["uid"], payload.get("email_challenge"))

    def confirm(self, challenge: Challenge, code: str) -> str:
        """Exchanges the emailed code for a refresh token."""
        if not code.strip().isdigit():
            msg = "The Monimoto code is a number"
            raise LoginError(msg)
        payload = self._post(
            "/auth/confirm",
            {
                "uid": challenge.uid,
                "email_challenge": challenge.email_challenge,
                "email_code": int(code.strip()),
                "sms_challenge": None,
                "sms_code": None,
            },
        )
        token = payload.get("refresh_token")
        if not isinstance(token, str) or not token:
            msg = "Login worked but Monimoto returned no refresh token"
            raise LoginError(msg)
        return token
