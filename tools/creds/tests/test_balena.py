from __future__ import annotations

from typing import TYPE_CHECKING

import pytest

from kiosk_creds.balena import Balena, BalenaError, Device, Fleet, VarLocation, find_token, quote

from .fake_balena import DEVICE_ID, FLEET_ID, FakeBalena

if TYPE_CHECKING:
    from pathlib import Path


@pytest.fixture
def fake() -> FakeBalena:
    return FakeBalena()


@pytest.fixture
def api(fake: FakeBalena) -> Balena:
    return Balena("tok", transport=fake.transport())


def test_find_token_prefers_api_key(tmp_path: Path) -> None:
    (tmp_path / "token").write_text("cli-token\n")
    env = {"BALENA_API_KEY": "key", "BALENARC_DATA_DIRECTORY": str(tmp_path)}
    assert find_token(env) == "key"


def test_find_token_reads_balena_cli_login(tmp_path: Path) -> None:
    (tmp_path / "token").write_text("cli-token\n")
    assert find_token({"BALENARC_DATA_DIRECTORY": str(tmp_path)}) == "cli-token"


def test_find_token_explains_missing_login(tmp_path: Path) -> None:
    with pytest.raises(BalenaError, match="balena login"):
        find_token({"BALENARC_DATA_DIRECTORY": str(tmp_path)})


def test_quote_escapes() -> None:
    assert quote("it's") == "'it''s'"


def test_device_lookup(api: Balena) -> None:
    fleet = api.fleet("gh_hatstand/hyperpi")
    assert fleet == Fleet(FLEET_ID, "gh_hatstand/hyperpi")
    assert api.device(fleet, "kiosk").id == DEVICE_ID
    assert api.device(fleet, "abcdef1").id == DEVICE_ID
    assert api.device(fleet, "abcdef9").name == "spare"
    with pytest.raises(BalenaError, match="no device"):
        api.device(fleet, "abcdef")  # too short to be a prefix, and no such name


def test_unknown_fleet(api: Balena) -> None:
    with pytest.raises(BalenaError, match="No fleet"):
        api.fleet("someone/else")


def test_set_device_service_var_creates_then_updates(api: Balena, fake: FakeBalena) -> None:
    device = Device(DEVICE_ID, "abcdef1234567890", "kiosk", Fleet(FLEET_ID, "gh_hatstand/hyperpi"))
    api.set_var(device, "data", "PORSCHE_TOKEN", "one")
    api.set_var(device, "data", "PORSCHE_TOKEN", "two")
    rows = fake.vars["device_service_environment_variable"]
    assert rows == [{"id": 100, "service_install": 40, "name": "PORSCHE_TOKEN", "value": "two"}]
    assert [r.method for r in fake.requests].count("POST") == 1
    assert [r.method for r in fake.requests].count("PATCH") == 1


def test_set_fleet_service_var(api: Balena, fake: FakeBalena) -> None:
    api.set_var(Fleet(FLEET_ID, "gh_hatstand/hyperpi"), "browser", "KIOSK_EV_GOOGLE_KEY", "k")
    assert fake.vars["service_environment_variable"] == [
        {"id": 100, "service": 31, "name": "KIOSK_EV_GOOGLE_KEY", "value": "k"}
    ]


def test_set_var_needs_the_service(api: Balena) -> None:
    with pytest.raises(BalenaError, match="no service 'nope'"):
        api.set_var(Fleet(FLEET_ID, "gh_hatstand/hyperpi"), "nope", "X", "y")


def test_get_value_follows_precedence(api: Balena, fake: FakeBalena) -> None:
    fleet = Fleet(FLEET_ID, "gh_hatstand/hyperpi")
    device = Device(DEVICE_ID, "abcdef1234567890", "kiosk", fleet)
    assert api.get_value(device, "data", "X") is None
    fake.add("application_environment_variable", FLEET_ID, "X", "fleet")
    assert api.get_value(device, "data", "X") == "fleet"
    fake.add("service_environment_variable", 31, "X", "browser only")
    assert api.get_value(device, "data", "X") == "fleet"
    fake.add("service_environment_variable", 30, "X", "fleet data")
    assert api.get_value(fleet, "data", "X") == "fleet data"
    fake.add("device_service_environment_variable", 40, "X", "device data")
    assert api.get_value(device, "data", "X") == "device data"


def test_locations_never_include_values(api: Balena, fake: FakeBalena) -> None:
    fleet = Fleet(FLEET_ID, "gh_hatstand/hyperpi")
    fake.add("application_environment_variable", FLEET_ID, "A", "secret")
    fake.add("service_environment_variable", 30, "B", "secret")
    fake.add("device_environment_variable", DEVICE_ID, "C", "secret")
    fake.add("device_service_environment_variable", 41, "D", "secret")
    found = api.locations(Device(DEVICE_ID, "abcdef1234567890", "kiosk", fleet))
    assert found == [
        VarLocation("A", "fleet"),
        VarLocation("B", "fleet service", "data"),
        VarLocation("C", "device"),
        VarLocation("D", "device service", "browser"),
    ]
    assert api.locations(fleet) == found[:2]
