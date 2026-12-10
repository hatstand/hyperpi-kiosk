// Tube status tile: line status for a few nearby lines, plus (optionally) the
// next departures from one station. Self-contained: no globals besides
// window.KioskTiles.tube, and all styles are scoped under .tube-tile.
//
// Config (from window.KIOSK_CONFIG, written from balena env vars at startup):
//   KIOSK_TUBE_LINES  comma-separated TfL line ids, e.g. "victoria,mildmay,windrush"
//   KIOSK_TUBE_STOP   optional StopPoint id for departures, e.g. "940GZZLUHAI"
//   KIOSK_TFL_APP_KEY optional TfL API key (anonymous access works, with lower limits)
(function () {
  "use strict";

  const API = "https://api.tfl.gov.uk";
  const STATUS_EVERY_MS = 2 * 60_000;
  const DEPARTURES_EVERY_MS = 30_000;
  const STALE_AFTER_MS = 5 * 60_000;
  const DEFAULT_LINES = "victoria,mildmay,windrush";   // Highbury & Islington
  const MAX_DEPARTURE_ROWS = 2;
  const TIMES_PER_ROW = 3;

  // TfL brand colours. Unknown lines fall back to grey.
  const COLOURS = {
    bakerloo: "#b36305", central: "#e32017", circle: "#ffd300", district: "#00782a",
    "hammersmith-city": "#f3a9bb", jubilee: "#a0a5a9", metropolitan: "#9b0056",
    northern: "#000000", piccadilly: "#003688", victoria: "#0098d4",
    "waterloo-city": "#95cdba", elizabeth: "#6950a1", dlr: "#00a4a7",
    liberty: "#676767", lioness: "#f1b41c", mildmay: "#437ec1",
    suffragette: "#39b97a", weaver: "#893b67", windrush: "#dc241f",
  };

  // TfL statusSeverity codes -> how alarming they are.
  const GOOD = new Set([10, 18, 19]);            // Good Service, No Issues, Information
  const SEVERE = new Set([1, 2, 4, 6, 16]);      // Closed, Suspended, Planned Closure, Severe Delays, Not Running
  const CLOSED = new Set([20]);                  // Service Closed (e.g. overnight)
  function level(sev) {
    if (GOOD.has(sev)) return 0;
    if (CLOSED.has(sev)) return 1;
    if (SEVERE.has(sev)) return 3;
    return 2;                                   // minor delays, part closures, reduced service...
  }
  const LEVEL_CLASS = ["good", "closed", "minor", "severe"];

  // Zones from the dashboard layout: hero 368x160, pair 134x64, cap 220x60.
  // Pi Zero 2: no transitions, shadows, blur or gradients; DOM writes only on change.
  const CSS = `
    .tube-tile { box-sizing: border-box; overflow: hidden; color: var(--fg, #eef2f5);
      font-family: "DejaVu Sans", sans-serif; }
    .tube-tile .row { display: flex; align-items: center; gap: 8px; height: 26px; }
    .tube-tile .bar { width: 8px; height: 20px; border-radius: 2px; flex: none;
      outline: 1px solid #3a434d; }
    .tube-tile .name { font-size: 18px; font-weight: bold; flex: 1; min-width: 0;
      white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .tube-tile .st { font-size: 15px; white-space: nowrap; }
    .tube-tile .good { color: var(--ok, #5fd38d); }
    .tube-tile .closed { color: var(--muted, #8a96a3); }
    .tube-tile .minor { color: var(--warn, #f2b84b); }
    .tube-tile .severe { color: var(--warn, #f2b84b); font-weight: bold; }
    .tube-tile .dep .name { font-size: 16px; font-weight: normal; }
    .tube-tile .times { font-size: 17px; font-weight: bold; white-space: nowrap; }
    .tube-tile .times small { font-size: 12px; font-weight: normal; color: var(--muted, #8a96a3); }
    .tube-tile .sep { border-top: 1px solid #222a33; margin: 3px 0; }
    .tube-tile .note { font-size: 13px; color: var(--muted, #8a96a3); }
    .tube-tile .stale { color: var(--warn, #f2b84b); }
    .tube-tile .chips { display: flex; gap: 4px; height: 22px; align-items: center; }
    .tube-tile .chips .bar { width: 14px; height: 14px; }
    .tube-tile .chips .bar.bad { height: 22px; }
    .tube-tile .sum { font-size: 15px; line-height: 19px; }
    .tube-tile.z-hero { width: 368px; height: 160px; }
    .tube-tile.z-pair { width: 134px; height: 64px; }
    .tube-tile.z-cap { width: 220px; height: 60px; }
    .tube-tile.z-cap .chips { height: 18px; }
    .tube-tile.z-cap .sum, .tube-tile.z-pair .sum { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  `;

  function injectCss() {
    if (document.getElementById("tube-tile-css")) return;
    const s = document.createElement("style");
    s.id = "tube-tile-css";
    s.textContent = CSS;
    document.head.appendChild(s);
  }

  const esc = s => String(s).replace(/[&<>"]/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  const hhmm = t => new Date(t).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  const colour = id => COLOURS[id] || "#8a96a3";
  const bar = (id, extra) => `<span class="bar${extra ? " " + extra : ""}" style="background:${colour(id)}"></span>`;
  const minsText = ms => ms.map(m => m <= 0 ? "due" : m).join(", ");

  // ctx: { config, zone } where zone is "hero" | "pair" | "cap" (default hero).
  function mount(el, ctx) {
    ctx = ctx || {};
    const config = ctx.config || window.KIOSK_CONFIG || {};
    const zone = ["hero", "pair", "cap"].includes(ctx.zone) ? ctx.zone : "hero";
    const lines = (config.KIOSK_TUBE_LINES || DEFAULT_LINES)
      .split(",").map(s => s.trim().toLowerCase()).filter(Boolean);
    const stop = (config.KIOSK_TUBE_STOP || "").trim();
    const key = (config.KIOSK_TFL_APP_KEY || "").trim();

    injectCss();
    el.classList.add("tube-tile", "z-" + zone);

    let statuses = null;      // [{id, name, level, text}]
    let departures = null;    // [{line, label, mins: [n]}]
    let lastOk = 0;
    let error = "";
    let visible = true;
    let shown = null;         // last HTML written, so unchanged renders skip the DOM

    async function getJson(path) {
      const url = API + path + (key ? (path.includes("?") ? "&" : "?") + "app_key=" + encodeURIComponent(key) : "");
      const r = await fetch(url, { cache: "no-store" });
      if (!r.ok) throw new Error(`TfL ${r.status}`);
      return r.json();
    }

    async function refreshStatus() {
      try {
        const data = await getJson(`/Line/${lines.map(encodeURIComponent).join(",")}/Status`);
        const byId = new Map(data.map(l => [l.id, l]));
        statuses = lines.filter(id => byId.has(id)).map(id => {
          const l = byId.get(id);
          // A line can report several statuses (e.g. part closure + minor delays): show the worst.
          const worst = (l.lineStatuses || []).reduce((w, s) =>
            !w || level(s.statusSeverity) > level(w.statusSeverity) ? s : w, null);
          return {
            id, name: l.name,
            level: worst ? level(worst.statusSeverity) : 0,
            text: worst ? worst.statusSeverityDescription : "Good Service",
          };
        });
        lastOk = Date.now();
        error = "";
      } catch (e) {
        console.warn("tube status failed", e);
        error = String(e.message || e);
      }
      render();
    }

    async function refreshDepartures() {
      if (!stop || zone === "pair") return;
      try {
        const data = await getJson(`/StopPoint/${encodeURIComponent(stop)}/Arrivals`);
        // Group by line + direction ("Southbound - Platform 3" -> "Southbound").
        const groups = new Map();
        for (const a of data) {
          if (!lines.includes(a.lineId)) continue;
          const dir = (a.platformName || "").split(" - ")[0].trim();
          const label = /bound$/i.test(dir) ? dir
            : (a.destinationName || a.towards || dir || "").replace(/ (Underground|Rail|DLR) Station$/, "");
          const k = a.lineId + "|" + label;
          if (!groups.has(k)) groups.set(k, { line: a.lineId, label, secs: [] });
          groups.get(k).secs.push(a.timeToStation);
        }
        departures = [...groups.values()]
          .map(g => ({ line: g.line, label: g.label,
            mins: g.secs.sort((x, y) => x - y).slice(0, TIMES_PER_ROW).map(s => Math.floor(s / 60)) }))
          .sort((x, y) => lines.indexOf(x.line) - lines.indexOf(y.line) || x.mins[0] - y.mins[0]);
      } catch (e) {
        console.warn("tube departures failed", e);   // keep the previous list
      }
      render();
    }

    // Worst line, or null when everything is running normally (or closed for the night).
    function worstLine() {
      return (statuses || []).reduce((w, s) => s.level >= 2 && (!w || s.level > w.level) ? s : w, null);
    }

    function summary() {
      if (!statuses) return `<div class="sum note">${error ? "TfL unavailable" : "loading…"}</div>`;
      const w = worstLine();
      const nBad = statuses.filter(s => s.level >= 2).length;
      const chips = `<div class="chips">${statuses.map(s => bar(s.id, s.level >= 2 ? "bad" : "")).join("")}</div>`;
      const allClosed = statuses.length && statuses.every(s => s.level === 1);
      if (!w) {
        const ok = allClosed ? `<span class="closed">Service closed</span>` : `<span class="good">Good service</span>`;
        return chips + `<div class="sum">${ok}</div>`;
      }
      const cls = LEVEL_CLASS[w.level];
      // pair is narrow: line name and status on separate lines; the tall chips show how many lines are affected.
      if (zone === "pair") return chips + `<div class="sum ${cls}">${esc(w.name)}</div><div class="sum ${cls}">${esc(w.text)}</div>`;
      return chips + `<div class="sum ${cls}">${esc(w.name)}: ${esc(w.text)}${nBad > 1 ? ` +${nBad - 1}` : ""}</div>`;
    }

    function staleNote() {
      return lastOk && Date.now() - lastOk > STALE_AFTER_MS
        ? `<div class="note stale">stale since ${hhmm(lastOk)}</div>` : "";
    }

    function html() {
      if (zone === "pair") return summary();
      if (zone === "cap") {
        const d = departures && departures[0];
        const next = d ? `<div class="sum"><span class="closed">${esc(d.label)}</span> ${minsText(d.mins.slice(0, 2))} min</div>` : staleNote();
        return summary() + next;
      }
      // hero: 160px tall = 6 rows of 26px. Status rows first, departures fill the rest.
      if (!statuses) return `<div class="note">${error ? "TfL unavailable: " + esc(error) : "loading…"}</div>`;
      const rows = statuses.slice(0, 6).map(s => `<div class="row">${bar(s.id)}
          <span class="name">${esc(s.name)}</span>
          <span class="st ${LEVEL_CLASS[s.level]}">${esc(s.text)}</span></div>`);
      const room = 6 - rows.length - (staleNote() ? 1 : 0);
      const deps = (departures || []).slice(0, Math.min(MAX_DEPARTURE_ROWS, Math.max(0, room)));
      const depRows = deps.map(d => `<div class="row dep">${bar(d.line)}
          <span class="name">${esc(d.label)}</span>
          <span class="times">${minsText(d.mins)}<small> min</small></span></div>`);
      return rows.join("") + (depRows.length ? `<div class="sep"></div>` + depRows.join("") : "") + staleNote();
    }

    function render() {
      if (!visible) return;
      const h = html();
      if (h === shown) return;
      shown = h;
      el.innerHTML = h;
    }

    render();
    refreshStatus();
    refreshDepartures();
    const timers = [
      setInterval(refreshStatus, STATUS_EVERY_MS),
      setInterval(refreshDepartures, DEPARTURES_EVERY_MS),
      setInterval(render, 30_000),      // ages the stale note; no-op when nothing changed
    ];
    return {
      setVisible(v) { visible = !!v; render(); },
      unmount() { timers.forEach(clearInterval); el.innerHTML = ""; shown = null; },
    };
  }

  (window.KioskTiles = window.KioskTiles || {}).tube = { mount };
})();
