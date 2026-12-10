// Wireless Tag tile: temperatures (and humidity) from the tags around the
// house, read from the local data sidecar's /wirelesstag provider
// (balena/data/providers/wirelesstag.py), which holds the cloud token.
//
// Follows the shared tile contract: a classic script that registers
//   KioskTiles.wirelesstag = { mount(el, ctx) }
// with ctx = { config: window.KIOSK_CONFIG, zone: "hero" | "pair" | "cap" }.
//   hero 368x160  up to six tags in two columns
//   pair 134x64   the first tag
//   cap  220x60   the first two tags
// mount returns { setVisible(bool), refresh(), unmount() }.
//
// Which tags and their order is set on the data service with WIRELESSTAG_TAGS.
(function () {
  "use strict";

  const URL = "http://127.0.0.1:8081/wirelesstag";
  const REFRESH_MS = 60_000;
  const STALE_AFTER_MS = 60 * 60_000; // tags report every 10 min by default
  const LIMIT = { hero: 6, pair: 1, cap: 2 };

  const esc = s => String(s).replace(/[&<>"]/g, ch => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[ch]);
  const temp = t => (t == null ? "--" : `${t.toFixed(1)}°`);

  // Only CSS vars from the dashboard plus fixed sizes: no transitions,
  // shadows, blur or gradients (Pi Zero 2).
  const STYLE = `
    .wt { box-sizing: border-box; overflow: hidden; font-family: "DejaVu Sans", sans-serif;
      color: var(--fg, #eef2f5); display: grid; align-content: center; }
    .wt-cell { display: flex; flex-direction: column; justify-content: center; min-width: 0; }
    .wt-name { color: var(--muted, #8a96a3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .wt-row { display: flex; align-items: baseline; gap: 6px; white-space: nowrap; }
    .wt-temp { font-weight: bold; line-height: 1.05; }
    .wt-hum { color: var(--muted, #8a96a3); }
    .wt-stale { opacity: .45; }
    .wt-msg { color: var(--muted, #8a96a3); text-align: center; font-size: 15px; }
    .wt-hero { width: 368px; height: 160px; grid-template-columns: 1fr 1fr; column-gap: 16px; padding: 0 10px; }
    .wt-hero.wt-r1 .wt-temp { font-size: 46px; } .wt-hero.wt-r1 .wt-name { font-size: 16px; } .wt-hero.wt-r1 .wt-hum { font-size: 18px; }
    .wt-hero.wt-r2 .wt-temp { font-size: 34px; } .wt-hero.wt-r2 .wt-name { font-size: 14px; } .wt-hero.wt-r2 .wt-hum { font-size: 15px; }
    .wt-hero.wt-r3 .wt-temp { font-size: 24px; } .wt-hero.wt-r3 .wt-name { font-size: 12px; } .wt-hero.wt-r3 .wt-hum { font-size: 13px; }
    .wt-hero.wt-r2 { row-gap: 8px; } .wt-hero.wt-r3 { row-gap: 3px; }
    .wt-cap { width: 220px; height: 60px; grid-template-columns: 1fr 1fr; column-gap: 10px; }
    .wt-cap .wt-temp { font-size: 24px; } .wt-cap .wt-name { font-size: 12px; } .wt-cap .wt-hum { display: none; }
    .wt-pair { width: 134px; height: 64px; grid-template-columns: 1fr; justify-items: center; text-align: center; }
    .wt-pair .wt-cell { align-items: center; max-width: 134px; }
    .wt-pair .wt-temp { font-size: 28px; } .wt-pair .wt-name { font-size: 12px; } .wt-pair .wt-hum { display: none; }
  `;
  let styled = false;
  function addStyle() {
    if (styled) return;
    const s = document.createElement("style");
    s.textContent = STYLE;
    document.head.appendChild(s);
    styled = true;
  }

  function isStale(tag, now) {
    if (tag.out_of_range || tag.alive === false) return true;
    const t = Date.parse(tag.updated_at || "");
    return Number.isFinite(t) && now - t > STALE_AFTER_MS;
  }

  function cell(tag, now) {
    const hum = tag.humidity == null ? "" : `<span class="wt-hum">${tag.humidity}%</span>`;
    return `<div class="wt-cell${isStale(tag, now) ? " wt-stale" : ""}">` +
      `<div class="wt-name">${esc(tag.name)}</div>` +
      `<div class="wt-row"><span class="wt-temp">${temp(tag.temp_c)}</span>${hum}</div></div>`;
  }

  function render(state, zone) {
    const tags = (state && Array.isArray(state.tags) ? state.tags : []).slice(0, LIMIT[zone] || 1);
    if (!tags.length) {
      let msg = "Loading…";
      if (state === null) msg = "Data service offline";
      else if (state.status === "login_needed") msg = "Wireless Tag sign-in needed";
      else if (state.status === "ok") msg = "No tags";
      return { cls: "", html: `<div class="wt-msg">${msg}</div>` };
    }
    const now = Date.now();
    const rows = Math.ceil(tags.length / 2);
    return { cls: zone === "hero" ? ` wt-r${rows}` : "", html: tags.map(t => cell(t, now)).join("") };
  }

  function mount(el, ctx) {
    addStyle();
    const zone = (ctx && ctx.zone) || "hero";
    const box = document.createElement("div");
    el.appendChild(box);
    let visible = true, timer = null, last = "", latest;

    function draw() {
      const { cls, html } = render(latest, zone);
      const key = cls + html;
      if (key === last) return; // touch the DOM only when something changed
      last = key;
      box.className = `wt wt-${zone}${cls}`;
      box.innerHTML = html;
    }

    async function refresh() {
      try {
        const r = await fetch(URL, { cache: "no-store" });
        latest = r.ok ? await r.json() : null;
      } catch (e) {
        latest = null;
      }
      if (visible) draw();
    }

    refresh();
    timer = setInterval(refresh, REFRESH_MS);
    return {
      setVisible(v) { visible = !!v; if (visible) draw(); },
      refresh,
      unmount() { clearInterval(timer); box.remove(); },
    };
  }

  window.KioskTiles = window.KioskTiles || {};
  window.KioskTiles.wirelesstag = { mount };
})();
