from __future__ import annotations

import json
import re

import httpx
import pytest
from typer.testing import CliRunner

from kiosk_creds import cli, homeassistant
from kiosk_creds.balena import Balena

from .fake_balena import FakeBalena

TOKEN = "ha-very-secret"
OCTO = "sensor.octopus_energy_electricity_21l_1900_"
STATES = [
    {"entity_id": f"{OCTO}current_demand", "state": "812", "attributes": {"unit_of_measurement": "W"}},
    {"entity_id": f"{OCTO}current_accumulative_consumption", "state": "6.2", "attributes": {}},
    {"entity_id": f"{OCTO}current_accumulative_cost", "state": "1.80", "attributes": {}},
    {"entity_id": "sensor.mill_power", "state": "300", "attributes": {"device_class": "power"}},
    {"entity_id": "sensor.other_power", "state": "5", "attributes": {"device_class": "power"}},
    {"entity_id": "light.hall", "state": "on"},
    {
        "entity_id": "climate.hall",
        "state": "heat",
        "attributes": {"friendly_name": "Hall", "current_temperature": 18.5},
    },
    {"entity_id": "climate.mill_kitchen", "state": "heat", "attributes": {"current_temperature": 20}},
]


def ha(token: str = TOKEN) -> httpx.MockTransport:
    def handle(request: httpx.Request) -> httpx.Response:
        if request.headers.get("Authorization") != f"Bearer {token}":
            return httpx.Response(401)
        if request.url.path == "/api/":
            return httpx.Response(200, json={"message": "API running."})
        if request.url.path == "/api/template":
            template = json.loads(request.content)["template"]
            areas = {"climate.hall": "Hall", "climate.mill_kitchen": "Kitchen"}
            ids = re.findall(r"'([a-z_]+\.[a-z_]+)'", template)
            return httpx.Response(200, text=json.dumps([areas[i] for i in ids]))
        return httpx.Response(200, content=json.dumps(STATES))

    return httpx.MockTransport(handle)


def test_finds_octopus_entities_first() -> None:
    found = homeassistant.candidates(homeassistant.fetch_states("http://ha", TOKEN, transport=ha()))
    assert [e.entity_id for e in found.power] == [f"{OCTO}current_demand"]
    assert [e.entity_id for e in found.energy] == [f"{OCTO}current_accumulative_consumption"]
    assert [e.entity_id for e in found.cost] == [f"{OCTO}current_accumulative_cost"]


def test_falls_back_to_device_class() -> None:
    states = homeassistant.fetch_states("http://ha", TOKEN, transport=ha())
    found = homeassistant.candidates([s for s in states if not s.entity_id.startswith(OCTO)])
    assert [e.entity_id for e in found.power] == ["sensor.mill_power", "sensor.other_power"]
    assert found.energy == []


def test_bad_token() -> None:
    with pytest.raises(homeassistant.LoginError, match="rejected"):
        homeassistant.fetch_states("http://ha", "nope", transport=ha("other"))


def test_tailnet_url_swaps_magicdns_name_for_ip() -> None:
    assert homeassistant.tailnet_url("http://homeassistant:8123", lambda _h, _p: ["100.101.1.2"]) == (
        "http://100.101.1.2:8123"
    )
    assert homeassistant.tailnet_url("http://ha.lan:8123", lambda _h, _p: ["192.168.1.5"]) == "http://ha.lan:8123"
    assert homeassistant.tailnet_url("http://10.0.0.2:8123") == "http://10.0.0.2:8123"


def test_login_stores_url_token_and_entities(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = FakeBalena()
    monkeypatch.setattr(cli, "_connect", lambda: Balena("tok", transport=fake.transport()))
    monkeypatch.setattr(homeassistant, "tailnet_url", lambda _u: "http://100.101.1.2:8123")
    real = homeassistant.fetch_states
    monkeypatch.setattr(homeassistant, "fetch_states", lambda u, t: real(u, t, transport=ha()))
    real_areas = homeassistant.area_names
    monkeypatch.setattr(homeassistant, "area_names", lambda u, t, ids: real_areas(u, t, ids, transport=ha()))
    result = CliRunner().invoke(cli.app, ["login", "homeassistant", "--device", "kiosk"], input=f"\n{TOKEN}\n2,1\n")
    assert result.exit_code == 0, result.output
    assert TOKEN not in result.output
    rows = {r["name"]: r["value"] for r in fake.vars["device_service_environment_variable"]}
    assert rows["HA_URL"] == "http://100.101.1.2:8123"
    assert rows["HA_TOKEN"] == TOKEN
    assert rows["HA_POWER_ENTITY"] == f"{OCTO}current_demand"
    assert rows["HA_COST_ENTITY"] == f"{OCTO}current_accumulative_cost"
    assert "HA_TOKEN_ISSUED_AT" in rows
    assert rows["HA_ZONES"] == "Kitchen=climate.mill_kitchen,Hall=climate.hall"
    assert rows["KIOSK_HEATING_SOURCE"] == "ha"


def _zone(entity_id: str, name: str) -> homeassistant.Entity:
    return homeassistant.Entity.model_validate(
        {"entity_id": entity_id, "state": "heat", "attributes": {"friendly_name": name}}
    )


def test_zone_names_prefer_unique_areas() -> None:
    zones = [
        _zone("climate.a", "Mill HeaterGen4 1234"),
        _zone("climate.b", "Study radiator, Tempco"),
        _zone("climate.c", "Bedroom left"),
        _zone("climate.d", "Bedroom right"),
    ]
    value = homeassistant.zones_value(zones, ["Kitchen", None, "Bedroom", "Bedroom"])
    assert value == (
        "Kitchen=climate.a,Study radiator  Tempco=climate.b,Bedroom left=climate.c,Bedroom right=climate.d"
    )


def test_area_names_falls_back_when_template_refused() -> None:
    transport = httpx.MockTransport(lambda _r: httpx.Response(401))
    assert homeassistant.area_names("http://ha", TOKEN, ["climate.a"], transport=transport) == [None]
    assert homeassistant.area_names("http://ha", TOKEN, ["bad id"]) == [None]
