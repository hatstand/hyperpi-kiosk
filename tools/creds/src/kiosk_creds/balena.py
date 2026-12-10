"""A small client for the balenaCloud API (v7, OData), just for variables.

It talks HTTP directly instead of using the balena Python SDK, which rewrites
~/.balena/balena.cfg and keeps its own token there. Instead this reads the
token that ``balena login`` (the balena CLI) saved, or BALENA_API_KEY.
"""

from __future__ import annotations

import os
import urllib.parse
from collections.abc import Mapping
from dataclasses import dataclass
from pathlib import Path
from typing import Literal, Self, cast

import httpx

type Json = dict[str, object]
type Scope = Literal["fleet", "fleet service", "device", "device service"]

API_VERSION = "v7"
TIMEOUT_S = 30


class BalenaError(Exception):
    """A problem the user can fix, such as a missing login or unknown device."""


@dataclass(frozen=True)
class Fleet:
    id: int
    slug: str


@dataclass(frozen=True)
class Device:
    id: int
    uuid: str
    name: str
    fleet: Fleet

    @property
    def short_uuid(self) -> str:
        return self.uuid[:7]


type Target = Fleet | Device


@dataclass(frozen=True)
class VarLocation:
    """Where one variable is set. Never holds the value."""

    name: str
    scope: Scope
    service: str | None = None


def find_token(env: Mapping[str, str] | None = None) -> str:
    """Find the API key or session token: the environment first, then the balena CLI's login."""
    env = os.environ if env is None else env
    for name in ("BALENA_API_KEY", "BALENA_TOKEN"):
        if value := env.get(name, "").strip():
            return value
    data_dir = Path(env.get("BALENARC_DATA_DIRECTORY") or Path.home() / ".balena")
    token_file = data_dir / "token"
    if token_file.is_file() and (token := token_file.read_text(encoding="utf-8").strip()):
        return token
    msg = "Not logged in to balena. Run `balena login`, or set BALENA_API_KEY to an API key."
    raise BalenaError(msg)


# Characters JavaScript's encodeURIComponent leaves alone, as balena's own SDKs use.
URI_COMPONENT_SAFE = "~()*!'-_."


def quote(value: str) -> str:
    """Quote a string as an OData literal, percent-encoded for the query string.

    This is how balena's SDKs (pinejs-client) send literals: only the literal
    is encoded, so a slug's "/" becomes %2F inside the quotes.
    """
    return "'" + urllib.parse.quote(value.replace("'", "''"), safe=URI_COMPONENT_SAFE) + "'"


def odata_query(resource: str, filter_: str, select: str) -> str:
    """Build ``resource?$filter=...&$select=...`` the way balena's API accepts it.

    balena's OData parser rejects a percent-encoded ``%24filter`` and ``+`` for
    spaces (what form encoding, such as httpx's ``params=``, produces), answering
    400 "Malformed url". So the ``$`` names stay literal, operators and
    navigation paths stay as they are, and only spaces become %20. String
    literals were already encoded by quote().
    """
    return f"{resource}?$filter={filter_.replace(' ', '%20')}&$select={select}"


def _rows(payload: object) -> list[Json]:
    if not isinstance(payload, dict):
        msg = "Unexpected response from balena"
        raise BalenaError(msg)
    rows = cast("dict[str, object]", payload).get("d")
    if not isinstance(rows, list):
        msg = "Unexpected response from balena"
        raise BalenaError(msg)
    return [cast("Json", r) for r in cast("list[object]", rows) if isinstance(r, dict)]


def _int(row: Json, key: str) -> int:
    value = row.get(key)
    if isinstance(value, dict):  # a navigation property like {"__id": 1}
        value = cast("dict[str, object]", value).get("__id")
    if not isinstance(value, int):
        msg = f"balena returned no {key}"
        raise BalenaError(msg)
    return value


def _str(row: Json, key: str) -> str:
    value = row.get(key)
    return value if isinstance(value, str) else ""


