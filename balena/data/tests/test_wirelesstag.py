from __future__ import annotations

import datetime as dt

from providers import Severity, wirelesstag

NOW = 1_765_368_000.0  # 2025-12-10T12:00Z


def iso(ts: float) -> str:
    return dt.datetime.fromtimestamp(ts, dt.UTC).isoformat(timespec="seconds")


def tag(name: str, **kw: object) -> dict[str, object]:
    return {"name": name, "battery": 80, "updated_at": iso(NOW - 600), "out_of_range": False} | kw


def test_parse_tag() -> None:
    raw = {
        "name": " Loft ",
        "uuid": "u",
        "temperature": 7.04,
        "cap": 0,
        "batteryRemaining": 0.2,
        "lastComm": 134_100_000_000_000_000,
        "alive": True,
        "OutOfRange": True,
    }
    t = wirelesstag.parse_tag(raw)
    assert t["name"] == "Loft"
    assert t["temp_c"] == 7.0
    assert t["humidity"] is None
    assert t["battery"] == 20
    assert t["updated_at"] == "2025-12-12T08:00:00+00:00"
    assert t["out_of_range"] is True


def test_select_tags_orders_and_filters() -> None:
    tags = [tag("Kitchen"), tag("Loft")]
    assert [t["name"] for t in wirelesstag.select_tags(tags, ["loft", "Nope", "kitchen"])] == ["Loft", "Kitchen"]


def test_healthy_tags_have_no_issues() -> None:
    assert wirelesstag.tag_issues([tag("Kitchen")], NOW) == []


def test_low_battery_and_offline_tags() -> None:
    issues = wirelesstag.tag_issues(
        [tag("Loft", battery=10), tag("Garage", out_of_range=True), tag("Shed", updated_at=iso(NOW - 4 * 3600))],
        NOW,
    )
    assert [i.code for i in issues] == ["tag_battery_low:Loft", "tag_offline:Garage", "tag_offline:Shed"]
    assert all(i.severity is Severity.SOON for i in issues)
    assert issues[0].detail == "10% left"
