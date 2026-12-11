"""kiosk-creds: log in to the kiosk's services on your computer and store the results in balena.

Secrets are typed at hidden prompts and go straight to balena as service
variables. They are never printed, logged or written to the repo.
"""

from __future__ import annotations

import datetime as dt
import os
from collections import defaultdict
from dataclasses import dataclass
from typing import Annotated, NoReturn

import typer
from rich.console import Console
from rich.table import Table
from rich.text import Text

from kiosk_creds import homeassistant, porsche, wirelesstag
from kiosk_creds.balena import Balena, BalenaError, Device, Fleet, Target, VarLocation, find_token
from kiosk_creds.variables import BY_NAME, VARS

DEFAULT_FLEET = "gh_hatstand/hyperpi"

app = typer.Typer(help=__doc__, no_args_is_help=True, rich_markup_mode=None)
login_app = typer.Typer(help="Log in to a service and store its credentials in balena.", no_args_is_help=True)
app.add_typer(login_app, name="login")

# No markup: device names and service output are printed as they are.
out = Console(highlight=False, markup=False)
err = Console(stderr=True, highlight=False, markup=False)

FleetOpt = Annotated[
    str,
    typer.Option("--fleet", envvar="KIOSK_BALENA_FLEET", help="balena fleet slug."),
]
DeviceOpt = Annotated[
    str | None,
    typer.Option(
        "--device", "-d", help="Device name or UUID (7+ characters). Variables then apply to that device only."
    ),
]
AllDevicesOpt = Annotated[
    bool,
    typer.Option("--all-devices", help="Set fleet-wide variables, for every device in the fleet."),
]
DryRunOpt = Annotated[bool, typer.Option("--dry-run", help="Log in, but don't change anything in balena.")]


@dataclass
class Context:
    balena: Balena
    target: Target
    dry_run: bool

    def describe(self) -> str:
        if isinstance(self.target, Fleet):
            return f"fleet {self.target.slug} (all devices)"
        return f"device {self.target.name} ({self.target.short_uuid}) in {self.target.fleet.slug}"


def _fail(message: str) -> NoReturn:
    err.print(f"Error: {message}", style="red")
    raise typer.Exit(1)


def _prompt(text: str, *, hide: bool = False, default: str | None = None) -> str:
    value: object = typer.prompt(text, hide_input=hide, default=default)
    return str(value).strip()


def _connect() -> Balena:
    try:
        return Balena(find_token(), host=os.environ.get("BALENARC_BALENA_URL", "balena-cloud.com"))
    except BalenaError as e:
        _fail(str(e))


def _choose_target(balena: Balena, fleet_slug: str, device: str | None, *, all_devices: bool) -> Target:
    if device is not None and all_devices:
        _fail("Give --device or --all-devices, not both.")
    fleet = balena.fleet(fleet_slug)
    if all_devices:
        return fleet
    if device is not None:
        return balena.device(fleet, device)
    devices = balena.devices(fleet)
    out.print(f"Where should the variables go? (fleet {fleet.slug})")
    out.print("  0. every device in the fleet")
    for i, d in enumerate(devices, 1):
        out.print(f"  {i}. {d.name} ({d.short_uuid})")
    choice = _prompt("Choose", default="1" if len(devices) == 1 else "0")
    if choice == "0":
        return fleet
    if choice.isdigit() and 1 <= int(choice) <= len(devices):
        return devices[int(choice) - 1]
    _fail(f"No option {choice!r}")


def _context(fleet: str, device: str | None, *, all_devices: bool, dry_run: bool) -> Context:
    balena = _connect()
    try:
        ctx = Context(balena, _choose_target(balena, fleet, device, all_devices=all_devices), dry_run)
    except BalenaError as e:
        balena.close()
        _fail(str(e))
    out.print(f"Target: {ctx.describe()}")
    return ctx


def _store(ctx: Context, values: dict[str, str]) -> None:
    """Set the variables on the target, scoped to the service that reads each one."""
    for name, value in values.items():
        var = BY_NAME[name]
        shown = "(hidden)" if var.secret else value
        if ctx.dry_run:
            out.print(f"  would set {name} on service {var.service}: {shown}")
            continue
        try:
            ctx.balena.set_var(ctx.target, var.service, name, value)
        except BalenaError as e:
            _fail(str(e))
        out.print(f"  set {name} on service {var.service}: {shown}", style="green")
    if not ctx.dry_run:
        out.print("balena restarts the affected services to pick up the new values.")


def _now() -> str:
    return dt.datetime.now(dt.UTC).isoformat(timespec="seconds").replace("+00:00", "Z")


def _ask_secret(prompt: str) -> str:
    value = _prompt(prompt, hide=True)
    if not value:
        _fail(f"{prompt} can't be empty")
    return value


