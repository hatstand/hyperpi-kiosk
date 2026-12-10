// Taycan tile: battery level, range and charging, as the My Porsche app shows
// them. Reads the local data sidecar's porsche provider (balena/data), which
// polls Porsche's cached overview every 15 minutes or so.
//
// Also dispatches window "kiosk:value" events with
// detail { name: "taycan.battery", value: 0-100, charging: bool } whenever
// either changes, for the bezel battery arc.
//
// Config (window.KIOSK_CONFIG, from balena env vars at startup):
//   KIOSK_DATA_URL  sidecar base URL, default http://127.0.0.1:8081
//   KIOSK_TAYCAN_NAME  label, default the car's name from Porsche, else "Taycan"
(function () {
  "use strict";

  const REFRESH_MS = 60_000;            // the sidecar is local; Porsche is polled far less often
  const OLD_AFTER_MS = 6 * 3600_000;    // car hasn't reported for this long: show its age in warn colour
  const LOW_PERCENT = 20;

  // Zones from the dashboard layout: hero 368x160, pair 134x64, cap 220x60.
  // Pi Zero 2: no transitions, shadows, blur or gradients; DOM writes only on change.
  const CSS = `
    .taycan-tile { box-sizing: border-box; overflow: hidden; color: var(--fg, #eef2f5);
      font-family: "DejaVu Sans", sans-serif; }
    .taycan-tile .pct { font-weight: bold; line-height: 1; white-space: nowrap; }
    .taycan-tile .pct small { font-size: 0.5em; font-weight: normal; color: var(--muted, #8a96a3); }
    .taycan-tile .low { color: var(--warn, #f2b84b); }
    .taycan-tile .chg { color: var(--ok, #5fd38d); }
    .taycan-tile .line { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .taycan-tile .note { color: var(--muted, #8a96a3); }
    .taycan-tile .msg { font-size: 14px; }
    .taycan-tile .old { color: var(--warn, #f2b84b); }
    .taycan-tile .bar { height: 10px; border-radius: 5px; background: #222a33; overflow: hidden; }
    .taycan-tile .bar span { display: block; height: 100%; background: var(--fg, #eef2f5); }
    .taycan-tile .bar span.chg { background: var(--ok, #5fd38d); }
    .taycan-tile .bar span.low { background: var(--warn, #f2b84b); }
    .taycan-tile.z-hero { width: 368px; height: 160px; display: flex; flex-direction: column; justify-content: center; gap: 8px; }
    .taycan-tile.z-hero .top { display: flex; align-items: baseline; gap: 14px; }
    .taycan-tile.z-hero .pct { font-size: 64px; }
    .taycan-tile.z-hero .name { font-size: 18px; color: var(--muted, #8a96a3); }
    .taycan-tile.z-hero .line { font-size: 18px; }
    .taycan-tile.z-hero .note { font-size: 13px; }
    .taycan-tile.z-pair { width: 134px; height: 64px; display: flex; flex-direction: column; justify-content: center; gap: 3px; }
    .taycan-tile.z-pair .pct { font-size: 32px; }
    .taycan-tile.z-pair .line { font-size: 14px; }
    .taycan-tile.z-cap { width: 220px; height: 60px; display: flex; flex-direction: column; justify-content: center; gap: 3px; text-align: center; }
    .taycan-tile.z-cap .line { font-size: 18px; }
    .taycan-tile.z-cap .line b { font-size: 22px; }
    .taycan-tile.z-cap .note { font-size: 13px; }
  `;

  function injectCss() {
    if (document.getElementById("taycan-tile-css")) return;
    const s = document.createElement("style");
    s.id = "taycan-tile-css";
    s.textContent = CSS;
    document.head.appendChild(s);
  }

  const esc = s => String(s).replace(/[&<>"]/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  const hhmm = t => new Date(t).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });

  function age(iso) {
    const mins = Math.round((Date.now() - Date.parse(iso)) / 60_000);
    if (mins < 2) return "just now";
    if (mins < 60) return `${mins} min ago`;
    if (mins < 48 * 60) return `${Math.round(mins / 60)} h ago`;
    return `${Math.round(mins / 1440)} days ago`;
  }

  const STATUS_TEXT = {
    no_car: "No electric car on this Porsche ID",
    login_needed: "Porsche login expired",
  };

  // ctx: { config, zone } where zone is "hero" | "pair" | "cap" (default hero).
  function mount(el, ctx) {
    ctx = ctx || {};
    const config = ctx.config || window.KIOSK_CONFIG || {};
    const zone = ["hero", "pair", "cap"].includes(ctx.zone) ? ctx.zone : "hero";
    const url = (config.KIOSK_DATA_URL || "http://127.0.0.1:8081").replace(/\/$/, "") + "/porsche";

    injectCss();
    el.classList.add("taycan-tile", "z-" + zone);

    let car = null;           // the sidecar's last state
    let unreachable = false;
    let visible = true;
    let shown = null;         // last HTML written, so unchanged renders skip the DOM
    let announced = "";       // last kiosk:value sent

    async function refresh() {
      try {
        const r = await fetch(url, { cache: "no-store" });
        if (!r.ok) throw new Error(`sidecar ${r.status}`);
        car = await r.json();
        unreachable = false;
      } catch (e) {
        console.warn("taycan refresh failed", e);
        unreachable = true;     // keep the last reading
      }
      announce();
      render();
    }

    function hasReading() {
      return car && typeof car.battery_percent === "number" && car.status === "ok";
    }

    function announce() {
      if (!hasReading()) return;
      const detail = { name: "taycan.battery", value: car.battery_percent, charging: !!car.charging };
      const key = JSON.stringify(detail);
      if (key === announced) return;
      announced = key;
      window.dispatchEvent(new CustomEvent("kiosk:value", { detail }));
    }

    function pctClass() {
      return car.charging ? "chg" : car.battery_percent <= LOW_PERCENT ? "low" : "";
    }

    // "Charging 11 kW until 06:30", "Charged", or "" when unplugged.
    function chargingText(short) {
      const st = car.charging_status || "";
      if (car.charging) {
        const kw = car.charging_kw ? ` ${Math.round(car.charging_kw)} kW` : "";
        const until = !short && car.charge_finish_at ? ` until ${hhmm(car.charge_finish_at)}` : "";
        return `<span class="chg">${short ? "⚡" : "Charging"}${kw}${until}</span>`;
      }
      if (st === "CHARGING_COMPLETED") return short ? "Charged" : `Charged to ${car.charge_target_percent || car.battery_percent}%`;
      return "";
    }

    function updatedNote() {
      if (unreachable) return `<span class="old">data service down</span>`;
      if (!car.updated_at) return "";
      const old = Date.now() - Date.parse(car.updated_at) > OLD_AFTER_MS;
      return `<span class="${old ? "old" : ""}">updated ${age(car.updated_at)}</span>`;
    }

    function problem() {
      if (!car) return unreachable ? "Taycan data unavailable" : "loading…";
      if (car.status === "starting") return "loading…";
      return STATUS_TEXT[car.status] || car.message || "Taycan data unavailable";
    }

    function html() {
      if (!hasReading()) {
        const p = esc(problem());
        return `<div class="note msg">${p}</div>`;
      }
      const pct = car.battery_percent;
      const range = typeof car.range_km === "number" ? `${car.range_km} km` : "";
      const name = esc(config.KIOSK_TAYCAN_NAME || car.name || "Taycan");
      if (zone === "pair") {
        return `<div class="pct ${pctClass()}">${pct}<small>%</small></div>
          <div class="line">${chargingText(true) || range || name}</div>`;
      }
      if (zone === "cap") {
        const extra = chargingText(true) || range;
        return `<div class="line"><b class="${pctClass()}">${pct}%</b>${extra ? " · " + extra : ""}</div>
          <div class="note line">${name} · ${updatedNote()}</div>`;
      }
      const details = [range, chargingText(false)].filter(Boolean).join(" · ");
      return `<div class="top"><span class="pct ${pctClass()}">${pct}<small>%</small></span><span class="name line">${name}</span></div>
        <div class="bar"><span class="${pctClass()}" style="width:${Math.max(0, Math.min(100, pct))}%"></span></div>
        <div class="line">${details || "&nbsp;"}</div>
        <div class="note line">${updatedNote()}</div>`;
    }

    function render() {
      if (!visible) return;
      const h = html();
      if (h === shown) return;
      shown = h;
      el.innerHTML = h;
    }

    render();
    refresh();
    const timers = [
      setInterval(refresh, REFRESH_MS),
    ];
    return {
      setVisible(v) { visible = !!v; render(); },
      unmount() { timers.forEach(clearInterval); el.innerHTML = ""; shown = null; },
    };
  }

  (window.KioskTiles = window.KioskTiles || {}).taycan = { mount };
})();
