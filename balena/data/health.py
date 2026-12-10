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
"""

from __future__ import annotations

import os
from typing import TYPE_CHECKING, Any

from providers import Fix, Issue, Severity

if TYPE_CHECKING:
    import datetime as dt

    from providers import PollRecord, Provider

FAILURES_BEFORE_WARNING = 2


def iso(t: dt.datetime | None) -> str | None:
    return t.isoformat(timespec="seconds") if t else None


def ago(seconds: float) -> str:
    minutes = round(seconds / 60)
    if minutes < 60:  # noqa: PLR2004 - minutes in an hour
        return f"{minutes} min"
    if minutes < 48 * 60:
        return f"{round(minutes / 60)} h"
    return f"{round(minutes / 1440)} days"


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
        return [
            Issue(
                code="poll_failing",
                severity=Severity.SOON,
                title="Updates failing",
                detail=f"{rec.consecutive_failures} polls in a row failed ({rec.last_failure}).",
            )
        ]

    stale_after = p.stale_after or 3 * p.interval
    if rec.last_ok_at is not None:
        age = (now - rec.last_ok_at).total_seconds()
        if age > stale_after:
            return [Issue(code="stale", severity=Severity.SOON, title=f"No fresh data for {ago(age)}")]
    elif (now - started_at).total_seconds() > stale_after:
        return [Issue(code="no_data", severity=Severity.SOON, title="No data since the kiosk started")]
    return []


def custom_issues(p: Provider, rec: PollRecord) -> list[Issue]:
    try:
        return list(p.health(rec))
    except Exception as e:  # noqa: BLE001 - a broken check must not hide the others
        title = f"Health check failed ({type(e).__name__})"
        return [Issue(code="health_check_failed", severity=Severity.SOON, title=title)]


class Tracker:
    """Remembers when each issue was first seen, so "since" survives repeated checks."""

    def __init__(self) -> None:
        self.first_seen: dict[tuple[str, str], dt.datetime] = {}

    def report(self, p: Provider, rec: PollRecord, now: dt.datetime, started_at: dt.datetime) -> dict[str, Any]:
        issues = common_issues(p, rec, now, started_at) + custom_issues(p, rec)
        current = {(p.name, i.code) for i in issues}
        for key in [k for k in self.first_seen if k[0] == p.name and k not in current]:
            del self.first_seen[key]

        out_issues: list[dict[str, Any]] = []
        for i in issues:
            since = self.first_seen.setdefault((p.name, i.code), now)
            item: dict[str, Any] = {"code": i.code, "severity": i.severity.value, "title": i.title, "since": iso(since)}
            if i.detail is not None:
                item["detail"] = i.detail
            if i.fix is not None:
                item["fix"] = i.fix.to_json()
            out_issues.append(item)

        severities = {i.severity for i in issues}
        if Severity.NEEDS_YOU in severities:
            state = "needs_you"
        elif Severity.SOON in severities:
            state = "soon"
        elif rec.last_attempt_at is None:
            state = "starting"
        else:
            state = "ok"

        report: dict[str, Any] = {
            "source": p.name,
            "label": p.label or p.name,
            "state": state,
            "last_ok_at": iso(rec.last_ok_at),
            "last_attempt_at": iso(rec.last_attempt_at),
            "next_poll_at": iso(rec.next_poll_at),
            "stale_after_s": p.stale_after or 3 * p.interval,
            "issues": out_issues,
        }
        if p.token_var is not None and (issued := os.environ.get(f"{p.token_var}_ISSUED_AT")) is not None:
            report["auth"] = {"issued_at": issued}
        return report
