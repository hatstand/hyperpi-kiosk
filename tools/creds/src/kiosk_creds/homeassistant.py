"""Home Assistant: check a long-lived token and find the energy entities for the kiosk."""

from __future__ import annotations

import ipaddress
import re
import socket
import urllib.parse
from collections.abc import Callable

import httpx
from pydantic import BaseModel, TypeAdapter, ValidationError

TIMEOUT_S = 15
# Tailscale hands out addresses from the CGNAT range.
TAILNET = ipaddress.ip_network("100.64.0.0/10")
OCTOPUS = "sensor.octopus_energy_electricity_"


class LoginError(Exception):
    pass


class Attributes(BaseModel):
    unit_of_measurement: str | None = None
    device_class: str | None = None
    friendly_name: str | None = None
    current_temperature: float | None = None


class Entity(BaseModel):
    entity_id: str
    state: str
    attributes: Attributes = Attributes()

    def describe(self) -> str:
        unit = self.attributes.unit_of_measurement or ""
        name = self.attributes.friendly_name or self.entity_id
        return f"{name}: {self.state} {unit}".rstrip()


class Candidates(BaseModel):
    """Entities that could feed each value on the Energy page, best first."""

    power: list[Entity]
    energy: list[Entity]
    cost: list[Entity]
    zones: list[Entity]


_STATES = TypeAdapter(list[Entity])


def resolve_ipv4(host: str, port: int) -> list[str]:
    infos = socket.getaddrinfo(host, port, socket.AF_INET, socket.SOCK_STREAM)
    return [str(info[4][0]) for info in infos]


def tailnet_url(url: str, resolve: Callable[[str, int], list[str]] = resolve_ipv4) -> str:
    """Swap a MagicDNS name in `url` for its tailnet IP: the kiosk doesn't use MagicDNS.

    Returns `url` unchanged when the host is already an IP or isn't on the tailnet.
    """
    parts = urllib.parse.urlsplit(url)
    host = parts.hostname
    if host is None:
        msg = f"No host in {url!r}"
        raise LoginError(msg)
    try:
        ipaddress.ip_address(host)
    except ValueError:
        pass
    else:
        return url
    try:
        addresses = resolve(host, parts.port or 8123)
    except OSError as e:
        msg = f"Can't resolve {host}: is this computer on your tailnet?"
        raise LoginError(msg) from e
    for address in addresses:
        ip = ipaddress.ip_address(address)
        if ip in TAILNET:
            netloc = f"{ip}:{parts.port}" if parts.port is not None else str(ip)
            return urllib.parse.urlunsplit(parts._replace(netloc=netloc))
    return url


def fetch_states(url: str, token: str, transport: httpx.BaseTransport | None = None) -> list[Entity]:
    """Check the token and list every entity's state."""
    headers = {"Authorization": f"Bearer {token}"}
    try:
        with httpx.Client(base_url=url, timeout=TIMEOUT_S, headers=headers, transport=transport) as http:
            check = http.get("/api/")
            if check.status_code in {401, 403}:
                msg = "Home Assistant rejected the token"
                raise LoginError(msg)
            if check.is_error:
                msg = f"Home Assistant's API answered {check.status_code} at {url}/api/"
                raise LoginError(msg)
            resp = http.get("/api/states")
    except httpx.HTTPError as e:
        msg = f"Can't reach Home Assistant at {url} ({type(e).__name__})"
        raise LoginError(msg) from e
    if resp.is_error:
        msg = f"Listing states failed ({resp.status_code})"
        raise LoginError(msg)
    try:
        return _STATES.validate_json(resp.content)
    except ValidationError as e:
        msg = "Home Assistant's /api/states wasn't a list of states"
        raise LoginError(msg) from e


def _by_class(entities: list[Entity], device_class: str) -> list[Entity]:
    return [e for e in entities if e.entity_id.startswith("sensor.") and e.attributes.device_class == device_class]


def candidates(entities: list[Entity]) -> Candidates:
    """Octopus Energy's Home Mini sensors if there are any, else any sensor of the right kind; every climate entity."""

    def octopus(suffix: str) -> list[Entity]:
        return [e for e in entities if e.entity_id.startswith(OCTOPUS) and e.entity_id.endswith(suffix)]

    return Candidates(
        power=octopus("_current_demand") or _by_class(entities, "power"),
        energy=octopus("_current_accumulative_consumption") or _by_class(entities, "energy"),
        cost=octopus("_current_accumulative_cost") or _by_class(entities, "monetary"),
        zones=[e for e in entities if e.entity_id.startswith("climate.")],
    )


_ENTITY_ID = re.compile(r"^[a-z0-9_]+\.[a-z0-9_]+$")
_AREAS = TypeAdapter(list[str | None])


def area_names(
    url: str, token: str, entity_ids: list[str], transport: httpx.BaseTransport | None = None
) -> list[str | None]:
    """Each entity's Home Assistant area (room) name, or None. All None if HA won't say.

    Areas aren't in the REST states, so this renders a template (`POST /api/template`).
    """
    if not entity_ids or not all(_ENTITY_ID.match(e) for e in entity_ids):
        return [None] * len(entity_ids)
    template = "{{ " + repr(entity_ids) + " | map('area_name') | list | tojson }}"
    try:
        with httpx.Client(timeout=TIMEOUT_S, transport=transport) as http:
            resp = http.post(
                f"{url}/api/template", json={"template": template}, headers={"Authorization": f"Bearer {token}"}
            )
        names = _AREAS.validate_json(resp.content) if not resp.is_error else []
    except (httpx.HTTPError, ValidationError):
        names = []
    if len(names) != len(entity_ids):
        return [None] * len(entity_ids)
    return [n.strip() or None if isinstance(n, str) else None for n in names]


def _clean(name: str) -> str:
    return name.replace(",", " ").replace("=", " ").strip()


def zones_value(zones: list[Entity], areas: list[str | None] | None = None) -> str:
    """HA_ZONES: `Name=climate.x` in order.

    Each zone is named by its area (the room), unless it has none or shares its
    area with another chosen zone; then by Home Assistant's entity name.
    """
    areas = areas if areas is not None and len(areas) == len(zones) else [None] * len(zones)
    taken = [a for a in areas if a is not None]

    def name(e: Entity, area: str | None) -> str:
        if area is not None and taken.count(area) == 1:
            return _clean(area)
        raw = e.attributes.friendly_name or e.entity_id.removeprefix("climate.").replace("_", " ").capitalize()
        return _clean(raw)

    return ",".join(f"{name(e, a)}={e.entity_id}" for e, a in zip(zones, areas, strict=True))
