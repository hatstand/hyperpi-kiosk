// Monimoto motorbike tracker tile.
//
// Reads the data sidecar's monimoto provider (balena/data/providers/monimoto.py)
// and renders into whatever box it's given:
//   hero (368x160): name and state, tracker and fob battery, last report
//   pair (134x64):  name, then "Armed", then "82% · 3h"
//   cap  (220x60):  one line, "Bike Armed · 82% · 3h"
//
// Config (window.KIOSK_CONFIG, from KIOSK_* device variables):
//   KIOSK_DATA_URL         sidecar base URL, default http://127.0.0.1:8081
//   KIOSK_MONIMOTO_DEVICE  tracker name to show when the account has several
(function () {
  const POLL_MS = 60_000;
  const CSS = `
    .mm { width: 100%; height: 100%; box-sizing: border-box; overflow: hidden;
          display: flex; flex-direction: column; justify-content: center;
          font-family: "DejaVu Sans", sans-serif; color: var(--fg, #eef2f5); }
    .mm .l1, .mm .l2, .mm .l3 { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .mm .muted { color: var(--muted, #8a96a3); }
    .mm .warn { color: var(--warn, #f2b84b); }
    .mm .ok { color: var(--ok, #5fd38d); }
    .mm.pair .l1 { font-size: 13px; }
    .mm.pair .l2 { font-size: 18px; font-weight: bold; margin-top: 1px; }
    .mm.pair .l3 { font-size: 15px; margin-top: 2px; }
    .mm.cap { flex-direction: row; align-items: center; justify-content: center; font-size: 17px; }
    .mm.hero { align-items: flex-start; padding: 0 8px; }
    .mm.hero .l1 { font-size: 30px; font-weight: bold; width: 100%; }
    .mm.hero .l2 { font-size: 20px; margin-top: 8px; }
    .mm.hero .l3 { font-size: 16px; margin-top: 6px; width: 100%; }
  `;

  function injectCss() {
    if (document.getElementById("mm-tile-css")) return;
    const s = document.createElement("style");
    s.id = "mm-tile-css";
    s.textContent = CSS;
    document.head.appendChild(s);
  }

  const esc = s => String(s ?? "").replace(/[&<>"]/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

  function ago(unixSeconds, now) {
    if (!unixSeconds) return "";
    const m = Math.max(0, Math.round((now - unixSeconds * 1000) / 60_000));
    if (m < 2) return "now";
    if (m < 60) return `${m}m`;
    if (m < 48 * 60) return `${Math.round(m / 60)}h`;
    return `${Math.round(m / 1440)}d`;
  }

  // Monimoto's labels are app wording ("Armed", "Sleeping", ...): show as-is,
  // but flag anything that sounds like trouble.
  function stateClass(state) {
    return /alarm|alert|motion|move|theft|tamper|track/i.test(state || "") ? "warn" : "";
  }

  function pct(v, low) {
    if (v == null) return "";
    return `<span class="${low || v <= 20 ? "warn" : ""}">${Math.round(v)}%</span>`;
  }

  function view(data, zone, wanted, now) {
    if (!data) return { l1: `<span class="muted">Bike</span>`, l2: `<span class="muted">loading…</span>` };
    if (data.status === "login_needed") return { l1: "Bike", l2: `<span class="warn">Monimoto login needed</span>` };
    const devices = data.devices || [];
    const d = devices.find(x => wanted && x.name === wanted) || devices[0];
    if (!d) {
      const why = data.status === "starting" ? "loading…" : data.error || data.status || "no tracker";
      return { l1: "Bike", l2: `<span class="muted">${esc(why)}</span>` };
    }
    const stale = data.status !== "ok" || data.error;
    const name = esc(d.name);
    const state = d.state ? `<span class="${stateClass(d.state)}">${esc(d.state)}</span>` : "";
    const seen = ago(d.last_report_at, now);
    const bat = pct(d.battery_pct, d.battery_low) + (d.charging ? " ⚡" : "");
    const seenHtml = seen ? `<span class="${stale ? "warn" : "muted"}">${seen}${stale ? " ⚠" : ""}</span>` : "";
    if (zone === "hero") {
      const fob = d.fob_battery_pct != null ? ` <span class="muted">· fob</span> ${pct(d.fob_battery_pct)}` : "";
      const msg = d.last_message ? `${esc(d.last_message)} · ` : "";
      return {
        l1: `${name}${state ? ` <span class="muted">·</span> ${state}` : ""}`,
        l2: `<span class="muted">tracker</span> ${bat}${fob}`,
        l3: `<span class="muted">${msg}${seen ? `last report ${seen === "now" ? "just now" : seen + " ago"}` : ""}</span>${stale ? ` <span class="warn">(stale)</span>` : ""}`,
      };
    }
    const parts = [bat, seenHtml].filter(Boolean).join(` <span class="muted">·</span> `);
    if (zone === "cap") return { l1: `${name} ${state} <span class="muted">·</span> ${parts}` };
    // pair: a small name over the state, then battery and age
    return { l1: `<span class="muted">${name}</span>`, l2: state || "&nbsp;", l3: parts };
  }

  function mount(el, ctx) {
    injectCss();
    const config = (ctx && ctx.config) || window.KIOSK_CONFIG || {};
    const zone = (ctx && ctx.zone) || "pair";
    const url = (config.KIOSK_DATA_URL || "http://127.0.0.1:8081").replace(/\/$/, "") + "/monimoto";
    const wanted = config.KIOSK_MONIMOTO_DEVICE;

    el.innerHTML = "";
    const root = document.createElement("div");
    root.className = `mm ${zone}`;
    el.appendChild(root);

    let data = null;
    let visible = true;
    let lastHtml = "";

    function render() {
      if (!visible) return;
      const v = view(data, zone, wanted, Date.now());
      const html = ["l1", "l2", "l3"].filter(k => v[k] != null).map(k => `<div class="${k}">${v[k]}</div>`).join("");
      if (html !== lastHtml) {   // touch the DOM only when something changed
        root.innerHTML = html;
        lastHtml = html;
      }
    }

    async function refresh() {
      try {
        const r = await fetch(url, { cache: "no-store" });
        if (r.status === 404) data = { status: "not configured" };
        else if (r.ok) data = await r.json();
      } catch (e) {
        if (data) data = { ...data, error: "sidecar unreachable" };
      }
      render();
    }

    refresh();
    setInterval(refresh, POLL_MS);   // also keeps "3h" ages moving
    return {
      setVisible(v) {
        visible = v;
        if (v) render();
      },
    };
  }

  window.KioskTiles = window.KioskTiles || {};
  window.KioskTiles.monimoto = { mount };
})();
