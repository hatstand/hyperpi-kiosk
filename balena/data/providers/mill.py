"""Mill panel heaters (Gen 3/4), read over their local HTTP API.

Newer Mill heaters answer plain HTTP on the LAN with no login. This provider
only reads ``GET /control-status`` from each heater; it never sends the POSTs
that change a heater's settings.

Each heater advertises itself over mDNS (``mill_device_<MAC>.local``, service
``_mill._tcp``), but that may not resolve inside the container, so addresses
are a setting. Give each heater a DHCP reservation on the router.

Settings (balena device variables on the ``browser`` service):

    MILL_HOST   comma-separated heaters, in display order, each ``Name=address``
                or just ``address`` (named "Heater", "Heater 2"...). Required;
                the provider is skipped without it. For example
                ``Living room=192.168.86.37,Bedroom=192.168.86.40``

State served on /mill:

    {"heaters": [{"name", "host", "ok", "updated_at", "temp_c", "set_temp_c",
                  "power_w", "control_pct", "mode", "open_window", "locked"}]}

Heaters are polled together and one that doesn't answer doesn't hold up the
others: it keeps its last good reading with ``ok`` false (values are null if
it has never answered). ``updated_at`` is its last good reading (ISO 8601
UTC). ``temp_c`` is the heater's own sensor after its calibration offset, to
one decimal. ``power_w`` is what it draws right now (0 when idle); heaters
keep no energy totals or history. ``mode`` is such as "Weekly program",
"Control individually" or "Off".

Health: each heater gets its own issue (``heater_offline:<name>``) once it has
missed FAILURES_BEFORE_WARNING polls in a row. When none of them answers, the
poll fails as a whole (``unreachable``) and the common checks report it.
"""

from __future__ import annotations

import asyncio
import dataclasses
import datetime as dt
import os
from typing import Any, override

import httpx
from pydantic import BaseModel, ConfigDict, ValidationError

from . import Fix, Issue, PollRecord, Provider, ProviderError, Severity

TIMEOUT = 10
DEFAULT_NAME = "Heater"
FAILURES_BEFORE_WARNING = 3  # a minute apart: one missed poll is usually Wi-Fi noise


class ControlStatus(BaseModel):
    """The fields of GET /control-status the tile uses. Others are ignored."""

    model_config = ConfigDict(frozen=True, extra="ignore")

    ambient_temperature: float
    set_temperature: float
    current_power: float
    control_signal: float
    operation_mode: str
    lock_active: str = "No lock"
    open_window_active_now: str = ""
    status: str = "ok"


class Reading(BaseModel):
    model_config = ConfigDict(frozen=True)

    temp_c: float
    set_temp_c: float
    power_w: int
    control_pct: int
    mode: str
    open_window: bool
    locked: bool


class HeaterState(BaseModel):
    """One heater on /mill. Reading fields are null until it first answers."""

    model_config = ConfigDict(frozen=True)

    name: str
    host: str
    ok: bool
    updated_at: str | None = None
    temp_c: float | None = None
    set_temp_c: float | None = None
    power_w: int | None = None
    control_pct: int | None = None
    mode: str | None = None
    open_window: bool | None = None
    locked: bool | None = None


def parse_status(raw: object) -> Reading:
    s = ControlStatus.model_validate(raw)
    if s.status != "ok":
        raise ValueError("heater reported an error")
    # "Enabled not active now" / "Disabled" / "Enabled active now"
    window = s.open_window_active_now.casefold()
    return Reading(
        temp_c=round(s.ambient_temperature, 1),
        set_temp_c=round(s.set_temperature, 1),
        power_w=round(s.current_power),
        control_pct=round(s.control_signal),
        mode=s.operation_mode,
        open_window="active now" in window and "not active" not in window,
        locked=s.lock_active.casefold() != "no lock",
    )


@dataclasses.dataclass(frozen=True, kw_only=True)
class Heater:
    name: str
    host: str

    @property
    def url(self) -> str:
        base = self.host if self.host.startswith("http") else f"http://{self.host}"
        return f"{base.rstrip('/')}/control-status"