@login_app.command("porsche")
def login_porsche(
    fleet: FleetOpt = DEFAULT_FLEET,
    device: DeviceOpt = None,
    *,
    all_devices: AllDevicesOpt = False,
    dry_run: DryRunOpt = False,
) -> None:
    """Porsche ID (Taycan battery tile): sets PORSCHE_TOKEN, and PORSCHE_VIN if you have several EVs.

    Your password is sent only to Porsche and is not saved anywhere. Porsche ID
    accounts with two-factor login aren't supported by the client library.
    """
    ctx = _context(fleet, device, all_devices=all_devices, dry_run=dry_run)
    email = _prompt("Porsche ID email")
    password = _ask_secret("Porsche ID password")

    def ask_captcha() -> str:
        out.print("Porsche wants a captcha; it's open in your browser.")
        return _prompt("Captcha text")

    try:
        result = porsche.login(email, password, ask_captcha)
    except porsche.LoginError as e:
        _fail(str(e))
    for car in result.cars:
        out.print(f"Found {car.model} ({'electric' if car.electric else 'not electric'}), VIN {car.vin}")
    values = {"PORSCHE_TOKEN": result.token, "PORSCHE_TOKEN_ISSUED_AT": _now()}
    evs = [c for c in result.cars if c.electric]
    if len(evs) > 1:
        values["PORSCHE_VIN"] = _prompt("Which VIN should the kiosk show", default=evs[0].vin)
    _store(ctx, values)


@login_app.command("wirelesstag")
def login_wirelesstag(
    fleet: FleetOpt = DEFAULT_FLEET,
    device: DeviceOpt = None,
    *,
    all_devices: AllDevicesOpt = False,
    dry_run: DryRunOpt = False,
) -> None:
    """Wireless Tag temperatures: OAuth sign-in in your browser, then sets WIRELESSTAG_TOKEN.

    First register an app at https://www.wirelesstag.net/eth/oauth2_apps.html
    with redirect URI http://localhost:8765/ and note its client ID and secret.
    Your Wireless Tag password is typed only into wirelesstag.net.
    """
    ctx = _context(fleet, device, all_devices=all_devices, dry_run=dry_run)
    client_id = _prompt("Wireless Tag client ID")
    client_secret = _ask_secret("Wireless Tag client secret")
    try:
        token, tags = wirelesstag.login(client_id, client_secret, out.print)
    except wirelesstag.LoginError as e:
        _fail(str(e))
    out.print("Token works. Tags on your selected Tag Manager:")
    for t in tags:
        out.print(f"  {t.name}: {t.temperature:.1f}°C")
    _store(ctx, {"WIRELESSTAG_TOKEN": token, "WIRELESSTAG_TOKEN_ISSUED_AT": _now()})


def _pick(what: str, found: list[homeassistant.Entity]) -> str | None:
    """Choose one entity for `what`: the only match, or a numbered choice. None skips it."""
    if len(found) == 1:
        out.print(f"{what}: {found[0].entity_id} ({found[0].describe()})")
        return found[0].entity_id
    out.print(f"{what}? (0 skips it)")
    for i, e in enumerate(found, 1):
        out.print(f"  {i}. {e.entity_id} ({e.describe()})")
    choice = _prompt("Choose, or type an entity id", default="1" if found else "0")
    if choice == "0":
        return None
    if choice.isdigit() and 1 <= int(choice) <= len(found):
        return found[int(choice) - 1].entity_id
    return choice


def _pick_zones(found: list[homeassistant.Entity]) -> list[homeassistant.Entity]:
    """Heating zones for the Heating page, in the order chosen. Empty skips them."""
    if not found:
        out.print("No climate entities, so the Heating page keeps its Wireless Tag and Mill sources.")
        return []
    out.print("Heating zones (Home Assistant climate entities):")
    for i, e in enumerate(found, 1):
        now = e.attributes.current_temperature
        shown = f", {now:g}°" if now is not None else ""
        out.print(f"  {i}. {e.attributes.friendly_name or e.entity_id} ({e.entity_id}{shown})")
    choice = _prompt("Zones for the Heating page, in order (e.g. 3,1,2; 0 for none)", default="all")
    if choice == "0":
        return []
    if choice == "all":
        return found
    picked: list[homeassistant.Entity] = []
    for part in choice.split(","):
        n = part.strip()
        if not (n.isdigit() and 1 <= int(n) <= len(found)):
            _fail(f"No zone {n!r}")
        picked.append(found[int(n) - 1])
    return picked


