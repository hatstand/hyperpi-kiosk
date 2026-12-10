from __future__ import annotations

import asyncio

import httpx
import pytest

from providers import PollRecord, ProviderError, Severity, mill

# A real reply from a Mill Gen4 panel heater (firmware 0x261023).
REPLY = {
    "ambient_temperature": 19.02393913269043,
    "current_power": 293,
    "control_signal": 20,
    "lock_active": "No lock",
    "open_window_active_now": "Enabled not active now",
    "raw_ambient_temperature": 19.02393913269043,
    "set_temperature": 19,
    "switched_on": False,
    "connected_to_cloud": True,
    "operation_mode": "Weekly program",
    "status": "ok",
}


def test_parse_status() -> None:
    assert mill.parse_status(REPLY).model_dump() == {
        "temp_c": 19.0,
        "set_temp_c": 19.0,
        "power_w": 293,
        "control_pct": 20,
        "mode": "Weekly program",
        "open_window": False,
        "locked": False,
    }


def test_parse_status_open_window_and_lock() -> None:
    s = mill.parse_status(REPLY | {"open_window_active_now": "Enabled active now", "lock_active": "Child lock"})
    assert s.open_window is True
    assert s.locked is True


def test_parse_status_rejects_error_reply() -> None:
    with pytest.raises(ValueError, match="error"):
        mill.parse_status(REPLY | {"status": "Failed"})


def test_parse_hosts() -> None:
    assert mill.parse_hosts("192.168.86.37") == [mill.Heater(name="Heater", host="192.168.86.37")]
    assert mill.parse_hosts(" Living room = 192.168.86.37 , 192.168.86.40,, ") == [
        mill.Heater(name="Living room", host="192.168.86.37"),
        mill.Heater(name="Heater 2", host="192.168.86.40"),
    ]
    assert mill.parse_hosts("") == []
    assert mill.Heater(name="x", host="10.0.0.1").url == "http://10.0.0.1/control-status"


def test_create_needs_host(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("MILL_HOST", raising=False)
    assert mill.create() is None
    monkeypatch.setenv("MILL_HOST", "A=10.0.0.1,B=10.0.0.2")
    p = mill.create()
    assert p is not None
    assert [h.name for h in p.heaters] == ["A", "B"]


def with_transport(monkeypatch: pytest.MonkeyPatch, handler: object) -> None:
    real_client = httpx.AsyncClient

    def client(**kw: object) -> httpx.AsyncClient:
        return real_client(transport=httpx.MockTransport(handler), timeout=kw.get("timeout"))  # ty: ignore[invalid-argument-type]

    monkeypatch.setattr(mill.httpx, "AsyncClient", client)


def test_one_heater_down_keeps_the_others(monkeypatch: pytest.MonkeyPatch) -> None:
    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.host == "10.0.0.2":
            raise httpx.ConnectError("refused", request=request)
        return httpx.Response(200, json=REPLY)

    with_transport(monkeypatch, handler)
    p = mill.Mill(mill.parse_hosts("A=10.0.0.1,B=10.0.0.2"))
    for _ in range(mill.FAILURES_BEFORE_WARNING):
        state = asyncio.run(p.poll())
    a, b = state["heaters"]
    assert a["ok"] is True
    assert a["temp_c"] == 19.0
    assert a["updated_at"] is not None
    assert b["ok"] is False
    assert b["temp_c"] is None
    issues = p.health(PollRecord())
    assert [i.code for i in issues] == ["heater_offline:B"]
    assert issues[0].severity is Severity.SOON


def test_heater_warns_only_after_several_misses() -> None:
    heaters = mill.parse_hosts("A=10.0.0.1")
    tracked = {"A": mill.Tracked(failures=mill.FAILURES_BEFORE_WARNING - 1)}
    assert mill.heater_issues(heaters, tracked) == []


def test_all_heaters_down_is_provider_error(monkeypatch: pytest.MonkeyPatch) -> None:
    def refuse(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("refused", request=request)

    with_transport(monkeypatch, refuse)
    with pytest.raises(ProviderError) as e:
        asyncio.run(mill.Mill(mill.parse_hosts("10.0.0.1")).poll())
    assert e.value.status == "unreachable"
    assert e.value.severity is Severity.SOON
