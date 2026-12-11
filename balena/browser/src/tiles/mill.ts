// Mill heaters tile: each panel heater's room temperature, target and live
// power, read from the local data sidecar's /mill provider
// (balena/data/src/mill.rs), which polls the heaters' local API.
// Read-only: nothing here changes a heater.
//
// Follows the shared tile contract: a classic script that registers
//   KioskTiles.mill = { mount(el, ctx) }
// with ctx = { config: window.KIOSK_CONFIG, zone }. Slot attributes pick what to show:
//   hero         a row per heater (up to four): name, temperature, target and watts
//   pair         one cell: the first heater's name and temperature, with a green dot
//                while it draws power. With data-variant="second" (the pair row's other
//                cell): the second heater the same way, or with only one heater, that
//                heater's target and watts.
//   cap/caption  glance line for the first heater
// mount returns { setVisible(bool), refresh(), unmount() }. Styles are in
// www/tiles/mill.css, which pages that mount the tile link.
(() => {
  const URL = "http://127.0.0.1:8081/mill";
  const REFRESH_MS = 60_000;
  const HERO_ROWS = 4;  // 280px tall hero: four two-line rows still read across the room

  const ESCAPES: Readonly<Record<string, string>> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
  const esc = (s: string): string => s.replace(/[&<>"]/g, ch => ESCAPES[ch] ?? ch);

  const heating = (h: MillHeater): boolean => h.mode !== "Off" && !h.open_window && (h.power_w ?? 0) > 0;

  /** What the heater is doing: the watts while heating, else why not. */
  function activity(h: MillHeater): { html: string; cls: string } {
    if (h.power_w == null) return { html: "--", cls: "idle" };
    if (h.mode === "Off") return { html: "Off", cls: "idle" };
    if (h.open_window) return { html: "Window", cls: "idle" };
    return heating(h) ? { html: `${h.power_w}<span class="unit"> W</span>`, cls: "on" } : { html: "Idle", cls: "idle" };
  }

  const staleCls = (h: MillHeater): string => (h.ok ? "" : " stale");
  const temp = (h: MillHeater, u: KioskUnitFormatter): string => `${u.temp(h.temp_c, 1)}<span class="unit">°</span>`;
  const dot = (h: MillHeater): string => `<span class="heat-dot${heating(h) ? " on" : ""}"></span>`;

  function message(state: MillState | null | undefined): string {
    if (state === null) return "Data service offline";
    if (state === undefined || state.status === "starting") return "Loading…";
    if (state.status === "unreachable") return "Heaters offline";
    return "No heaters";
  }

  function row(h: MillHeater, u: KioskUnitFormatter): string {
    const act = activity(h);
    return `<div class="cell row"><div class="side"><div class="name">${esc(h.name)}</div>` +
      `<div class="value${staleCls(h)}">${temp(h, u)}</div></div>` +
      `<div class="side right"><div class="name">Set ${u.temp(h.set_temp_c)}°</div>` +
      `<div class="value ${act.cls}${staleCls(h)}">${act.html}</div></div></div>`;
  }

  function tempCell(h: MillHeater, u: KioskUnitFormatter): string {
    return `<div class="cell"><div class="name">${dot(h)}<span class="label">${esc(h.name)}</span></div>` +
      `<div class="value${staleCls(h)}">${temp(h, u)}</div></div>`;
  }

  function powerCell(h: MillHeater, u: KioskUnitFormatter): string {
    const act = activity(h);
    return `<div class="cell"><div class="name">Set ${u.temp(h.set_temp_c)}°</div>` +
      `<div class="value ${act.cls}${staleCls(h)}">${act.html}</div></div>`;
  }

  function glance(h: MillHeater, u: KioskUnitFormatter): string {
    const act = activity(h);
    return `<span class="glance-name">${esc(h.name)}</span><b class="${staleCls(h).trim()}">${u.temp(h.temp_c, 1)}°</b>` +
      `<span class="${act.cls}">${act.html}</span>`;
  }

  // state: undefined = not fetched yet, null = sidecar unreachable.
  function render(state: MillState | null | undefined, zone: KioskZone, second: boolean, u: KioskUnitFormatter): string {
    const [first, next] = state?.heaters ?? [];
    if (!first) return `<div class="msg">${message(state)}</div>`;
    if (zone === "hero") return (state?.heaters ?? []).slice(0, HERO_ROWS).map(h => row(h, u)).join("");
    if (zone !== "pair") return glance(first, u);
    if (!second) return tempCell(first, u);
    return next ? tempCell(next, u) : powerCell(first, u);
  }

  function mount(el: HTMLElement, ctx: KioskTileContext): Required<KioskTileHandle> {
    const second = el.dataset["variant"] === "second";
    const units = window.KioskUnits.of(ctx.config);
    const box = document.createElement("div");
    box.className = `mill-tile z-${ctx.zone === "pair" || ctx.zone === "hero" ? ctx.zone : "cap"}`;
    el.appendChild(box);
    let visible = true;
    let last = "";
    let latest: MillState | null | undefined;

    function draw(): void {
      const html = render(latest, ctx.zone, second, units);
      if (html === last) return; // touch the DOM only when something changed
      last = html;
      box.innerHTML = html;
    }

    async function refresh(): Promise<void> {
      try {
        const r = await fetch(URL, { cache: "no-store" });
        latest = r.ok ? (await r.json() as MillState) : null;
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
  (window.KioskTiles ??= {})["mill"] = tile;
})();
