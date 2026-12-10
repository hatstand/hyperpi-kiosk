from __future__ import annotations

import asyncio
import datetime as dt
from typing import TYPE_CHECKING, Any, override

import server
from health import Tracker
from providers import Fix, Issue, PollRecord, Provider, ProviderError, Severity

if TYPE_CHECKING:
    import pytest

T0 = dt.datetime(2026, 12, 10, 12, 0, tzinfo=dt.UTC)


class Fake(Provider):
    name = "fake"
    label = "Fake source"
    interval = 60
    creds_service = "fake-creds"
    token_var = "FAKE_TOKEN"  # noqa: S105

    def __init__(self, extra: list[Issue] | None = None) -> None:
        self.extra = extra or []

    @override
    async def poll(self) -> dict[str, Any]:
        return {}

    @override
    def health(self, record: PollRecord) -> list[Issue]:
        return self.extra


def report(p: Provider, rec: PollRecord, now: dt.datetime = T0, tracker: Tracker | None = None) -> dict[str, Any]:
    return (tracker or Tracker()).report(p, rec, now, started_at=T0 - dt.timedelta(hours=1))


def test_ok() -> None:
    r = report(Fake(), PollRecord(last_ok_at=T0, last_attempt_at=T0))
    assert r["state"] == "ok"
    assert r["issues"] == []
    assert r["label"] == "Fake source"
    assert r["stale_after_s"] == 180


def test_starting_before_first_poll() -> None:
    r = Tracker().report(Fake(), PollRecord(), T0, started_at=T0)
    assert r["state"] == "starting"


def test_login_needed_suggests_the_creds_cli() -> None:
    rec = PollRecord(last_ok_at=T0, last_attempt_at=T0, last_error=ProviderError("login_needed", "Login expired"))
    r = report(Fake(), rec)
    assert r["state"] == "needs_you"
    [issue] = r["issues"]
    assert issue["code"] == "login_needed"
    assert issue["title"] == "Login expired"
    assert issue["fix"] == {"kind": "cli", "service": "fake-creds"}


def test_other_provider_errors_default_to_soon_and_keep_their_fix() -> None:
    err = ProviderError("quota", "Quota hit", fix=Fix(kind="text", text="Wait until midnight"))
    r = report(Fake(), PollRecord(last_attempt_at=T0, last_error=err))
    assert r["state"] == "soon"
    assert r["issues"][0]["fix"] == {"kind": "text", "text": "Wait until midnight"}


def test_repeated_failures_warn_after_two() -> None:
    one = PollRecord(last_ok_at=T0, last_attempt_at=T0, consecutive_failures=1, last_failure="TimeoutError")
    assert report(Fake(), one)["issues"] == []
    two = PollRecord(last_ok_at=T0, last_attempt_at=T0, consecutive_failures=2, last_failure="TimeoutError")
    [issue] = report(Fake(), two)["issues"]
    assert issue["code"] == "poll_failing"
    assert "TimeoutError" in issue["detail"]


def test_stale_after_three_intervals() -> None:
    rec = PollRecord(last_ok_at=T0 - dt.timedelta(seconds=179), last_attempt_at=T0)
    assert report(Fake(), rec)["issues"] == []
    rec.last_ok_at = T0 - dt.timedelta(hours=2)
    [issue] = report(Fake(), rec)["issues"]
    assert issue["code"] == "stale"
    assert issue["title"] == "No fresh data for 2 h"


def test_no_data_since_start() -> None:
    [issue] = report(Fake(), PollRecord(last_attempt_at=T0))["issues"]
    assert issue["code"] == "no_data"


def test_only_the_most_direct_common_issue() -> None:
    rec = PollRecord(
        last_ok_at=T0 - dt.timedelta(days=1),
        last_attempt_at=T0,
        consecutive_failures=5,
        last_error=ProviderError("login_needed"),
    )
    assert [i["code"] for i in report(Fake(), rec)["issues"]] == ["login_needed"]


def test_custom_issues_are_added() -> None:
    extra = [Issue(code="budget_low", severity=Severity.SOON, title="82% of budget", detail="Resets 1 Jan")]
    r = report(Fake(extra), PollRecord(last_ok_at=T0, last_attempt_at=T0))
    assert r["state"] == "soon"
    assert r["issues"] == [
        {
            "code": "budget_low",
            "severity": "soon",
            "title": "82% of budget",
            "since": T0.isoformat(),
            "detail": "Resets 1 Jan",
        }
    ]


def test_a_broken_custom_check_is_reported_not_raised() -> None:
    class Broken(Fake):
        @override
        def health(self, record: PollRecord) -> list[Issue]:
            raise KeyError

    [issue] = report(Broken(), PollRecord(last_ok_at=T0, last_attempt_at=T0))["issues"]
    assert issue["code"] == "health_check_failed"


def test_since_survives_until_the_issue_clears() -> None:
    tracker = Tracker()
    rec = PollRecord(last_ok_at=T0, last_attempt_at=T0, last_error=ProviderError("login_needed"))
    report(Fake(), rec, T0, tracker)
    later = report(Fake(), rec, T0 + dt.timedelta(hours=3), tracker)
    assert later["issues"][0]["since"] == T0.isoformat()
    rec.last_error = None
    report(Fake(), rec, T0 + dt.timedelta(hours=4), tracker)
    rec.last_error = ProviderError("login_needed")
    again = report(Fake(), rec, T0 + dt.timedelta(hours=5), tracker)
    assert again["issues"][0]["since"] == (T0 + dt.timedelta(hours=5)).isoformat()


def test_token_issued_at_from_the_creds_cli(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("FAKE_TOKEN_ISSUED_AT", "2026-11-01T10:00:00+00:00")
    r = report(Fake(), PollRecord(last_ok_at=T0, last_attempt_at=T0))
    assert r["auth"] == {"issued_at": "2026-11-01T10:00:00+00:00"}


def test_server_records_polls() -> None:
    class Flaky(Fake):
        calls = 0

        @override
        async def poll(self) -> dict[str, Any]:
            self.calls += 1
            if self.calls == 1:
                raise ProviderError("login_needed", "Login expired", retry_after=0)
            if self.calls == 2:
                raise TimeoutError
            return {"value": 1}

    async def run() -> None:
        p = Flaky()
        p.interval = 0
        task = asyncio.create_task(server.run_provider(p))
        for _ in range(100):
            await asyncio.sleep(0)
            if p.calls >= 1 and server.records["fake"].last_error is not None:
                break
        with server.states_lock:
            h = server.health_report()
        assert h["sources"][0]["issues"][0]["code"] == "login_needed"
        for _ in range(100):
            await asyncio.sleep(0)
            if server.records["fake"].last_ok_at is not None:
                break
        task.cancel()
        rec = server.records["fake"]
        assert rec.last_ok_at is not None
        assert rec.consecutive_failures == 0
        assert server.states["fake"]["value"] == 1

    asyncio.run(run())
