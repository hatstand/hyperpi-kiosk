// Mill heater tile: the panel heater's room temperature, target and live
// power, read from the local data sidecar's /mill provider
// (balena/data/providers/mill.py), which polls the heater's local API.
// Read-only: nothing here changes the heater.
//
// Follows the shared tile contract: a classic script that registers
//   KioskTiles.mill = { mount(el, ctx) }
// with ctx = { config: window.KIOSK_CONFIG, zone }.
//   pair 140x84   one cell; the slot's data-variant picks which:
//                   "temp" (default)  name, then the room temperature
//                   "power"           "Set 19°", then the watts or Idle / Off
//   cap  260x52   glance line: name, temperature, watts (also used for hero and caption)
// mount returns { setVisible(bool), refresh(), unmount() }. Styles are in
// www/tiles/mill.css, which pages that mount the tile link.
(() => {
  const URL = "http://127.0.0.1:8081/mill";
  const REFRESH_MS = 60_000;

  const ESCAPES: Readonly<Record<string, string>> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
  const esc = (s: string): string => s.replace(/[&<>"]/g, ch => ESCAPES[ch] ?? ch);

  type Variant = "temp" | "power";

  const deg = (v: number | undefined, digits: number): string => (v == null ? "--" : v.toFixed(digits));

  /** What the heater is doing, as the power cell's value. */
  function activity(s: MillState): { text: string; cls: string } {
    if (s.mode === "Off") return { text: "Off", cls: "idle" };
    if (s.open_window) return { text: "Window", cls: "idle" };
    if (s.power_w == null) return { text: "--", cls: "" };
    return s.power_w > 0 ? { text: `${s.power_w}<span class="unit"> W</span>`, cls: "on" } : { text: "Idle", cls: "idle" };
  }

  function message(state: MillState | null | undefined): string {
    if (state === null) return "Data service offline";
    if (state === undefined || state.status === "starting") return "Loading…";
    if (state.status === "unreachable") return "Heater offline";
    return "No data";
  }

  // state: undefined = not fetched yet, null = sidecar unreachable.
  function render(state: MillState | null | undefined, zone: KioskZone, variant: Variant): string {
    if (state?.temp_c == null) return `<div class="msg">${message(state)}</div>`;
    const stale = state.status !== "ok" || state.error !== undefined ? " stale" : "";
    const name = esc(state.name ?? "Heater");
    const act = activity(state);
    if (zone === "pair") {
      if (variant === "power") {
        return `<div class="cell"><div class="name">Set ${deg(state.set_temp_c, 0)}°</div>` +
          `<div class="value ${act.cls}${stale}">${act.text}</div></div>`;
      }
      return `<div class="cell"><div class="name">${name}</div>` +
        `<div class="value${stale}">${deg(state.temp_c, 1)}<span class="unit">°</span></div></div>`;
    }
    return `<span class="glance-name">${name}</span><b class="${stale.trim()}">${deg(state.temp_c, 1)}°</b>` +
      `<span class="${act.cls}">${act.text}</span>`;
  }

  function mount(el: HTMLElement, ctx: KioskTileContext): Required<KioskTileHandle> {
    const zone = ctx.zone;
    const variant: Variant = el.dataset["variant"] === "power" ? "power" : "temp";
    const box = document.createElement("div");
    box.className = `mill-tile z-${zone === "pair" ? "pair" : "cap"}`;
    el.appendChild(box);
    let visible = true;
    let last = "";
    let latest: MillState | null | undefined;

    function draw(): void {
      const html = render(latest, zone, variant);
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
