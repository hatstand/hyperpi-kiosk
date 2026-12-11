// Home energy tile: power right now, and today's usage and cost, from Home
// Assistant through the data sidecar's /homeassistant provider
// (balena/data/src/homeassistant.rs). Built for Octopus Energy with a Home Mini,
// which reports about once a minute.
//
// Follows the shared tile contract: a classic script that registers
//   KioskTiles.energy = { mount(el, ctx) }
// with ctx = { config: window.KIOSK_CONFIG, zone }. What it shows:
//   hero                       power now, the one big number
//   pair                       energy used today (kWh)
//   pair, data-variant="cost"  cost today
// mount returns { setVisible(bool), refresh(), unmount() }. Styles are in
// www/tiles/energy.css, which pages that mount the tile link.
(() => {
  const URL = "http://127.0.0.1:8081/homeassistant";
  const REFRESH_MS = 30_000;
  // The Home Mini reports every minute; five without one means the reading is stuck.
  const POWER_STALE_MS = 5 * 60_000;
  const SYMBOLS: Readonly<Record<string, string>> = { GBP: "£", EUR: "€", USD: "$" };

  type View = "power" | "energy" | "cost";

  const unit = (u: string): string => `<span class="unit">${u}</span>`;

  /** "812 W" below a kilowatt, "1.4 kW" above: two or three digits either way. */
  function power(w: number): string {
    return w < 1000 ? `${Math.round(w)}${unit(" W")}` : `${(w / 1000).toFixed(1)}${unit(" kW")}`;
  }

  function money(amount: number, currency: string | null | undefined): string {
    const symbol = currency == null ? undefined : SYMBOLS[currency];
    if (symbol !== undefined) return `${symbol}${amount.toFixed(2)}`;
    return currency == null ? amount.toFixed(2) : `${amount.toFixed(2)}${unit(` ${currency}`)}`;
  }

  function message(state: HomeAssistantState | null | undefined): string {
    if (state === null) return "Data service offline";
    if (state === undefined || state.status === "starting") return "Loading…";
    if (state.status === "login_needed") return "Home Assistant login needed";
    if (state.status === "entity_missing") return "Sensor missing";
    return "No data";
  }

  /** The reading's age is too great to trust: a failed poll, or a meter that stopped reporting. */
  function stale(state: HomeAssistantState, view: View, now: number): boolean {
    if (state.error !== undefined) return true;
    if (view !== "power" || state.power_at == null) return false;
    return now - Date.parse(state.power_at) > POWER_STALE_MS;
  }

  function value(state: HomeAssistantState, view: View): string | null {
    if (view === "power") return state.power_w == null ? null : power(state.power_w);
    if (view === "energy") return state.energy_kwh == null ? null : `${state.energy_kwh.toFixed(1)}${unit(" kWh")}`;
    return state.cost == null ? null : money(state.cost, state.currency);
  }

  const LABELS: Readonly<Record<View, string>> = { power: "Using now", energy: "Today", cost: "Cost" };

  // state: undefined = not fetched yet, null = sidecar unreachable.
  function render(state: HomeAssistantState | null | undefined, view: View, now: number): string {
    const shown = state == null ? null : value(state, view);
    if (state == null || shown === null) {
      // A pair cell keeps its label so the page still says what's missing.
      return view === "power"
        ? `<div class="cell"><div class="msg">${message(state)}</div></div>`
        : `<div class="cell"><div class="name">${LABELS[view]}</div><div class="value idle">--</div></div>`;
    }
    const cls = stale(state, view, now) ? " stale" : "";
    return `<div class="cell"><div class="name">${LABELS[view]}</div><div class="value${cls}">${shown}</div></div>`;
  }

  function mount(el: HTMLElement, ctx: KioskTileContext): Required<KioskTileHandle> {
    const view: View = ctx.zone === "hero" ? "power" : el.dataset["variant"] === "cost" ? "cost" : "energy";
    const box = document.createElement("div");
    box.className = `energy-tile z-${ctx.zone === "hero" ? "hero" : "pair"}`;
    el.appendChild(box);
    let visible = true;
    let last = "";
    let latest: HomeAssistantState | null | undefined;

    function draw(): void {
      const html = render(latest, view, Date.now());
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
  (window.KioskTiles ??= {})["energy"] = tile;
})();