class Balena:
    def __init__(
        self, token: str, host: str = "balena-cloud.com", transport: httpx.BaseTransport | None = None
    ) -> None:
        self._http = httpx.Client(
            base_url=f"https://api.{host}/{API_VERSION}/",
            headers={"Authorization": f"Bearer {token}"},
            timeout=TIMEOUT_S,
            transport=transport,
        )

    def close(self) -> None:
        self._http.close()

    def __enter__(self) -> Self:
        return self

    def __exit__(self, *_exc: object) -> None:
        self.close()

    # -- low level -------------------------------------------------------

    def _send(self, method: str, path: str, *, body: Json | None = None) -> httpx.Response:
        try:
            resp = self._http.request(method, path, json=body)
        except httpx.HTTPError as e:
            # Only the type: the URL holds no secret, but keep errors uniform.
            msg = f"Could not reach balena ({type(e).__name__})"
            raise BalenaError(msg) from e
        if resp.status_code == httpx.codes.UNAUTHORIZED:
            msg = "balena rejected the login. Run `balena login` again, or check BALENA_API_KEY."
            raise BalenaError(msg)
        if resp.is_error:
            # The response body is balena's error text; it never echoes variable values.
            msg = f"balena returned {resp.status_code} for {method} {path}: {resp.text[:200]}"
            raise BalenaError(msg)
        return resp

    def _get(self, resource: str, filter_: str, select: str) -> list[Json]:
        return _rows(self._send("GET", odata_query(resource, filter_, select)).json())

    def _upsert(self, resource: str, match: Json, value: str) -> None:
        filter_ = " and ".join(f"{k} eq {quote(v) if isinstance(v, str) else v}" for k, v in match.items())
        existing = self._get(resource, filter_, "id")
        if existing:
            self._send("PATCH", f"{resource}({_int(existing[0], 'id')})", body={"value": value})
        else:
            self._send("POST", resource, body={**match, "value": value})

    # -- lookups -----------------------------------------------------------

    def fleet(self, slug: str) -> Fleet:
        rows = self._get("application", f"slug eq {quote(slug.lower())}", "id,slug")
        if not rows:
            msg = f"No fleet {slug!r} that this balena login can see"
            raise BalenaError(msg)
        return Fleet(_int(rows[0], "id"), _str(rows[0], "slug"))

    def devices(self, fleet: Fleet) -> list[Device]:
        rows = self._get("device", f"belongs_to__application eq {fleet.id}", "id,uuid,device_name")
        devices = [Device(_int(r, "id"), _str(r, "uuid"), _str(r, "device_name"), fleet) for r in rows]
        return sorted(devices, key=lambda d: d.name.lower())

    def device(self, fleet: Fleet, ref: str) -> Device:
        """Find a device of the fleet by name, full UUID or UUID prefix (at least 7 characters)."""
        ref = ref.strip()
        devices = self.devices(fleet)
        matches = [d for d in devices if d.name == ref or d.uuid == ref.lower()]
        if not matches and len(ref) >= 7:  # noqa: PLR2004 - balena's short UUID length
            matches = [d for d in devices if d.uuid.startswith(ref.lower())]
        if len(matches) != 1:
            what = "matches more than one" if matches else "matches no"
            msg = f"{ref!r} {what} device in {fleet.slug}"
            raise BalenaError(msg)
        return matches[0]

    def _service_id(self, fleet: Fleet, service: str) -> int:
        rows = self._get("service", f"application eq {fleet.id} and service_name eq {quote(service)}", "id")
        if not rows:
            msg = f"Fleet {fleet.slug} has no service {service!r} yet. Deploy a release that includes it first."
            raise BalenaError(msg)
        return _int(rows[0], "id")

    def _service_install_id(self, device: Device, service: str) -> int:
        filter_ = f"device eq {device.id} and installs__service/any(s:s/service_name eq {quote(service)})"
        rows = self._get("service_install", filter_, "id")
        if not rows:
            msg = f"Device {device.name} has no {service!r} service yet. Let it update to a release with it first."
            raise BalenaError(msg)
        return _int(rows[0], "id")

    # -- variables -----------------------------------------------------------

    def set_var(self, target: Target, service: str | None, name: str, value: str) -> None:
        """Create or update a variable, for one service or (service None) all of them."""
        match target, service:
            case Fleet(), None:
                self._upsert("application_environment_variable", {"application": target.id, "name": name}, value)
            case Fleet(), str():
                sid = self._service_id(target, service)
                self._upsert("service_environment_variable", {"service": sid, "name": name}, value)
            case Device(), None:
                self._upsert("device_environment_variable", {"device": target.id, "name": name}, value)
            case Device(), str():
                si = self._service_install_id(target, service)
                self._upsert("device_service_environment_variable", {"service_install": si, "name": name}, value)

    def get_value(self, target: Target, service: str, name: str) -> str | None:
        """Return the value a service on the target would get for a variable, or None if unset.

        For reusing a stored value (never for printing). Follows balena's
        precedence: device service, device, fleet service, fleet.
        """
        fleet = target if isinstance(target, Fleet) else target.fleet
        lookups: list[tuple[str, str]] = []
        if isinstance(target, Device):
            installs = f"si/installs__service/any(s:s/service_name eq {quote(service)})"
            si = f"service_install/any(si:si/device eq {target.id} and {installs})"
            lookups += [
                ("device_service_environment_variable", si),
                ("device_environment_variable", f"device eq {target.id}"),
            ]
        lookups += [
            (
                "service_environment_variable",
                f"service/any(s:s/application eq {fleet.id} and s/service_name eq {quote(service)})",
            ),
            ("application_environment_variable", f"application eq {fleet.id}"),
        ]
        for resource, where in lookups:
            rows = self._get(resource, f"{where} and name eq {quote(name)}", "value")
            if rows:
                return _str(rows[0], "value")
        return None

    def locations(self, target: Target) -> list[VarLocation]:
        """Every variable that applies to the target, by name and where it's set (no values)."""
        fleet = target if isinstance(target, Fleet) else target.fleet
        found = [
            VarLocation(_str(r, "name"), "fleet")
            for r in self._get("application_environment_variable", f"application eq {fleet.id}", "name")
        ]
        services = {
            _int(r, "id"): _str(r, "service_name")
            for r in self._get("service", f"application eq {fleet.id}", "id,service_name")
        }
        found += [
            VarLocation(_str(r, "name"), "fleet service", services.get(_int(r, "service")))
            for r in self._get(
                "service_environment_variable", f"service/any(s:s/application eq {fleet.id})", "name,service"
            )
        ]
        if isinstance(target, Device):
            found += [
                VarLocation(_str(r, "name"), "device")
                for r in self._get("device_environment_variable", f"device eq {target.id}", "name")
            ]
            installs = {
                _int(r, "id"): services.get(_int(r, "installs__service"))
                for r in self._get("service_install", f"device eq {target.id}", "id,installs__service")
            }
            found += [
                VarLocation(_str(r, "name"), "device service", installs.get(_int(r, "service_install")))
                for r in self._get(
                    "device_service_environment_variable",
                    f"service_install/any(si:si/device eq {target.id})",
                    "name,service_install",
                )
            ]
        return found
