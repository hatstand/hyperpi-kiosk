"""An in-memory stand-in for the parts of the balena v7 API the CLI uses."""

from __future__ import annotations

import json
import re
from dataclasses import dataclass, field

import httpx

FLEET_ID = 10
DEVICE_ID = 20
SERVICES = {30: "data", 31: "browser"}
INSTALLS = {40: 30, 41: 31}  # service_install id -> service id, all on DEVICE_ID

VAR_PARENT = {
    "application_environment_variable": "application",
    "service_environment_variable": "service",
    "device_environment_variable": "device",
    "device_service_environment_variable": "service_install",
}


@dataclass
class FakeBalena:
    vars: dict[str, list[dict[str, object]]] = field(default_factory=lambda: {r: [] for r in VAR_PARENT})
    requests: list[httpx.Request] = field(default_factory=list)
    next_id: int = 100

    def add(self, resource: str, parent: int, name: str, value: str) -> None:
        self.vars[resource].append({"id": self.next_id, VAR_PARENT[resource]: parent, "name": name, "value": value})
        self.next_id += 1

    def transport(self) -> httpx.MockTransport:
        return httpx.MockTransport(self.handle)

    def handle(self, request: httpx.Request) -> httpx.Response:
        self.requests.append(request)
        path = request.url.path.removeprefix("/v7/")
        if m := re.fullmatch(r"(\w+)\((\d+)\)", path):
            assert request.method == "PATCH"
            row = next(r for r in self.vars[m[1]] if r["id"] == int(m[2]))
            row.update(json.loads(request.content))
            return httpx.Response(200)
        if request.method == "POST":
            body = json.loads(request.content)
            self.add(path, body[VAR_PARENT[path]], body["name"], body["value"])
            return httpx.Response(201, json={})
        return httpx.Response(200, json={"d": self.query(path, request.url.params.get("$filter", ""))})

    def query(self, resource: str, f: str) -> list[dict[str, object]]:
        match resource:
            case "application":
                return [{"id": FLEET_ID, "slug": "gh_hatstand/hyperpi"}] if "gh_hatstand/hyperpi" in f else []
            case "device":
                return [
                    {"id": DEVICE_ID, "uuid": "abcdef1234567890", "device_name": "kiosk"},
                    {"id": 21, "uuid": "abcdef9999999999", "device_name": "spare"},
                ]
            case "service":
                rows: list[dict[str, object]] = [{"id": i, "service_name": n} for i, n in SERVICES.items()]
                return [r for r in rows if f"service_name eq '{r['service_name']}'" in f or "service_name" not in f]
            case "service_install":
                installs = INSTALLS.items()
                if m := re.search(r"service_name eq '(\w+)'", f):
                    installs = [(i, s) for i, s in installs if SERVICES[s] == m[1]]
                return [{"id": i, "installs__service": {"__id": s}} for i, s in installs]
        rows = self.vars[resource]
        if m := re.search(r"(?<!_)name eq '(\w+)'", f):
            rows = [r for r in rows if r["name"] == m[1]]
        if m := re.search(r"(service_install|service) eq (\d+)", f):
            rows = [r for r in rows if r[m[1]] == int(m[2])]
        if m := re.search(r"service_name eq '(\w+)'", f):
            parent = VAR_PARENT[resource]
            wanted = {i for i, n in SERVICES.items() if n == m[1]}
            if parent == "service_install":
                wanted = {i for i, s in INSTALLS.items() if s in wanted}
            rows = [r for r in rows if r[parent] in wanted]
        return [{**r, VAR_PARENT[resource]: {"__id": r[VAR_PARENT[resource]]}} for r in rows]
