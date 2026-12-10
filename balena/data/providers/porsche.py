"""Porsche (Taycan) battery level, as the My Porsche app shows it.

Unofficial: uses pyporscheconnectapi-bartolije, a community client of the
My Porsche app's API. Porsche can break it at any time, and it can't log in
to a Porsche ID with 2FA turned on.

Reads the server-cached overview only, so polling never wakes the car.

Settings (balena device variables):
  PORSCHE_TOKEN         token JSON printed by ../porsche-login.py (required)
  PORSCHE_VIN           which car, if the Porsche ID has more than one EV
  PORSCHE_POLL_MINUTES  default 15

No password is stored on the device. Porsche rotates the refresh token on
every refresh, so the latest token is kept in the data volume; a new
PORSCHE_TOKEN value (balena restarts the service when it changes) wins.
"""

from __future__ import annotations

import hashlib
import json
import os
from typing import TYPE_CHECKING, Any, override

from pyporscheconnectapi.account import PorscheConnectAccount
from pyporscheconnectapi.connection import Connection
from pyporscheconnectapi.exceptions import PorscheCaptchaRequiredError, PorscheWrongCredentialsError

from providers import Fix, Provider, ProviderError, Severity

if TYPE_CHECKING:
    from pathlib import Path

    from pyporscheconnectapi.vehicle import PorscheVehicle

# After a login failure, wait this long: repeated failed logins get a
# Porsche ID throttled or blocked.
LOGIN_RETRY_SECONDS = 6 * 3600


def write_private(path: Path, text: str) -> None:
    tmp = path.with_suffix(".tmp")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(text)
    tmp.replace(path)


class Porsche(Provider):
    name = "porsche"
    label = "Porsche Taycan"
    creds_service = "porsche"
    token_var = "PORSCHE_TOKEN"  # noqa: S105 - a variable name, not a secret

    def __init__(self, seed: str, vin: str | None, interval_minutes: int) -> None:
        self.seed = seed
        self.vin = vin
        self.interval = 60 * interval_minutes

    def load_token(self) -> dict[str, Any]:
        token_file = self.data_dir / "token.json"
        seed_file = self.data_dir / "seed.sha256"
        seed_hash = hashlib.sha256(self.seed.encode()).hexdigest()
        if seed_file.exists() and seed_file.read_text().strip() == seed_hash and token_file.exists():
            return json.loads(token_file.read_text())
        token = json.loads(self.seed)  # a new seed: start from it
        self.save_token(token)
        write_private(seed_file, seed_hash)
        return token

    def save_token(self, token: dict[str, Any]) -> None:
        write_private(self.data_dir / "token.json", json.dumps(dict(token)))

    @override
    async def poll(self) -> dict[str, Any]:
        # No email or password: if the refresh token is no longer accepted the
        # login fails, and the page asks for a new token.
        conn = Connection(token=self.load_token())
        try:
            await self.refresh_or_fail(conn)
            vehicles = await PorscheConnectAccount(connection=conn).get_vehicles()
            evs = [v for v in vehicles if v.has_electric_drivetrain]
            car = next((v for v in evs if v.vin == self.vin), evs[0] if evs else None)
            if car is None:
                raise ProviderError(
                    "no_car",
                    "No electric car on this Porsche ID",
                    LOGIN_RETRY_SECONDS,
                    severity=Severity.NEEDS_YOU,
                    fix=Fix(kind="text", text="Check PORSCHE_VIN, or log in with the Porsche ID that owns the car"),
                )
            await car.get_stored_overview()
            return car_state(car)
        except (PorscheCaptchaRequiredError, PorscheWrongCredentialsError) as e:
            raise ProviderError("login_needed", "Porsche login expired", LOGIN_RETRY_SECONDS) from e
        finally:
            if conn.token.get("access_token"):
                self.save_token(conn.token)
            await conn.close()

    @staticmethod
    async def refresh_or_fail(conn: Connection) -> None:
        """Refresh the access token here, so a dead refresh token never starts a password login."""
        token = conn.token
        if token.is_expired() is False:  # False: still valid. None (no expiry) or True: refresh.
            return
        fresh = await conn.oauth2_client.refresh_token(token.refresh_token)
        if not fresh.get("access_token"):
            raise ProviderError("login_needed", "Porsche login expired", LOGIN_RETRY_SECONDS)
        token.update(fresh)
        token.expires_at = fresh["expires_in"]


def car_state(car: PorscheVehicle) -> dict[str, Any]:
    data = car.data
    charging_rate = data.get("CHARGING_RATE") or {}
    summary = data.get("CHARGING_SUMMARY") or {}
    finish = summary.get("targetDateTimeWithOffset")
    updated = car.last_global_update
    # CHARGING_SUMMARY.status, e.g. CHARGING, CHARGING_COMPLETED, NOT_CHARGING,
    # NOT_PLUGGED (values as observed by evcc's Porsche provider).
    status = str(summary.get("status") or "").upper() or None
    power = charging_rate.get("chargingPower") or 0
    return {
        "name": data.get("name"),
        "battery_percent": car.main_battery_level,
        "range_km": car.electric_range or car.remaining_range,
        "charging": status == "CHARGING" or power > 0,
        "charging_status": status,
        "charging_kw": power,
        "charge_target_percent": car.charging_target,
        "charge_finish_at": finish.isoformat() if finish else None,
        "locked": car.vehicle_locked,
        "updated_at": updated.isoformat() if updated else None,
    }


def create() -> Porsche | None:
    seed = os.environ.get("PORSCHE_TOKEN", "").strip()
    if not seed:
        return None
    return Porsche(seed, os.environ.get("PORSCHE_VIN") or None, int(os.environ.get("PORSCHE_POLL_MINUTES", "15")))
