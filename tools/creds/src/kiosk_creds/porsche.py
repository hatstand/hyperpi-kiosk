"""Porsche ID login, with the same community client the data sidecar uses."""

from __future__ import annotations

import asyncio
import json
import tempfile
import webbrowser
from dataclasses import dataclass
from pathlib import Path
from typing import TYPE_CHECKING

import httpx
from pyporscheconnectapi.account import PorscheConnectAccount
from pyporscheconnectapi.connection import Connection
from pyporscheconnectapi.exceptions import (
    PorscheCaptchaRequiredError,
    PorscheExceptionError,
    PorscheLoginThrottledError,
    PorscheWrongCredentialsError,
)
from pyporscheconnectapi.oauth2 import Captcha

if TYPE_CHECKING:
    from collections.abc import Callable

CAPTCHA_TRIES = 3


class LoginError(Exception):
    pass


@dataclass(frozen=True)
class Car:
    vin: str
    model: str
    electric: bool


@dataclass(frozen=True)
class PorscheLogin:
    token: str  # compact JSON, the PORSCHE_TOKEN value
    cars: list[Car]


def _show_captcha(data_uri: str) -> None:
    page = Path(tempfile.mkdtemp(prefix="kiosk-creds-")) / "porsche-captcha.html"
    page.write_text(f'<!doctype html><title>Porsche captcha</title><img src="{data_uri}">', encoding="utf-8")
    webbrowser.open(page.as_uri())


async def _login(email: str, password: str, ask_captcha: Callable[[], str]) -> PorscheLogin:
    conn = Connection(email, password)
    account = PorscheConnectAccount(connection=conn)
    try:
        for _ in range(CAPTCHA_TRIES):
            try:
                vehicles = await account.get_vehicles()
                break
            except PorscheCaptchaRequiredError as e:
                if e.captcha is None:
                    raise
                _show_captcha(e.captcha)
                conn.oauth2_client.captcha = Captcha(ask_captcha().strip(), e.state)
        else:
            msg = f"Porsche didn't accept the captcha {CAPTCHA_TRIES} times; try again later."
            raise LoginError(msg)
        cars = [Car(v.vin, v.model_name, electric=bool(v.has_electric_drivetrain)) for v in vehicles]
        return PorscheLogin(json.dumps(dict(conn.token), separators=(",", ":")), cars)
    finally:
        await conn.close()


def login(email: str, password: str, ask_captcha: Callable[[], str]) -> PorscheLogin:
    """Log in to Porsche ID. The password goes only to Porsche and isn't kept."""
    try:
        return asyncio.run(_login(email, password, ask_captcha))
    except PorscheLoginThrottledError as e:
        msg = "Porsche is throttling logins for this account; wait a while before trying again."
        raise LoginError(msg) from e
    except PorscheWrongCredentialsError as e:
        msg = "Porsche rejected the email or password."
        raise LoginError(msg) from e
    except (PorscheExceptionError, httpx.HTTPError) as e:
        # Only the type: the library's messages can carry request details.
        msg = f"Porsche login failed ({type(e).__name__})"
        raise LoginError(msg) from e
