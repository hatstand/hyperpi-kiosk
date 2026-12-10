"""Mill panel heater (Gen 3/4), read over its local HTTP API.

Newer Mill heaters answer plain HTTP on the LAN with no login. This provider
only reads ``GET /control-status``; it never sends the POSTs that change the
heater's settings.

The heater advertises itself over mDNS (``mill_device_<MAC>.local``,
service ``_mill._tcp``), but that may not resolve inside the container, so
its address is a setting. Give it a DHCP reservation on the router.

Settings (balena device variables on the ``browser`` service):

    MILL_HOST   the heater's IP address or host name (required; provider is
                skipped without it), e.g. 192.168.86.37
    MILL_NAME   optional label for the tile, default "Heater"

State served on /mill:

    {"name", "temp_c", "set_temp_c", "power_w", "control_pct", "mode",
     "open_window": bool, "locked": bool}

``temp_c`` is the heater's own sensor after its calibration offset, to one
decimal. ``power_w`` is what it draws right now (0 when idle); the heater
keeps no energy totals or history. ``mode`` is the heater's operation mode,
such as "Weekly program", "Control individually" or "Off".
"""

from __future__ import annotations

import os
from typing import Any, override

import httpx
from pydantic import BaseModel, ConfigDict, ValidationError

from . import Fix, Provider, ProviderError, Severity

TIMEOUT = 10
DEFAULT_NAME = "Heater"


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


class MillState(BaseModel):
    model_config = ConfigDict(frozen=True)

    name: str
    temp_c: float
    set_temp_c: float
    power_w: int
    control_pct: int
    mode: str
    open_window: bool
    locked: bool


def parse_status(name: str, raw: object) -> MillState:
    s = ControlStatus.model_validate(raw)
    if s.status != "ok":
        raise ValueError("heater reported an error")
    # "Enabled not active now" / "Disabled" / "Enabled active now"
    window = s.open_window_active_now.casefold()
    return MillState(
        name=name,
        temp_c=round(s.ambient_temperature, 1),
        set_temp_c=round(s.set_temperature, 1),
        power_w=round(s.current_power),
        control_pct=round(s.control_signal),
        mode=s.operation_mode,
        open_window="active now" in window and "not active" not in window,
        locked=s.lock_active.casefold() != "no lock",
    )


class Mill(Provider):
    name = "mill"
    label = "Mill heater"
    interval = 60

    def __init__(self, host: str, display_name: str) -> None:
        self.base = host if host.startswith("http") else f"http://{host}"
        self.display_name = display_name

    @override
    async def poll(self) -> dict[str, Any]:
        try:
            async with httpx.AsyncClient(timeout=TIMEOUT) as client:
                resp = await client.get(f"{self.base}/control-status")
                resp.raise_for_status()
                raw = resp.json()
        except httpx.TransportError:
            raise ProviderError(
                "unreachable",
                "Mill heater not answering on the LAN",
                severity=Severity.SOON,
                fix=Fix(kind="text", text="Check the heater is on and on Wi-Fi, and that MILL_HOST is its address."),
            ) from None
        try:
            return parse_status(self.display_name, raw).model_dump()
        except (ValidationError, ValueError):
            raise ProviderError(
                "bad_response",
                "Mill heater sent an unexpected reply",
                severity=Severity.SOON,
            ) from None


def create() -> Mill | None:
    host = os.environ.get("MILL_HOST", "").strip().rstrip("/")
    if not host:
        return None
    return Mill(host, os.environ.get("MILL_NAME", "").strip() or DEFAULT_NAME)
