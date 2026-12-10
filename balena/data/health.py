"""Provider health for the kiosk's warnings page, served on /health.

Every provider gets the same common checks, from the server's bookkeeping
(PollRecord), and may add its own through Provider.health(). The common
checks report at most one issue per provider, the most direct cause first:

1. the latest poll raised ProviderError (e.g. ``login_needed``);
2. several polls in a row failed unexpectedly (``poll_failing``);
3. the last good data is older than ``stale_after`` (``stale``), or nothing
   has arrived since start (``no_data``).

Only facts the sidecar observed are reported. In particular no service tells
us when a refresh token will stop working, so there is no "expires in N days";
a dead token shows up as ``login_needed`` on the first refresh that fails.

The response models here are the contract with the page
(balena/browser/src/types/health.d.ts); keep the two in step.
"""

from __future__ import annotations

import datetime as dt
import enum
import os

from pydantic import BaseModel, ConfigDict

from providers import Fix, Issue, PollRecord, Provider, Severity

FAILURES_BEFORE_WARNING = 2


class HealthState(enum.StrEnum):
    OK = "ok"
    STARTING = "starting"
    SOON = "soon"
    NEEDS_YOU = "needs_you"


class _Model(BaseModel):
    model_config = ConfigDict(frozen=True)


class ReportedIssue(Issue):
    """An Issue plus when it was first seen."""

    since: dt.datetime


class AuthInfo(_Model):
    issued_at: str  # as the credentials CLI wrote it into <TOKEN_VAR>_ISSUED_AT


class SourceHealth(_Model):
    source: str
    label: str
    state: HealthState
    last_ok_at: dt.datetime | None
    last_attempt_at: dt.datetime | None
    next_poll_at: dt.datetime | None
    stale_after_s: int
    auth: AuthInfo | None = None
    issues: tuple[ReportedIssue, ...]


class HealthReport(_Model):
    checked_at: dt.datetime
    sources: tuple[SourceHealth, ...]


def ago(seconds: float) -> str:
    minutes = round(seconds / 60)
    if minutes < 60:  # noqa: PLR2004 - minutes in an hour
        return f"{minutes} min"
    if minutes < 48 * 60:
        return f"{round(minutes / 60)} h"
    return f"{round(minutes / 1440)} days"


def stale_after(p: Provider) -> int:
    return p.stale_after if p.stale_after is not None else 3 * p.interval


def common_issues(p: Provider, rec: PollRecord, now: dt.datetime, started_at: dt.datetime) -> list[Issue]:
    """The checks every provider gets. At most one issue."""
    if (e := rec.last_error) is not None:
        login = e.status == "login_needed"
        fix = e.fix
        if fix is None and login and p.creds_service is not None:
            fix = Fix(kind="cli", service=p.creds_service)
        severity = e.severity or (Severity.NEEDS_YOU if login else Severity.SOON)
        return [Issue(code=e.status, severity=severity, title=e.message or e.status, fix=fix)]

    if rec.consecutive_failures >= FAILURES_BEFORE_WARNING:
        detail = f"{rec.consecutive_failures} polls in a row failed ({rec.last_failure})."
        return [Issue(code="poll_failing", severity=Severity.SOON, title="Updates failing", detail=detail)]

    limit = stale_after(p)
    if rec.last_ok_at is not None:
        age = (now - rec.last_ok_at).total_seconds()
        if age > limit:
            return [Issue(code="stale", severity=Severity.SOON, title=f"No fresh data for {ago(age)}")]
    elif (now - started_at).total_seconds() > limit:
        return [Issue(code="no_data", severity=Severity.SOON, title="No data since the kiosk started")]
    return []


def custom_issues(p: Provider, rec: PollRecord) -> list[Issue]:
    try:
        return list(p.health(rec))
    except Exception as e:  # noqa: BLE001 - a broken check must not hide the others
        title = f"Health check failed ({type(e).__name__})"
        return [Issue(code="health_check_failed", severity=Severity.SOON, title=title)]


def state_of(issues: list[ReportedIssue], rec: PollRecord) -> HealthState:
    severities = {i.severity for i in issues}
    if Severity.NEEDS_YOU in severities:
        return HealthState.NEEDS_YOU
    if Severity.SOON in severities:
        return HealthState.SOON
    return HealthState.STARTING if rec.last_attempt_at is None else HealthState.OK


class Tracker:
    """Remembers when each issue was first seen, so "since" survives repeated checks."""

    def __init__(self) -> None:
        self.first_seen: dict[tuple[str, str], dt.datetime] = {}

    def report(self, p: Provider, rec: PollRecord, now: dt.datetime, started_at: dt.datetime) -> SourceHealth:
        issues = common_issues(p, rec, now, started_at) + custom_issues(p, rec)
        current = {(p.name, i.code) for i in issues}
        for key in [k for k in self.first_seen if k[0] == p.name and k not in current]:
            del self.first_seen[key]
        reported = [
            ReportedIssue.model_validate({**i.model_dump(), "since": self.first_seen.setdefault((p.name, i.code), now)})
            for i in issues
        ]

        auth = None
        if p.token_var is not None and (issued := os.environ.get(f"{p.token_var}_ISSUED_AT")) is not None:
            auth = AuthInfo(issued_at=issued)

        return SourceHealth(
            source=p.name,
            label=p.label or p.name,
            state=state_of(reported, rec),
            last_ok_at=rec.last_ok_at,
            last_attempt_at=rec.last_attempt_at,
            next_poll_at=rec.next_poll_at,
            stale_after_s=stale_after(p),
            auth=auth,
            issues=tuple(reported),
        )