@login_app.command("homeassistant")
def login_homeassistant(
    fleet: FleetOpt = DEFAULT_FLEET,
    device: DeviceOpt = None,
    *,
    all_devices: AllDevicesOpt = False,
    dry_run: DryRunOpt = False,
) -> None:
    """Home Assistant (Energy and Heating pages): sets HA_URL, HA_TOKEN, energy entities and HA_ZONES.

    Make a long-lived access token in Home Assistant under your profile,
    Security tab. Run this on a computer on the same tailnet: a MagicDNS name
    such as http://homeassistant:8123 is stored as its tailnet IP, because the
    kiosk doesn't use MagicDNS. Octopus Energy Home Mini sensors are found
    automatically. Picking heating zones (climate entities) makes the Heating
    page show them in place of the House and Mill pages.
    """
    ctx = _context(fleet, device, all_devices=all_devices, dry_run=dry_run)
    url = _prompt("Home Assistant URL", default="http://homeassistant:8123").rstrip("/")
    token = _ask_secret("Long-lived access token")
    try:
        kiosk_url = homeassistant.tailnet_url(url)
        states = homeassistant.fetch_states(kiosk_url, token)
    except homeassistant.LoginError as e:
        _fail(str(e))
    if kiosk_url != url:
        out.print(f"The kiosk will use {kiosk_url} (no MagicDNS there).")
    found = homeassistant.candidates(states)
    entities = {
        "HA_POWER_ENTITY": _pick("Power now", found.power),
        "HA_ENERGY_ENTITY": _pick("Energy used today", found.energy),
        "HA_COST_ENTITY": _pick("Cost today", found.cost),
    }
    zones = _pick_zones(found.zones)
    if all(v is None for v in entities.values()) and not zones:
        _fail("Pick at least one energy entity or heating zone")
    values = {"HA_URL": kiosk_url, "HA_TOKEN": token, "HA_TOKEN_ISSUED_AT": _now()}
    values.update({k: v for k, v in entities.items() if v is not None})
    if zones:
        areas = homeassistant.area_names(kiosk_url, token, [z.entity_id for z in zones])
        values["HA_ZONES"] = homeassistant.zones_value(zones, areas)
        values["KIOSK_HEATING_SOURCE"] = "ha"
    _store(ctx, values)


@login_app.command("tailscale")
def login_tailscale(
    fleet: FleetOpt = DEFAULT_FLEET,
    device: DeviceOpt = None,
    *,
    all_devices: AllDevicesOpt = False,
    dry_run: DryRunOpt = False,
) -> None:
    """Tailscale (reach Home Assistant on your tailnet): sets TAILSCALE_AUTHKEY.

    Make a key at https://login.tailscale.com/admin/settings/keys: not reusable,
    not ephemeral (an ephemeral node vanishes whenever the kiosk is offline), and
    pre-approved if your tailnet approves devices. The kiosk logs in once with it
    and keeps its own node key, so the auth key may expire afterwards.
    """
    ctx = _context(fleet, device, all_devices=all_devices, dry_run=dry_run)
    key = _ask_secret("Tailscale auth key")
    if not key.startswith("tskey-auth-"):
        _fail("That isn't an auth key: they start with tskey-auth-")
    _store(ctx, {"TAILSCALE_AUTHKEY": key})


def _where(loc: VarLocation) -> str:
    return f"{loc.scope}:{loc.service}" if loc.service is not None else loc.scope


@app.command()
def status(fleet: FleetOpt = DEFAULT_FLEET, device: DeviceOpt = None) -> None:
    """Show which credentials are set, and where (fleet, device, which service). Never shows values."""
    with _connect() as balena:
        try:
            f = balena.fleet(fleet)
            target: Target = balena.device(f, device) if device is not None else f
            found = balena.locations(target)
        except BalenaError as e:
            _fail(str(e))
    by_name: dict[str, list[VarLocation]] = defaultdict(list)
    for loc in found:
        by_name[loc.name].append(loc)
    title = f"{target.name} ({target.short_uuid})" if isinstance(target, Device) else f"fleet {target.slug}"
    table = Table(title=Text(f"Kiosk credentials: {title}"))
    for col in ("Variable", "Service", "Set at", "Fix with"):
        table.add_column(col)
    for var in VARS:
        locs = by_name.get(var.name, [])
        relevant = [loc for loc in locs if loc.service in {None, var.service}]
        where = Text(", ".join(_where(loc) for loc in relevant)) if relevant else Text("not set", style="yellow")
        wrong = [loc for loc in locs if loc.service not in {None, var.service}]
        if wrong:
            where.append(f" (also on {', '.join(_where(loc) for loc in wrong)}, which doesn't read it)", style="red")
        table.add_row(var.name, var.service, where, f"kiosk-creds login {var.login}")
    out.print(table)
    if isinstance(target, Fleet):
        out.print("Device-level overrides aren't shown; pass --device to see one device.")


def main() -> None:
    app()
