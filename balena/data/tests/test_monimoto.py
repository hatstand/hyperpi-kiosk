from __future__ import annotations

import asyncio
from pathlib import Path

import pytest

import providers
from providers import PollRecord, ProviderError, Severity, monimoto

NOW = 1_765_368_000.0  # 2025-12-10T12:00Z

DEVICE: dict[str, object] = {
    "blename": "MM1",
    "mm_name": "Ducati",
    "battery_percentage": 82,
    "battery_low": False,
    "battery_charging": False,
    "device_status_label": "Armed",
    "tracking": 0,
    "keys": [{"battery": 64}],
    "temperature": 9,
    "sim_is_deactivated": False,
    "last_known_location": {
        "updated_at": "2025-12-10T11:00:00Z",
        "location": {"gps": {"coordinates": {"latitude": 51.5, "longitude": -0.1}}},
    },
    "reports": [{"time": NOW - 3600, "message_text": "Daily check-in"}],
}


class FakeApi:
    """Stands in for monimoto._request: refresh tokens rotate, /devices needs the access token."""

    def __init__(self, valid_refresh: set[str]) -> None:
        self.valid_refresh = valid_refresh
        self.devices: list[dict[str, object]] = [DEVICE]

    def __call__(self, method: str, url: str, headers: dict[str, str], body: object = None) -> tuple[int, object]:
        path = url.removeprefix("https://api.test")
        if method == "POST" and path == "/auth/tokens":
            assert headers["Authorization"].startswith("Basic ")
            assert isinstance(body, dict)
            if body["refresh_token"] not in self.valid_refresh:
                return 401, {}
            self.valid_refresh = {"rt2"}
            return 200, {"access_token": "at", "refresh_token": "rt2"}
        if method == "GET" and path == "/devices":
            return (200, self.devices) if headers["Authorization"] == "Bearer at" else (401, {})
        return 404, None


@pytest.fixture
def api(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> FakeApi:
    monkeypatch.setattr(providers, "DATA_ROOT", tmp_path)
    monkeypatch.setenv("MONIMOTO_APP_BASIC_AUTH", "u:p")
    monkeypatch.setenv("MONIMOTO_API_HOST", "https://api.test")
    monkeypatch.setenv("MONIMOTO_REFRESH_TOKEN", "seed")
    fake = FakeApi({"seed"})
    monkeypatch.setattr(monimoto, "_request", fake)
    return fake


def create() -> monimoto.MonimotoProvider:
    p = monimoto.create()
    assert p is not None
    return p


def test_unconfigured_is_skipped(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("MONIMOTO_REFRESH_TOKEN", raising=False)
    assert monimoto.create() is None


@pytest.mark.usefixtures("api")
def test_poll_summarises_and_keeps_rotated_token() -> None:
    state = asyncio.run(create().poll())
    d = state["devices"][0]
    assert (d["name"], d["state"], d["battery_pct"], d["fob_battery_pct"]) == ("Ducati", "Armed", 82, 64)
    assert d["location"] == {"lat": 51.5, "lon": -0.1, "updated_at": "2025-12-10T11:00:00Z"}
    # A restart with the same device variable keeps the rotated refresh token.
    assert create().store.state["refresh_token"] == "rt2"  # noqa: S105 - fake token


def test_refused_login_is_login_needed(api: FakeApi) -> None:
    api.valid_refresh = set()
    with pytest.raises(ProviderError) as e:
        asyncio.run(create().poll())
    assert e.value.status == "login_needed"
    assert e.value.retry_after == 3600


def test_healthy_tracker_has_no_issues() -> None:
    assert monimoto.tracker_issues([monimoto.summarize_device(DEVICE)], [], NOW) == []


def test_tracker_problems() -> None:
    bad = DEVICE | {
        "battery_percentage": 15,
        "keys": [{"battery": 10}],
        "reports": [{"time": NOW - 3 * 86400}],
    }
    issues = monimoto.tracker_issues([monimoto.summarize_device(bad)], ["Ducati"], NOW)
    assert [i.code for i in issues] == ["sim_deactivated", "tracker_battery_low", "fob_battery_low", "tracker_silent"]
    assert issues[0].severity is Severity.NEEDS_YOU
    assert issues[3].title == "Ducati: no tracker report for 3 days"


def test_health_uses_the_last_poll(api: FakeApi) -> None:
    api.devices = [DEVICE | {"battery_low": True, "sim_is_deactivated": True}]
    p = create()
    asyncio.run(p.poll())
    codes = {i.code for i in p.health(PollRecord())}
    assert {"tracker_battery_low", "sim_deactivated"} <= codes


def test_api_errors_carry_monimotos_message(api: FakeApi, caplog: pytest.LogCaptureFixture) -> None:
    def refuse(method: str, url: str, headers: dict[str, str], body: object = None) -> tuple[int, object]:
        del method, url, headers, body
        return 417, {"message": "Expectation failed", "token": "not-this"}

    del api
    p = create()
    monimoto._request = refuse  # ty: ignore[invalid-assignment]
    with caplog.at_level("WARNING"), pytest.raises(monimoto.ApiError, match=r"417: Expectation failed$"):
        asyncio.run(p.poll())
    assert "not-this" not in caplog.text
    assert "/auth/tokens returned 417: Expectation failed" in caplog.text
