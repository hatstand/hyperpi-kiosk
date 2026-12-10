from __future__ import annotations

import json
import socket
import threading
import urllib.error
import urllib.request

import httpx
import pytest

from kiosk_creds import monimoto, wirelesstag


def test_monimoto_login_flow() -> None:
    def handle(request: httpx.Request) -> httpx.Response:
        assert request.headers["Authorization"] == "Basic dTpw"  # u:p
        body = json.loads(request.content)
        if request.url.path == "/auth/login":
            assert body["email"] == "me@example.com"
            return httpx.Response(200, json={"uid": "u1", "email_challenge": "ch"})
        assert request.url.path == "/auth/confirm"
        assert (body["uid"], body["email_challenge"], body["email_code"]) == ("u1", "ch", 123456)
        return httpx.Response(200, json={"access_token": "a", "refresh_token": "r"})

    auth = monimoto.MonimotoAuth("u:p", transport=httpx.MockTransport(handle))
    challenge = auth.request_code(" Me@Example.com ")
    assert auth.confirm(challenge, "123456") == "r"


def test_monimoto_rejects_bad_input() -> None:
    with pytest.raises(monimoto.LoginError, match="user:pass"):
        monimoto.MonimotoAuth("nocolon")
    refuse = httpx.MockTransport(lambda _r: httpx.Response(401))
    with pytest.raises(monimoto.LoginError, match="refused"):
        monimoto.MonimotoAuth("u:p", transport=refuse).request_code("x@example.com")


def test_monimoto_error_shows_server_message_only() -> None:
    def handle(_r: httpx.Request) -> httpx.Response:
        return httpx.Response(417, json={"message": "Phone number required", "uid": "secret-uid"})

    with pytest.raises(monimoto.LoginError) as e:
        monimoto.MonimotoAuth("u:p", transport=httpx.MockTransport(handle)).request_code("x@example.com")
    assert str(e.value) == "Monimoto /auth/login returned 417: Phone number required"
    plain = httpx.MockTransport(lambda _r: httpx.Response(417, text="<html>nope</html>"))
    with pytest.raises(monimoto.LoginError, match=r"returned 417$"):
        monimoto.MonimotoAuth("u:p", transport=plain).request_code("x@example.com")


def test_wirelesstag_exchange_and_check() -> None:
    def handle(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/access_token.aspx":
            assert b"code=c0de" in request.content
            return httpx.Response(200, json={"access_token": "tok"})
        assert request.headers["Authorization"] == "Bearer tok"
        return httpx.Response(200, json={"d": [{"name": "Lounge", "temperature": 20.5}]})

    transport = httpx.MockTransport(handle)
    assert wirelesstag.exchange("id", "secret", "c0de", transport=transport) == "tok"
    assert wirelesstag.list_tags("tok", transport=transport) == [wirelesstag.Tag("Lounge", 20.5)]


def test_wirelesstag_exchange_error_hides_body() -> None:
    transport = httpx.MockTransport(lambda _r: httpx.Response(400, text="client_secret=oops"))
    with pytest.raises(wirelesstag.LoginError) as e:
        wirelesstag.exchange("id", "secret", "c", transport=transport)
    assert "oops" not in str(e.value)


def test_wirelesstag_redirect_catcher_checks_state() -> None:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    code: list[str] = []
    t = threading.Thread(target=lambda: code.append(wirelesstag.wait_for_code("st", port)))
    t.start()
    base = f"http://127.0.0.1:{port}/"
    for _ in range(50):
        try:
            with pytest.raises(urllib.error.HTTPError):
                urllib.request.urlopen(f"{base}?state=wrong&code=x", timeout=2)  # noqa: S310 - localhost test
            break
        except urllib.error.URLError:
            threading.Event().wait(0.05)
    with urllib.request.urlopen(f"{base}?state=st&code=good", timeout=2) as resp:  # noqa: S310
        assert resp.status == 200
    t.join(timeout=5)
    assert code == ["good"]