def parse_hosts(value: str) -> list[Heater]:
    """``"Living room=192.168.86.37, 192.168.86.40"`` -> named heaters, in order."""
    entries = [e.strip() for e in value.split(",") if e.strip()]
    heaters: list[Heater] = []
    for i, entry in enumerate(entries, start=1):
        name, sep, host = entry.partition("=")
        if not sep:
            name, host = "", name
        name = name.strip() or (DEFAULT_NAME if len(entries) == 1 else f"{DEFAULT_NAME} {i}")
        if host.strip():
            heaters.append(Heater(name=name, host=host.strip()))
    return heaters


@dataclasses.dataclass(kw_only=True)
class Tracked:
    """A heater's latest good reading and how many polls it has missed since."""

    reading: Reading | None = None
    updated_at: dt.datetime | None = None
    failures: int = 0


class Mill(Provider):
    name = "mill"
    label = "Mill heaters"
    interval = 60

    def __init__(self, heaters: list[Heater]) -> None:
        self.heaters = heaters
        self.tracked = {h.name: Tracked() for h in heaters}

    async def _read(self, client: httpx.AsyncClient, heater: Heater) -> Reading:
        resp = await client.get(heater.url)
        resp.raise_for_status()
        return parse_status(resp.json())

    def record(self, heater: Heater, result: Reading | BaseException, now: dt.datetime) -> None:
        t = self.tracked[heater.name]
        if isinstance(result, Reading):
            t.reading, t.updated_at, t.failures = result, now, 0
        else:
            t.failures += 1

    def states(self) -> list[HeaterState]:
        out: list[HeaterState] = []
        for h in self.heaters:
            t = self.tracked[h.name]
            values = t.reading.model_dump() if t.reading is not None else {}
            updated = t.updated_at.isoformat(timespec="seconds") if t.updated_at is not None else None
            out.append(HeaterState(name=h.name, host=h.host, ok=t.failures == 0, updated_at=updated, **values))
        return out

    @override
    async def poll(self) -> dict[str, Any]:
        async with httpx.AsyncClient(timeout=TIMEOUT) as client:
            results = await asyncio.gather(*(self._read(client, h) for h in self.heaters), return_exceptions=True)
        now = dt.datetime.now(dt.UTC)
        for heater, result in zip(self.heaters, results, strict=True):
            # A heater that's off, unreachable or replying oddly is that heater's
            # problem; anything else is a bug and fails the poll.
            if not isinstance(result, Reading | httpx.HTTPError | ValidationError | ValueError):
                raise result
            self.record(heater, result, now)
        if not any(isinstance(r, Reading) for r in results):
            raise ProviderError(
                "unreachable",
                "No Mill heater is answering on the LAN",
                severity=Severity.SOON,
                fix=Fix(
                    kind="text", text="Check the heaters are on and on Wi-Fi, and that MILL_HOST has their addresses."
                ),
            )
        return {"heaters": [s.model_dump() for s in self.states()]}

    @override
    def health(self, record: PollRecord) -> list[Issue]:
        if record.last_error is not None:
            return []  # none answering: the common check already says so
        return heater_issues(self.heaters, self.tracked)


def heater_issues(heaters: list[Heater], tracked: dict[str, Tracked]) -> list[Issue]:
    issues: list[Issue] = []
    for h in heaters:
        t = tracked[h.name]
        if t.failures < FAILURES_BEFORE_WARNING:
            continue
        issues.append(
            Issue(
                code=f"heater_offline:{h.name}",
                severity=Severity.SOON,
                title=f"{h.name}: Mill heater not answering",
                detail=f"{t.failures} polls in a row failed ({h.host})",
                fix=Fix(kind="text", text=f"Check the {h.name} heater is on and on Wi-Fi, at {h.host}."),
            )
        )
    return issues


def create() -> Mill | None:
    heaters = parse_hosts(os.environ.get("MILL_HOST", ""))
    return Mill(heaters) if heaters else None
