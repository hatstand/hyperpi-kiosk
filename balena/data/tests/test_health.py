from __future__ import annotations

import asyncio
import datetime as dt
import json
from collections.abc import Callable
from typing import Any, override

import pytest

from health import HealthState, SourceHealth, Tracker
from providers import Fix, Issue, PollRecord, Provider, ProviderError, Severity
from server import Sidecar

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


def report(p: Provider, rec: PollRecord, now: dt.datetime = T0, tracker: Tracker | None = None) -> SourceHealth:
    return (tracker or Tracker()).report(p, rec, now, started_at=T0 - dt.timedelta(hours=1))


def codes(h: SourceHealth) -> list[str]:
    return [i.code for i in h.issues]


def test_ok() -> None:
    r = report(Fake(), PollRecord(last_ok_at=T0, last_attempt_at=T0))
    assert r.state is HealthState.OK
    assert r.issues == ()
    assert r.label == "Fake source"
    assert r.stale_after_s == 180


def test_starting_before_first_poll() -> None:
    assert Tracker().report(Fake(), PollRecord(), T0, started_at=T0).state is HealthState.STARTING


def test_login_needed_suggests_the_creds_cli() -> None:
    rec = PollRecord(last_ok_at=T0, last_attempt_at=T0, last_error=ProviderError("login_needed", "Login expired"))
    r = report(Fake(), rec)
    assert r.state is HealthState.NEEDS_YOU
    [issue] = r.issues
    assert issue.code == "login_needed"
    assert issue.title == "Login expired"
    assert issue.fix == Fix(kind="cli", service="fake-creds")


def test_other_provider_errors_default_to_soon_and_keep_their_fix() -> None:
    err = ProviderError("quota", "Quota hit", fix=Fix(kind="text", text="Wait until midnight"))
    r = report(Fake(), PollRecord(last_attempt_at=T0, last_error=err))
    assert r.state is HealthState.SOON
    assert r.issues[0].fix == Fix(kind="text", text="Wait until midnight")


def test_repeated_failures_warn_after_two() -> None:
    one = PollRecord(last_ok_at=T0, last_attempt_at=T0, consecutive_failures=1, last_failure="TimeoutError")
    assert report(Fake(), one).issues == ()
    two = PollRecord(last_ok_at=T0, last_attempt_at=T0, consecutive_failures=2, last_failure="TimeoutError")
    [issue] = report(Fake(), two).issues
    assert issue.code == "poll_failing"
    assert issue.detail is not None
    assert "TimeoutError" in issue.detail


def test_stale_after_three_intervals() -> None:
    rec = PollRecord(last_ok_at=T0 - dt.timedelta(seconds=179), last_attempt_at=T0)
    assert report(Fake(), rec).issues == ()
    rec.last_ok_at = T0 - dt.timedelta(hours=2)
    [issue] = report(Fake(), rec).issues
    assert issue.code == "stale"
    assert issue.title == "No fresh data for 2 h"


def test_no_data_since_start() -> None:
    assert codes(report(Fake(), PollRecord(last_attempt_at=T0))) == ["no_data"]


def test_only_the_most_direct_common_issue() -> None:
    rec = PollRecord(
        last_ok_at=T0 - dt.timedelta(days=1),
        last_attempt_at=T0,
        consecutive_failures=5,
        last_error=ProviderError("login_needed"),
    )
    assert codes(report(Fake(), rec)) == ["login_needed"]


def test_custom_issues_are_added() -> None:
    extra = [Issue(code="budget_low", severity=Severity.SOON, title="82% of budget", detail="Resets 1 Jan")]
    r = report(Fake(extra), PollRecord(last_ok_at=T0, last_attempt_at=T0))
    assert r.state is HealthState.SOON
    [issue] = r.issues
    assert (issue.code, issue.title, issue.detail, issue.since) == ("budget_low", "82% of budget", "Resets 1 Jan", T0)


