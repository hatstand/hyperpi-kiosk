"""Wireless Sensor Tags (wirelesstag.net) temperatures and humidity.

Reads every tag on the account's selected Tag Manager with one call to the
cloud JSON API (ethClient.asmx/GetTagList), authenticated with an OAuth2
access token. ``kiosk-creds login wirelesstag`` (tools/creds), run once on a
laptop, gets the token and sets it as a balena variable, so the account
password never reaches the kiosk.

Settings (balena device variables on the ``data`` service):

    WIRELESSTAG_TOKEN  OAuth2 access token (required; provider is skipped without it)
    WIRELESSTAG_TAGS   optional comma-separated tag names, in display order;
                       default is every tag, in the order the API returns them
    WIRELESSTAG_HOST   optional API base URL, default https://wirelesstag.net

State served on /wirelesstag:

    {"tags": [{"name", "uuid", "temp_c", "humidity", "battery",
               "updated_at", "alive", "out_of_range"}]}

``humidity`` is null for tags without a humidity sensor; ``battery`` is 0-100
or null; ``updated_at`` is the tag's last report (ISO 8601 UTC).
"""

from __future__ import annotations

import asyncio
import datetime as dt
import json
import os
import time
import urllib.error
import urllib.request
from typing import Any, override

from . import Fix, Issue, PollRecord, Provider, ProviderError, Severity

DEFAULT_HOST = "https://wirelesstag.net"
TIMEOUT = 20

# Health thresholds: battery % at or below which a tag needs a new cell, and how
# long a tag can go without reporting (default interval is 10 minutes).
LOW_BATTERY_PCT = 15
SILENT_AFTER_S = 3 * 3600

# lastComm is a Windows FILETIME: 100 ns ticks since 1601-01-01 UTC.
FILETIME_UNIX_EPOCH = 116_444_736_000_000_000


def filetime_to_iso(ticks: object) -> str | None:
    if not isinstance(ticks, (int, float)) or ticks <= FILETIME_UNIX_EPOCH:
        return None
    seconds = (ticks - FILETIME_UNIX_EPOCH) / 10_000_000
    return dt.datetime.fromtimestamp(seconds, dt.UTC).isoformat(timespec="seconds")


def _number(v: object) -> float | None:
    return float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else None


def parse_tag(raw: dict[str, Any]) -> dict[str, Any]:
    temp = _number(raw.get("temperature"))
    # "cap" is relative humidity on tags that have the sensor and 0 on those that don't.
    cap = _number(raw.get("cap"))
    battery = _number(raw.get("batteryRemaining"))
    return {
        "name": str(raw.get("name") or "").strip(),
        "uuid": raw.get("uuid"),
        "temp_c": round(temp, 1) if temp is not None else None,
        "humidity": round(cap) if cap is not None and cap > 0 else None,
        "battery": round(battery * 100) if battery is not None else None,
        "updated_at": filetime_to_iso(raw.get("lastComm")),
        "alive": bool(raw.get("alive", True)),
        "out_of_range": bool(raw.get("OutOfRange", False)),
    }


def select_tags(tags: list[dict[str, Any]], wanted: list[str]) -> list[dict[str, Any]]:
    if not wanted:
        return tags
    by_name = {t["name"].casefold(): t for t in tags}
    return [by_name[w.casefold()] for w in wanted if w.casefold() in by_name]


class WirelessTag(Provider):
    name = "wirelesstag"
    label = "Wireless Tag"
    creds_service = "wirelesstag"
    issued_at_var = "WIRELESSTAG_TOKEN_ISSUED_AT"
    interval = 300  # tags themselves report every 10 minutes by default

    def __init__(self, token: str, host: str, wanted: list[str]) -> None:
        self.token = token
        self.host = host.rstrip("/")
        self.wanted = wanted
        self.tags: list[dict[str, Any]] = []  # latest good poll, for health()

    def _get_tag_list(self) -> list[object]:
        req = urllib.request.Request(  # noqa: S310 - https host from config
            f"{self.host}/ethClient.asmx/GetTagList",
            data=b"{}",
            method="POST",
            headers={
                "Authorization": f"Bearer {self.token}",
                "Content-Type": "application/json; charset=utf-8",
            },
        )
        try:
            with urllib.request.urlopen(req, timeout=TIMEOUT) as resp:  # noqa: S310 - host is an https URL from config
                body = json.load(resp)
        except urllib.error.HTTPError as e:
            # A bad or revoked token comes back as 401, or as a 500 whose
            # ASP.NET error body says authentication failed.
            detail = e.read(2000).decode("utf-8", "replace").lower()
            if e.code in (401, 403) or "authenticat" in detail or "sign in" in detail:
                raise ProviderError(
                    "login_needed",
                    "Wireless Tag token rejected; run kiosk-creds login wirelesstag again",
                    retry_after=1800,
                ) from None
            raise
        tags = body.get("d") if isinstance(body, dict) else None
        if not isinstance(tags, list):
            raise TypeError("unexpected GetTagList response")
        return list(tags)

    @override
    async def poll(self) -> dict[str, Any]:
        raw = await asyncio.to_thread(self._get_tag_list)
        tags = [parse_tag(t) for t in raw if isinstance(t, dict)]
        self.tags = select_tags(tags, self.wanted)
        return {"tags": self.tags}

    @override
    def health(self, record: PollRecord) -> list[Issue]:
        return tag_issues(self.tags, time.time())


def tag_issues(tags: list[dict[str, Any]], now: float) -> list[Issue]:
    """Problems only the tags know about, from the latest good poll."""
    issues: list[Issue] = []
    for t in tags:
        name = str(t.get("name") or "Tag")
        battery = _number(t.get("battery"))
        if battery is not None and battery <= LOW_BATTERY_PCT:
            issues.append(
                Issue(
                    code=f"tag_battery_low:{name}",
                    severity=Severity.SOON,
                    title=f"{name}: Wireless Tag battery low",
                    detail=f"{round(battery)}% left",
                    fix=Fix(kind="text", text=f"Replace the battery in the {name} tag."),
                )
            )
        updated = t.get("updated_at")
        last = dt.datetime.fromisoformat(updated).timestamp() if isinstance(updated, str) else None
        silent = last is not None and now - last > SILENT_AFTER_S
        if t.get("out_of_range") or silent:
            issues.append(
                Issue(
                    code=f"tag_offline:{name}",
                    severity=Severity.SOON,
                    title=f"{name}: Wireless Tag not reporting",
                    detail="Out of range of the Tag Manager"
                    if t.get("out_of_range")
                    else "No reading for over 3 hours",
                    fix=Fix(kind="text", text="Check the tag's battery and that it's in range of the Tag Manager."),
                )
            )
    return issues


def create() -> WirelessTag | None:
    token = os.environ.get("WIRELESSTAG_TOKEN", "").strip()
    if not token:
        return None
    wanted = [n.strip() for n in os.environ.get("WIRELESSTAG_TAGS", "").split(",") if n.strip()]
    host = os.environ.get("WIRELESSTAG_HOST", "").strip() or DEFAULT_HOST
    return WirelessTag(token, host, wanted)
