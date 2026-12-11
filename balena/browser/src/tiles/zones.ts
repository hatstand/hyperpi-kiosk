// Heating zones tile: one row per Home Assistant heating zone (climate entity),
// from the data sidecar's /homeassistant provider (balena/data/src/homeassistant.rs,
// HA_ZONES). It brings the Wireless Tag rooms, the Mill heaters and shinywaffle's
// radiators together as Home Assistant sees them.
//
// Follows the shared tile contract: a classic script that registers
//   KioskTiles.zones = { mount(el, ctx) }
// with ctx = { config: window.KIOSK_CONFIG, zone }. Only the tall hero is
// supported: a row per zone, up to five, each the room's name with a dot (green
// while it heats) and its temperature. Targets are left out to keep five rows
// readable from across the room.
// mount returns { setVisible(bool), refresh(), unmount() }. Styles are in
// www/tiles/zones.css.
(() => {
  const URL = "http://127.0.0.1:8081/homeassistant";
  const REFRESH_MS = 30_000;
  const MAX_ROWS = 5; // 280px tall hero: five one-line rows at 36px
  // Generic Thermostat and Mill report at least every few minutes.
  const STALE_MS = 15 * 60_000;

  const ESCAPES: Readonly<Record<string, string>> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
  const esc = (s: string): string => s.replace(/[&<>"]/g, ch => ESCAPES[ch] ?? ch);

  function message(state: HomeAssistantState | null | undefined): string {
    if (state === null) return "Data service offline";
    if (state === undefined || state.status === "starting") return "Loading…";
    if (state.status === "login_needed") return "Home Assistant login needed";
    return "No heating zones";
  }

  function stale(z: HomeAssistantZone, now: number): boolean {
    return !z.ok || (z.updated_at !== null && now - Date.parse(z.updated_at) > STALE_MS);
  }

  function row(z: HomeAssistantZone, u: KioskUnitFormatter, now: number): string {
    const dot = z.action === "heating" ? " on" : "";
    const cls = stale(z, now) ? " stale" : z.action === "off" ? " off" : "";
    return `<div class="cell row"><div class="name"><span class="heat-dot${dot}"></span>` +
      `<span class="label">${esc(z.name)}</span></div>` +
      `<div class="value${cls}">${u.temp(z.temp_c, 1)}<span class="unit">°</span></div></div>`;
  }

  // state: undefined = not fetched yet, null = sidecar unreachable.
  function render(state: HomeAssistantState | null | undefined, u: KioskUnitFormatter, now: number): string {
    const zones = state?.zones ?? [];
    if (!zones.length) return `<div class="msg">${message(state)}</div>`;
    return zones.slice(0, MAX_ROWS).map(z => row(z, u, now)).join("");
  }

  function mount(el: HTMLElement, ctx: KioskTileContext): Required<KioskTileHandle> {
    const units = window.KioskUnits.of(ctx.config);
    const box = document.createElement("div");
    box.className = "zones-tile";
    el.appendChild(box);
    let visible = true;
    let last = "";
    let latest: HomeAssistantState | null | undefined;

    function draw(): void {
      const html = render(latest, units, Date.now());
      if (html === last) return; // touch the DOM only when something changed
      last = html;
      box.innerHTML = html;
    }

    async function refresh(): Promise<void> {
      try {
        const r = await fetch(URL, { cache: "no-store" });
        latest = r.ok ? ((await r.json()) as HomeAssistantState) : null;
      } catch {
        latest = null;
      }
      if (visible) draw();
    }

    void refresh();
    const timer = setInterval(() => void refresh(), REFRESH_MS);
    return {
      setVisible(v) { visible = v; if (visible) draw(); },
      refresh() { void refresh(); },
      unmount() { clearInterval(timer); box.remove(); },
    };
  }

  const tile: KioskTile = { mount };
  (window.KioskTiles ??= {})["zones"] = tile;
})();
