"""Data providers for the kiosk's local data sidecar (see ../server.py).

To add a provider:

1. Create providers/<name>.py with a subclass of Provider and a
   ``create() -> Provider | None`` function. Return None when the provider's
   settings (balena device or fleet variables) are missing, so devices that
   don't use it skip it quietly.
2. Add the module to MODULES below.
3. Add any Python dependencies to ../requirements.txt, pinned.

Secrets come from balena device variables at runtime, never from the repo or
GitHub, because CI builds them into the image. Anything a provider must keep
between restarts (such as a rotated token) goes in ``self.data_dir``, which
is on the ``data`` volume.

Health: the server tracks every provider's polls and reports problems on
``/health`` for the kiosk's warnings page. A provider gets the common checks
for free (stale data, repeated failures, ProviderError). For anything only it
knows about, such as an API budget running low, it overrides ``health()``.
"""

from __future__ import annotations

import dataclasses
import enum
import importlib
import logging
import os
from pathlib import Path
from typing import TYPE_CHECKING, Any, Literal

if TYPE_CHECKING:
    import datetime as dt

LOG = logging.getLogger("data")

MODULES: list[str] = ["porsche"]

DATA_ROOT = Path(os.environ.get("DATA_DIR", "/data"))


class Severity(enum.StrEnum):
    """How urgent an issue is. The warnings page shows the two differently."""

    SOON = "soon"  # degraded, or failing on and off: worth knowing about
    NEEDS_YOU = "needs_you"  # broken until someone does something


@dataclasses.dataclass(frozen=True, kw_only=True)
class Fix:
    """What the person should do about an issue.

    ``kind="cli"`` means "run ``kiosk-creds login <service>`` on your computer"
    (tools/creds); ``kind="text"`` is free text.
    """

    kind: Literal["cli", "text"]
    service: str | None = None
    text: str | None = None

    def to_json(self) -> dict[str, str]:
        out: dict[str, str] = {"kind": self.kind}
        if self.service is not None:
            out["service"] = self.service
        if self.text is not None:
            out["text"] = self.text
        return out


@dataclasses.dataclass(frozen=True, kw_only=True)
class Issue:
    """One problem to show on the warnings page.

    ``code`` is a short stable word (``login_needed``, ``stale``,
    ``budget_low``...). The server records when each code was first seen, so
    returning the same issue on every poll keeps its "since" time.
    """

    code: str
    severity: Severity
    title: str
    detail: str | None = None
    fix: Fix | None = None


class ProviderError(Exception):
    """A known problem the page should show, such as an expired login.

    ``status`` is a short machine-readable word for the page; ``message`` is
    human-readable. ``retry_after`` (seconds) overrides the poll interval, for
    example to avoid hammering a login endpoint. ``severity`` and ``fix`` say
    how the warnings page shows it; ``login_needed`` defaults to needs-you with
    a ``kiosk-creds login`` fix for the provider's ``creds_service``.
    """

    def __init__(
        self,
        status: str,
        message: str = "",
        retry_after: int | None = None,
        *,
        severity: Severity | None = None,
        fix: Fix | None = None,
    ) -> None:
        super().__init__(status)
        self.status = status
        self.message = message
        self.retry_after = retry_after
        self.severity = severity
        self.fix = fix


@dataclasses.dataclass(kw_only=True)
class PollRecord:
    """The server's bookkeeping for one provider, handed to Provider.health()."""

    last_ok_at: dt.datetime | None = None
    last_attempt_at: dt.datetime | None = None
    next_poll_at: dt.datetime | None = None
    consecutive_failures: int = 0
    last_error: ProviderError | None = None  # a known problem from the latest poll
    last_failure: str | None = None  # exception type name of the latest unexpected failure


class Provider:
    """One data source. Subclasses set ``name`` and ``interval`` and implement poll()."""

    name: str = ""
    label: str = ""  # shown on the warnings page; defaults to name
    interval: int = 300  # seconds between polls
    # The tools/creds service that logs in to this source, if any. Login
    # problems then suggest `kiosk-creds login <creds_service>`, and the
    # <TOKEN_VAR>_ISSUED_AT variable the CLI sets is reported as auth detail.
    creds_service: str | None = None
    token_var: str | None = None
    # Data older than this is stale. Defaults to three poll intervals.
    stale_after: int | None = None

    @property
    def data_dir(self) -> Path:
        path = DATA_ROOT / self.name
        path.mkdir(parents=True, exist_ok=True)
        return path

    async def poll(self) -> dict[str, Any]:
        """Return the provider's current state as JSON-serialisable values."""
        raise NotImplementedError

    def health(self, record: PollRecord) -> list[Issue]:  # noqa: ARG002 - for subclasses
        """Return provider-specific issues, beyond the server's common checks.

        Called whenever /health is read, with the server's bookkeeping. Keep it
        cheap: no network calls; record what you need during poll() instead.
        """
        return []


def configured_providers() -> list[Provider]:
    providers: list[Provider] = []
    for module in MODULES:
        try:
            p = importlib.import_module(f"providers.{module}").create()
        except Exception as e:  # noqa: BLE001 - a broken provider must not take down the rest
            LOG.warning("%s: failed to start (%s)", module, type(e).__name__)
            continue
        if p is None:
            LOG.info("%s: not configured, skipping", module)
        else:
            providers.append(p)
    return providers
