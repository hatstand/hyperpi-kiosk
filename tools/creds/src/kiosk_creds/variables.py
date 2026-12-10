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
    Var("MONIMOTO_APP_BASIC_AUTH", KIOSK, "monimoto", secret=True, about="the Monimoto app's own API credentials"),
    Var("MONIMOTO_REFRESH_TOKEN", KIOSK, "monimoto", secret=True, about="Monimoto login (refresh token)"),
    Var("WIRELESSTAG_TOKEN", KIOSK, "wirelesstag", secret=True, about="Wireless Tag OAuth access token"),
    # When each login last ran (ISO 8601 UTC), for the kiosk's warnings page to show as detail.
    Var("PORSCHE_TOKEN_ISSUED_AT", KIOSK, "porsche", secret=False, about="when `login porsche` last ran"),
    Var("MONIMOTO_TOKEN_ISSUED_AT", KIOSK, "monimoto", secret=False, about="when `login monimoto` last ran"),
    Var("WIRELESSTAG_TOKEN_ISSUED_AT", KIOSK, "wirelesstag", secret=False, about="when `login wirelesstag` last ran"),
)

BY_NAME = {v.name: v for v in VARS}
