from __future__ import annotations

import pytest
from typer.testing import CliRunner

from kiosk_creds import cli, monimoto, porsche
from kiosk_creds.balena import Balena

from .fake_balena import FakeBalena

SECRET = "rt-very-secret"
TOKEN = '{"access_token":"at-secret","refresh_token":"rt-very-secret"}'

runner = CliRunner()


@pytest.fixture
def fake(monkeypatch: pytest.MonkeyPatch) -> FakeBalena:
    fake = FakeBalena()
    monkeypatch.setattr(cli, "_connect", lambda: Balena("tok", transport=fake.transport()))
    return fake


@pytest.fixture
def one_car(monkeypatch: pytest.MonkeyPatch) -> None:
    def fake_login(_email: str, _password: str, _ask: object) -> porsche.PorscheLogin:
        return porsche.PorscheLogin(TOKEN, [porsche.Car("VIN1", "Taycan", electric=True)])

    monkeypatch.setattr(porsche, "login", fake_login)


@pytest.mark.usefixtures("one_car")
def test_login_sets_device_service_var_without_echo(fake: FakeBalena) -> None:
    result = runner.invoke(cli.app, ["login", "porsche", "--device", "kiosk"], input="me@example.com\npw\n")
    assert result.exit_code == 0, result.output
    assert SECRET not in result.output
    assert "set PORSCHE_TOKEN on service browser: (hidden)" in result.output
    rows = fake.vars["device_service_environment_variable"]
    assert {"id": 100, "service_install": 41, "name": "PORSCHE_TOKEN", "value": TOKEN} in rows


@pytest.mark.usefixtures("one_car")
def test_interactive_target_choice_defaults_to_fleet(fake: FakeBalena) -> None:
    result = runner.invoke(cli.app, ["login", "porsche"], input="\nme@example.com\npw\n")
    assert result.exit_code == 0, result.output
    assert "0. every device in the fleet" in result.output
    assert "1. kiosk (abcdef1)" in result.output
    assert {r["service"] for r in fake.vars["service_environment_variable"]} == {31}


@pytest.mark.usefixtures("one_car")
def test_dry_run_changes_nothing(fake: FakeBalena) -> None:
    args = ["login", "porsche", "--all-devices", "--dry-run"]
    result = runner.invoke(cli.app, args, input="me@example.com\npw\n")
    assert result.exit_code == 0, result.output
    assert "would set PORSCHE_TOKEN" in result.output
    assert all(not rows for rows in fake.vars.values())


def test_device_and_all_devices_conflict(fake: FakeBalena) -> None:
    result = runner.invoke(cli.app, ["login", "porsche", "-d", "kiosk", "--all-devices"])
    assert result.exit_code == 1
    assert "not both" in result.output
    assert not fake.requests


def test_porsche_sets_token_and_issued_at(fake: FakeBalena, monkeypatch: pytest.MonkeyPatch) -> None:
    token = '{"access_token":"at-secret","refresh_token":"rt-secret"}'
    cars = [porsche.Car("VIN1", "Taycan", electric=True), porsche.Car("VIN2", "Taycan 4S", electric=True)]

    def fake_login(email: str, password: str, _ask: object) -> porsche.PorscheLogin:
        assert (email, password) == ("me@example.com", "pw")
        return porsche.PorscheLogin(token, cars)

    monkeypatch.setattr(porsche, "login", fake_login)
    result = runner.invoke(cli.app, ["login", "porsche", "-d", "kiosk"], input="me@example.com\npw\nVIN2\n")
    assert result.exit_code == 0, result.output
    assert "secret" not in result.output
    stored = {r["name"]: r["value"] for r in fake.vars["device_service_environment_variable"]}
    assert stored["PORSCHE_TOKEN"] == token
    assert stored["PORSCHE_VIN"] == "VIN2"
    assert str(stored["PORSCHE_TOKEN_ISSUED_AT"]).endswith("Z")


def test_monimoto_reuses_app_credentials(fake: FakeBalena, monkeypatch: pytest.MonkeyPatch) -> None:
    fake.add("service_environment_variable", 31, "MONIMOTO_APP_BASIC_AUTH", "u:p")
    seen: list[str] = []

    class FakeAuth:
        def __init__(self, basic: str) -> None:
            seen.append(basic)

        def request_code(self, email: str) -> monimoto.Challenge:
            assert email == "me@example.com"
            return monimoto.Challenge(1, "c")

        def confirm(self, _challenge: monimoto.Challenge, code: str) -> str:
            assert code == "123456"
            return "refresh-secret"

        def close(self) -> None:
            pass

    monkeypatch.setattr(monimoto, "MonimotoAuth", FakeAuth)
    result = runner.invoke(cli.app, ["login", "monimoto", "-d", "kiosk"], input="me@example.com\n123456\n")
    assert result.exit_code == 0, result.output
    assert seen == ["u:p"]
    assert "refresh-secret" not in result.output
    stored = {r["name"]: r["value"] for r in fake.vars["device_service_environment_variable"]}
    assert stored["MONIMOTO_REFRESH_TOKEN"] == "refresh-secret"
    assert "MONIMOTO_APP_BASIC_AUTH" not in stored  # reused, not copied to the device


def test_status_shows_where_not_what(fake: FakeBalena, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(cli.out, "width", 200)
    fake.add("service_environment_variable", 31, "PORSCHE_TOKEN", "s3cret-value")
    fake.add("device_service_environment_variable", 40, "WIRELESSTAG_TOKEN", "s3cret-key")
    result = runner.invoke(cli.app, ["status", "--device", "kiosk"])
    assert result.exit_code == 0, result.output
    assert "s3cret" not in result.output
    lines = {line.split("│")[1].strip(): line for line in result.output.splitlines() if line.count("│") > 2}
    assert "fleet service:browser" in lines["PORSCHE_TOKEN"]
    assert "not set" in lines["MONIMOTO_REFRESH_TOKEN"]
    assert "kiosk-creds login monimoto" in lines["MONIMOTO_REFRESH_TOKEN"]
    assert "not set" in lines["WIRELESSTAG_TOKEN"]
    assert "device service:data, which doesn't read it" in lines["WIRELESSTAG_TOKEN"]
