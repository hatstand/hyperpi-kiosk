"""The balena variables this CLI manages, and which service reads each one."""

from __future__ import annotations

from dataclasses import dataclass


@dataclass(frozen=True)
class Var:
    name: str
    service: str  # the balena service that reads it
    login: str  # the `kiosk-creds login` command that sets it
    secret: bool
    about: str


# The data sidecar runs in the kiosk's one balena service (see balena/docker-compose.yml).
KIOSK = "browser"

VARS: tuple[Var, ...] = (
    Var("PORSCHE_TOKEN", KIOSK, "porsche", secret=True, about="Porsche ID OAuth token (JSON)"),
    Var("PORSCHE_VIN", KIOSK, "porsche", secret=False, about="which car, if the Porsche ID has several EVs"),
    Var("WIRELESSTAG_TOKEN", KIOSK, "wirelesstag", secret=True, about="Wireless Tag OAuth access token"),
    Var("TAILSCALE_AUTHKEY", KIOSK, "tailscale", secret=True, about="Tailscale auth key for the kiosk's first login"),
    Var("HA_URL", KIOSK, "homeassistant", secret=False, about="Home Assistant base URL (tailnet IP)"),
    Var("HA_TOKEN", KIOSK, "homeassistant", secret=True, about="Home Assistant long-lived access token"),
    Var("HA_POWER_ENTITY", KIOSK, "homeassistant", secret=False, about="power now (W/kW)"),
    Var("HA_ENERGY_ENTITY", KIOSK, "homeassistant", secret=False, about="energy used today (kWh)"),
    Var("HA_COST_ENTITY", KIOSK, "homeassistant", secret=False, about="cost today"),
    Var("HA_ZONES", KIOSK, "homeassistant", secret=False, about="heating zones, Name=climate.x in order"),
    Var("KIOSK_HEATING_SOURCE", KIOSK, "homeassistant", secret=False, about="ha: Heating page from HA zones"),
    # When each login last ran (ISO 8601 UTC), for the kiosk's warnings page to show as detail.
    Var("PORSCHE_TOKEN_ISSUED_AT", KIOSK, "porsche", secret=False, about="when `login porsche` last ran"),
    Var("HA_TOKEN_ISSUED_AT", KIOSK, "homeassistant", secret=False, about="when `login homeassistant` last ran"),
    Var("WIRELESSTAG_TOKEN_ISSUED_AT", KIOSK, "wirelesstag", secret=False, about="when `login wirelesstag` last ran"),
)

BY_NAME = {v.name: v for v in VARS}