def test_a_broken_custom_check_is_reported_not_raised() -> None:
    class Broken(Fake):
        @override
        def health(self, record: PollRecord) -> list[Issue]:
            raise KeyError

    assert codes(report(Broken(), PollRecord(last_ok_at=T0, last_attempt_at=T0))) == ["health_check_failed"]


def test_since_survives_until_the_issue_clears() -> None:
    tracker = Tracker()
    rec = PollRecord(last_ok_at=T0, last_attempt_at=T0, last_error=ProviderError("login_needed"))
    report(Fake(), rec, T0, tracker)
    assert report(Fake(), rec, T0 + dt.timedelta(hours=3), tracker).issues[0].since == T0
    rec.last_error = None
    report(Fake(), rec, T0 + dt.timedelta(hours=4), tracker)
    rec.last_error = ProviderError("login_needed")
    again = report(Fake(), rec, T0 + dt.timedelta(hours=5), tracker)
    assert again.issues[0].since == T0 + dt.timedelta(hours=5)


def test_token_issued_at_from_the_creds_cli(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("FAKE_TOKEN_ISSUED_AT", "2026-11-01T10:00:00+00:00")
    auth = report(Fake(), PollRecord(last_ok_at=T0, last_attempt_at=T0)).auth
    assert auth is not None
    assert auth.issued_at == "2026-11-01T10:00:00+00:00"


class Scripted(Fake):
    """Each poll waits for the test to hand it an outcome: a state or an exception."""

    def __init__(self) -> None:
        super().__init__()
        self.interval = 0
        self.outcomes: asyncio.Queue[dict[str, Any] | Exception] = asyncio.Queue()

    @override
    async def poll(self) -> dict[str, Any]:
        outcome = await self.outcomes.get()
        if isinstance(outcome, Exception):
            raise outcome
        return outcome


async def settle(done: Callable[[], bool]) -> None:
    """Let the poller run until done() holds (it is then blocked on the next outcome)."""
    for _ in range(100):
        if done():
            return
        await asyncio.sleep(0)
    msg = "poller did not settle"
    raise AssertionError(msg)


async def get(port: int, path: str) -> tuple[int, dict[str, Any]]:
    reader, writer = await asyncio.open_connection("127.0.0.1", port)
    writer.write(f"GET {path} HTTP/1.1\r\nHost: x\r\n\r\n".encode())
    await writer.drain()
    raw = await reader.read()
    writer.close()
    head, _, body = raw.partition(b"\r\n\r\n")
    status = int(head.split()[1])
    return status, json.loads(body) if body else {}


def test_server_end_to_end() -> None:
    async def run() -> None:
        p = Scripted()
        sidecar = Sidecar([p])
        rec = sidecar.records["fake"]
        server = await sidecar.serve(port=0)
        port = server.sockets[0].getsockname()[1]
        async with server:
            task = asyncio.create_task(sidecar.run_provider(p))

            p.outcomes.put_nowait(ProviderError("login_needed", "Login expired", retry_after=0))
            await settle(lambda: rec.last_error is not None)
            status, health = await get(port, "/health")
            assert status == 200
            [source] = health["sources"]
            assert source["state"] == "needs_you"
            assert source["issues"][0]["fix"] == {"kind": "cli", "service": "fake-creds"}
            assert "detail" not in source["issues"][0]  # None fields are left out

            p.outcomes.put_nowait(TimeoutError())
            await settle(lambda: rec.last_failure == "TimeoutError")
            assert rec.consecutive_failures == 2

            p.outcomes.put_nowait({"value": 1})
            await settle(lambda: rec.last_ok_at is not None)
            task.cancel()
            assert rec.consecutive_failures == 0
            status, state = await get(port, "/fake")
            assert (status, state["status"], state["value"]) == (200, "ok", 1)
            assert await get(port, "/") == (200, {"providers": ["fake"]})
            assert (await get(port, "/nope"))[0] == 404

    asyncio.run(asyncio.wait_for(run(), 5))
