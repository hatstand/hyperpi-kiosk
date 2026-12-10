// Taycan tile: battery level, range and charging, as the My Porsche app shows
// them. Reads the local data sidecar's porsche provider (balena/data), which
// polls Porsche's cached overview every 15 minutes or so.
//
// Also dispatches window "kiosk:value" events with
// detail { name: "taycan.battery", value: 0-100, charging } whenever either
// changes, for the Garage page's bezel ring.
//
// Config (window.KIOSK_CONFIG, from balena env vars at startup):
//   KIOSK_DATA_URL     sidecar base URL, default http://127.0.0.1:8081
//   KIOSK_TAYCAN_NAME  label, default the car's name from Porsche, else "Taycan"
(() => {
  const REFRESH_MS = 60_000;            // the sidecar is local; Porsche is polled far less often
  const OLD_AFTER_MS = 6 * 3600_000;    // car hasn't reported for this long: show its age in warn colour
  const LOW_PERCENT = 20;

  // Zones from the design system: hero 368x160, pair cell 134x64, cap 220x60.
  // Pi Zero 2: no transitions, shadows, blur or gradients; DOM writes only on change.
  const CSS = `
    .taycan-tile { box-sizing: border-box; overflow: hidden; color: var(--fg, #eef2f5);
      font-family: "DejaVu Sans", sans-serif; font-variant-numeric: tabular-nums; }
    .taycan-tile .pct { font-weight: bold; line-height: 1; white-space: nowrap; }
    .taycan-tile .unit { font-size: 12px; font-weight: normal; color: var(--muted, #8a96a3); }
    .taycan-tile .low { color: var(--warn, #f2b84b); }
    .taycan-tile .chg { color: var(--ok, #5fd38d); font-weight: bold; }
    .taycan-tile .line { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .taycan-tile .sec { color: #c9d1d9; }
    .taycan-tile .note { color: var(--muted, #8a96a3); font-size: 12px; }
    .taycan-tile .old { color: var(--warn, #f2b84b); }
    .taycan-tile .note.msg { font-size: 14px; }
    .taycan-tile.z-hero { width: 368px; height: 160px; display: flex; flex-direction: column;
      align-items: center; justify-content: center; gap: 4px; text-align: center; }
    .taycan-tile.z-hero .pct { font-size: 64px; }
    .taycan-tile.z-hero .pct .unit { font-size: 28px; }
    .taycan-tile.z-hero .line { font-size: 17px; max-width: 368px; }
    .taycan-tile.z-hero .note { font-size: 12px; }
    /* Pair cell: the shared cell style (label on top, number below). */
    .taycan-tile.z-pair { width: 134px; height: 64px; background: #11161c; border-radius: 12px;
      padding: 8px 10px; display: flex; flex-direction: column; justify-content: space-between; }
    .taycan-tile.z-pair .label { font-size: 12px; color: var(--muted, #8a96a3); }
    .taycan-tile.z-pair .pct { font-size: 20px; }
    .taycan-tile.z-pair .chg { font-size: 14px; margin-left: 3px; letter-spacing: -0.3px; }
    .taycan-tile.z-cap { width: 220px; height: 60px; display: flex; flex-direction: column;
      justify-content: center; gap: 3px; text-align: center; }
    .taycan-tile.z-cap .glance { font-size: 18px; }
  `;

  function injectCss(): void {
    if (document.getElementById("taycan-tile-css")) return;
    const s = document.createElement("style");
    s.id = "taycan-tile-css";
    s.textContent = CSS;
    document.head.appendChild(s);
  }

  const ESCAPES: Record<string, string> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
  const esc = (s: string): string => s.replace(/[&<>"]/g, c => ESCAPES[c] ?? c);
  const hhmm = (iso: string): string =>
    new Date(iso).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });

  function age(iso: string): string {
    const mins = Math.round((Date.now() - Date.parse(iso)) / 60_000);
    if (mins < 2) return "just now";
    if (mins < 60) return `${mins} min ago`;
    if (mins < 48 * 60) return `${Math.round(mins / 60)} h ago`;
    return `${Math.round(mins / 1440)} days ago`;
  }

  const STATUS_TEXT: Record<string, string> = {
    no_car: "No electric car on this Porsche ID",
    login_needed: "Porsche login expired",
  };

  /** A state with a battery reading: what the drawing functions need. */
  type Reading = PorscheState & { battery_percent: number };

  const tile: KioskTile = {
    mount(el, ctx) {
      const { config, zone } = ctx;
      const base = (config["KIOSK_DATA_URL"] ?? "http://127.0.0.1:8081").replace(/\/$/, "");
      const url = `${base}/porsche`;

      injectCss();
      el.classList.add("taycan-tile", "z-" + zone);

      let car: PorscheState | null = null;   // the sidecar's last state
      let unreachable = false;
      let visible = true;
      let shown: string | null = null;       // last HTML written, so unchanged renders skip the DOM
      let announced = "";                    // last kiosk:value sent

      async function refresh(): Promise<void> {
        try {
          const r = await fetch(url, { cache: "no-store" });
          if (!r.ok) throw new Error(`sidecar ${r.status}`);
          car = (await r.json()) as PorscheState;
          unreachable = false;
        } catch (e: unknown) {
          console.warn("taycan refresh failed", e);
          unreachable = true;     // keep the last reading
        }
        announce();
        render();
      }

      function reading(): Reading | null {
        return car && car.status === "ok" && typeof car.battery_percent === "number"
          ? { ...car, battery_percent: car.battery_percent } : null;
      }

      function announce(): void {
        const r = reading();
        if (!r) return;
        const detail: KioskValueDetail = { name: "taycan.battery", value: r.battery_percent, charging: !!r.charging };
        const key = JSON.stringify(detail);
        if (key === announced) return;
        announced = key;
        window.dispatchEvent(new CustomEvent("kiosk:value", { detail }));
      }

      // The number stays --fg; amber only when low (warnings only). Charging is text in --ok.
      const pctClass = (r: Reading): string => r.battery_percent <= LOW_PERCENT ? "low" : "";

      // "Charging 11 kW until 06:30", "Charged to 80%", or "" when unplugged.
      function chargingText(r: Reading, short: boolean): string {
        if (r.charging) {
          const kw = r.charging_kw ? ` ${Math.round(r.charging_kw)} kW` : "";
          const until = !short && r.charge_finish_at ? ` until ${hhmm(r.charge_finish_at)}` : "";
          return `<span class="chg">${short ? "charging" : "Charging"}${kw}${until}</span>`;
        }
        if (r.charging_status === "CHARGING_COMPLETED") {
          return short ? "Charged" : `Charged to ${r.charge_target_percent ?? r.battery_percent}%`;
        }
        return "";
      }

      function updatedNote(r: Reading): string {
        if (unreachable) return `<span class="old">data service down</span>`;
        if (!r.updated_at) return "";
        const old = Date.now() - Date.parse(r.updated_at) > OLD_AFTER_MS;
        return `<span class="${old ? "old" : ""}">updated ${age(r.updated_at)}</span>`;
      }

      function problem(): string {
        if (!car) return unreachable ? "Taycan data unavailable" : "loading…";
        if (car.status === "starting") return "loading…";
        return STATUS_TEXT[car.status] ?? car.message ?? "Taycan data unavailable";
      }

      function html(): string {
        const r = reading();
        if (!r) return `<div class="note msg">${esc(problem())}</div>`;
        const pct = r.battery_percent;
        const range = typeof r.range_km === "number" ? `${r.range_km} km` : "";
        const name = esc(config["KIOSK_TAYCAN_NAME"] ?? r.name ?? "Taycan");
        if (zone === "pair") {
          // Home page cell: "Taycan · 312 km" over "78% charging".
          const label = [name, range].filter(Boolean).join(" · ");
          const chg = r.charging ? `<span class="chg">charging</span>` : "";
          return `<div class="label line">${label}</div>
            <div class="line"><span class="pct ${pctClass(r)}">${pct}<span class="unit">%</span></span>${chg}</div>`;
        }
        if (zone === "cap") {
          const extra = chargingText(r, true) || range;
          return `<div class="line glance"><b class="${pctClass(r)}">${pct}%</b>${extra ? ` <span class="sec">· ${extra}</span>` : ""}</div>
            <div class="note line">${name} · ${updatedNote(r)}</div>`;
        }
        // Garage hero: the bezel ring (driven by kiosk:value) draws the level, so no bar here.
        const chg = chargingText(r, false);
        return `<div class="pct ${pctClass(r)}">${pct}<span class="unit">%</span></div>
          <div class="line sec">${[name, range].filter(Boolean).join(" · ")}</div>
          ${chg ? `<div class="line">${chg}</div>` : ""}
          <div class="note line">${updatedNote(r)}</div>`;
      }

      function render(): void {
        if (!visible) return;
        const h = html();
        if (h === shown) return;
        shown = h;
        el.innerHTML = h;
      }

      render();
      void refresh();
      const timer = setInterval(() => void refresh(), REFRESH_MS);
      return {
        setVisible(v) { visible = v; render(); },
        refresh() { void refresh(); },
        unmount() { clearInterval(timer); el.innerHTML = ""; shown = null; },
      };
    },
  };

  (window.KioskTiles ??= {})["taycan"] = tile;
})();
