#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["pyporscheconnectapi-bartolije==1.0.4"]
# ///
"""Log in to Porsche ID once, on your own computer, and print a kiosk token.

    uv run balena/data/porsche-login.py

Paste the printed line into the PORSCHE_TOKEN device variable in balena. Your
password is only sent to Porsche (identity.porsche.com) and is not saved.
"""

from __future__ import annotations

import asyncio
import getpass
import json
import tempfile
import webbrowser
from pathlib import Path

from pyporscheconnectapi.account import PorscheConnectAccount
from pyporscheconnectapi.connection import Connection
from pyporscheconnectapi.exceptions import PorscheCaptchaRequiredError
from pyporscheconnectapi.oauth2 import Captcha


async def main() -> None:
    email = input("Porsche ID email: ")
    password = getpass.getpass("Porsche ID password: ")
    conn = Connection(email, password)
    account = PorscheConnectAccount(connection=conn)
    try:
        for _ in range(3):
            try:
                vehicles = await account.get_vehicles()
                break
            except PorscheCaptchaRequiredError as e:
                page = Path(tempfile.mkdtemp()) / "porsche-captcha.html"
                page.write_text(f'<!doctype html><title>Captcha</title><img src="{e.captcha}">')
                print(f"Porsche wants a captcha. Opening {page}")
                webbrowser.open(page.as_uri())
                conn.oauth2_client.captcha = Captcha(input("Captcha text: ").strip(), e.state)
        else:
            raise SystemExit("Captcha not accepted three times; try again later.")

        for v in vehicles:
            kind = "electric" if v.has_electric_drivetrain else "not electric"
            print(f"Found {v.model_name} ({kind}), VIN {v.vin}")
        print("\nPORSCHE_TOKEN (paste the whole line into balena, keep it private):\n")
        print(json.dumps(dict(conn.token), separators=(",", ":")))
    finally:
        await conn.close()


if __name__ == "__main__":
    asyncio.run(main())
