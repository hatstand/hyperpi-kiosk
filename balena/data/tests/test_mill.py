from __future__ import annotations

import asyncio

import httpx
import pytest

from providers import ProviderError, Severity, mill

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
    s = mill.parse_status("Heater", REPLY)
    assert s.model_dump() == {
        "name": "Heater",
        "temp_c": 19.0,
        "set_temp_c": 19.0,
        "power_w": 293,
        "control_pct": 20,
        "mode": "Weekly program",
        "open_window": False,
        "locked": False,
    }


def test_parse_status_open_window_and_lock() -> None:
    s = mill.parse_status(
        "Heater", REPLY | {"open_window_active_now": "Enabled active now", "lock_active": "Child lock"}
    )
    assert s.open_window is True
    assert s.locked is True


def test_parse_status_rejects_error_reply() -> None:
    with pytest.raises(ValueError, match="error"):
        mill.parse_status("Heater", REPLY | {"status": "Failed"})


def test_create_needs_host(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("MILL_HOST", raising=False)
    assert mill.create() is None
    monkeypatch.setenv("MILL_HOST", "192.168.86.37")
    p = mill.create()
    assert p is not None
    assert p.base == "http://192.168.86.37"
    assert p.display_name == "Heater"


def test_poll_unreachable_is_provider_error(monkeypatch: pytest.MonkeyPatch) -> None:
    def refuse(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("refused", request=request)

    real_client = httpx.AsyncClient

    def client(**kw: object) -> httpx.AsyncClient:
        return real_client(transport=httpx.MockTransport(refuse), timeout=kw.get("timeout"))  # ty: ignore[invalid-argument-type]

    monkeypatch.setattr(mill.httpx, "AsyncClient", client)
    with pytest.raises(ProviderError) as e:
        asyncio.run(mill.Mill("192.168.86.37", "Heater").poll())
    assert e.value.status == "unreachable"
    assert e.value.severity is Severity.SOON
