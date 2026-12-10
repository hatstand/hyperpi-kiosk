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

from kiosk_creds import monimoto, porsche, wirelesstag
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


@login_app.command("monimoto")
def login_monimoto(
    fleet: FleetOpt = DEFAULT_FLEET,
    device: DeviceOpt = None,
    *,
    all_devices: AllDevicesOpt = False,
    dry_run: DryRunOpt = False,
) -> None:
    """Monimoto tracker: emails you a code, then sets MONIMOTO_REFRESH_TOKEN.

    Also needs the Monimoto app's own API credentials (MONIMOTO_APP_BASIC_AUTH,
    user:pass). If balena already has them, they're reused.
    """
    ctx = _context(fleet, device, all_devices=all_devices, dry_run=dry_run)
    values: dict[str, str] = {}
    try:
        basic = ctx.balena.get_value(ctx.target, "data", "MONIMOTO_APP_BASIC_AUTH")
    except BalenaError as e:
        _fail(str(e))
    if basic is not None and basic:
        out.print("Using the Monimoto app credentials already in balena.")
    else:
        basic = _ask_secret("Monimoto app credentials (user:pass)")
        values["MONIMOTO_APP_BASIC_AUTH"] = basic
    try:
        auth = monimoto.MonimotoAuth(basic)
        try:
            email = _prompt("Monimoto account email")
            challenge = auth.request_code(email)
            out.print(f"Monimoto has emailed a code to {email}.")
            values["MONIMOTO_REFRESH_TOKEN"] = auth.confirm(challenge, _prompt("Code"))
        finally:
            auth.close()
    except monimoto.LoginError as e:
        _fail(str(e))
    values["MONIMOTO_TOKEN_ISSUED_AT"] = _now()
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


@login_app.command("google-places")
def login_google_places(
    fleet: FleetOpt = DEFAULT_FLEET,
    device: DeviceOpt = None,
    *,
    all_devices: AllDevicesOpt = False,
    dry_run: DryRunOpt = False,
) -> None:
    """Google Places key (EV charger tile): sets KIOSK_EV_GOOGLE_KEY on the browser service.

    Create the key in Google Cloud and restrict it to the Places API (New).
    """
    ctx = _context(fleet, device, all_devices=all_devices, dry_run=dry_run)
    _store(ctx, {"KIOSK_EV_GOOGLE_KEY": _ask_secret("Google Places API key")})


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
