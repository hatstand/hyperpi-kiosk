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
"""

from __future__ import annotations

import importlib
import logging
import os
from pathlib import Path
from typing import Any

LOG = logging.getLogger("data")

MODULES: list[str] = ["porsche", "wirelesstag", "monimoto"]

DATA_ROOT = Path(os.environ.get("DATA_DIR", "/data"))


class ProviderError(Exception):
    """A known problem the page should show, such as an expired login.

    ``status`` is a short machine-readable word for the page; ``message`` is
    human-readable. ``retry_after`` (seconds) overrides the poll interval, for
    example to avoid hammering a login endpoint.
    """

    def __init__(self, status: str, message: str = "", retry_after: int | None = None) -> None:
        super().__init__(status)
        self.status = status
        self.message = message
        self.retry_after = retry_after


class Provider:
    """One data source. Subclasses set ``name`` and ``interval`` and implement poll()."""

    name: str = ""
    interval: int = 300  # seconds between polls

    @property
    def data_dir(self) -> Path:
        path = DATA_ROOT / self.name
        path.mkdir(parents=True, exist_ok=True)
        return path

    async def poll(self) -> dict[str, Any]:
        """Return the provider's current state as JSON-serialisable values."""
        raise NotImplementedError


def configured_providers() -> list[Provider]:
    providers = []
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
