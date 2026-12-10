#!/usr/bin/env python3
"""Get a Wireless Tag OAuth2 access token for the kiosk. Run once on a laptop.

1. Sign in at https://www.wirelesstag.net/eth/oauth2_apps.html and register an
   app (any name). Set its redirect URI to http://localhost:8765/ if the form
   asks for one. Note the client ID and client secret.
2. Run:  python3 wirelesstag_login.py
   It asks for the client ID and secret, opens the Wireless Tag sign-in page in
   your browser, and catches the redirect on localhost.
3. Paste the printed token into a balena device variable named
   WIRELESSTAG_TOKEN (service: data).

Your Wireless Tag password is typed only into wirelesstag.net in your browser.
Python 3.9+, standard library only.
"""

from __future__ import annotations

import getpass
import http.server
import json
import secrets
import sys
import urllib.parse
import urllib.request
import webbrowser
from typing import Any, override

HOST = "https://www.mytaglist.com"
PORT = 8765
REDIRECT = f"http://localhost:{PORT}/"


def wait_for_code(state: str) -> str:
    result: dict[str, str] = {}

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            q = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query)
            if q.get("state", [""])[0] != state or "code" not in q:
                self.send_response(400)
                self.end_headers()
                self.wfile.write(b"Missing code or wrong state; try again.")
                return
            result["code"] = q["code"][0]
            self.send_response(200)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.end_headers()
            self.wfile.write(b"Done. You can close this tab and go back to the terminal.")

        @override
        def log_message(self, format: str, *args: Any) -> None:
            pass

    with http.server.HTTPServer(("127.0.0.1", PORT), Handler) as server:
        while "code" not in result:
            server.handle_request()
    return result["code"]


def main() -> int:
    client_id = input("Client ID: ").strip()
    client_secret = getpass.getpass("Client secret: ").strip()
    state = secrets.token_urlsafe(16)
    url = f"{HOST}/oauth2/authorize.aspx?" + urllib.parse.urlencode(
        {"client_id": client_id, "state": state, "redirect_uri": REDIRECT}
    )
    print(f"\nOpening your browser to sign in. If it doesn't open, visit:\n  {url}\n")
    webbrowser.open(url)
    code = wait_for_code(state)

    body = urllib.parse.urlencode({"client_id": client_id, "client_secret": client_secret, "code": code}).encode()
    req = urllib.request.Request(f"{HOST}/oauth2/access_token.aspx", data=body, method="POST")  # noqa: S310 - fixed https URL
    with urllib.request.urlopen(req, timeout=30) as resp:  # noqa: S310 - fixed https URL
        text = resp.read().decode()
    try:
        token = json.loads(text)["access_token"]
    except (ValueError, KeyError):
        print(f"Unexpected token response: {text[:500]}", file=sys.stderr)
        return 1

    # Check it works before handing it over.
    check = urllib.request.Request(
        "https://wirelesstag.net/ethClient.asmx/GetTagList",
        data=b"{}",
        method="POST",
        headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json; charset=utf-8"},
    )
    with urllib.request.urlopen(check, timeout=30) as resp:  # noqa: S310 - fixed https URL
        tags = json.load(resp).get("d", [])
    print("Token works. Tags on your selected Tag Manager:")
    for t in tags:
        print(f"  {t.get('name')}: {t.get('temperature', 0):.1f}°C")
    print("\nSet this balena device variable (service: data):\n")
    print(f"  WIRELESSTAG_TOKEN={token}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
