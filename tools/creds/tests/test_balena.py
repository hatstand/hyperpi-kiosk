from __future__ import annotations

from pathlib import Path

import pytest

from kiosk_creds.balena import Balena, BalenaError, Device, Fleet, VarLocation, find_token, quote

from .fake_balena import DEVICE_ID, FLEET_ID, FakeBalena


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
    api.set_var(Fleet(FLEET_ID, "gh_hatstand/hyperpi"), "browser", "KIOSK_SOMETHING", "k")
    assert fake.vars["service_environment_variable"] == [
        {"id": 100, "service": 31, "name": "KIOSK_SOMETHING", "value": "k"}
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


def _paths(fake: FakeBalena) -> list[str]:
    return [f"{r.method} {r.url.raw_path.decode()}" for r in fake.requests]


def test_quote_encodes_only_the_literal() -> None:
    assert quote("gh_hatstand/hyperpi") == "'gh_hatstand%2Fhyperpi'"
    assert quote("a b") == "'a%20b'"


# balena answers 400 "Malformed url" to %24filter and to + for spaces (httpx's
# params= form encoding), so pin the exact URLs, in the form balena's SDKs send.


def test_fleet_lookup_url(api: Balena, fake: FakeBalena) -> None:
    api.fleet("gh_hatstand/hyperpi")
    assert _paths(fake) == ["GET /v7/application?$filter=slug%20eq%20'gh_hatstand%2Fhyperpi'&$select=id,slug"]


def test_set_device_service_var_urls(api: Balena, fake: FakeBalena) -> None:
    device = Device(DEVICE_ID, "abcdef1234567890", "kiosk", Fleet(FLEET_ID, "gh_hatstand/hyperpi"))
    api.set_var(device, "data", "PORSCHE_TOKEN", "one")
    api.set_var(device, "data", "PORSCHE_TOKEN", "two")
    install = (
        "GET /v7/service_install?$filter=device%20eq%2020%20and%20"
        "installs__service/any(s:s/service_name%20eq%20'data')&$select=id"
    )
    existing = (
        "GET /v7/device_service_environment_variable?$filter="
        "service_install%20eq%2040%20and%20name%20eq%20'PORSCHE_TOKEN'&$select=id"
    )
    assert _paths(fake) == [
        install,
        existing,
        "POST /v7/device_service_environment_variable",
        install,
        existing,
        "PATCH /v7/device_service_environment_variable(100)",
    ]


def test_get_value_urls(api: Balena, fake: FakeBalena) -> None:
    device = Device(DEVICE_ID, "abcdef1234567890", "kiosk", Fleet(FLEET_ID, "gh_hatstand/hyperpi"))
    api.get_value(device, "data", "X")
    name = "%20and%20name%20eq%20'X'&$select=value"
    assert _paths(fake) == [
        "GET /v7/device_service_environment_variable?$filter=service_install/any(si:si/device%20eq%2020%20and%20"
        "si/installs__service/any(s:s/service_name%20eq%20'data'))" + name,
        "GET /v7/device_environment_variable?$filter=device%20eq%2020" + name,
        "GET /v7/service_environment_variable?$filter=service/any(s:s/application%20eq%2010%20and%20"
        "s/service_name%20eq%20'data')" + name,
        "GET /v7/application_environment_variable?$filter=application%20eq%2010" + name,
    ]


def test_no_request_is_form_encoded(api: Balena, fake: FakeBalena) -> None:
    fleet = api.fleet("gh_hatstand/hyperpi")
    device = api.device(fleet, "kiosk")
    api.locations(device)
    api.set_var(fleet, "data", "A", "x y")
    api.set_var(fleet, None, "B", "z")
    api.set_var(device, None, "C", "z")
    api.get_value(fleet, "data", "A")
    for request in fake.requests:
        path = request.url.raw_path.decode()
        assert "%24" not in path, path
        assert "+" not in path, path
        assert " " not in path, path
