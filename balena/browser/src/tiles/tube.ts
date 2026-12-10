// Tube status tile: line status for a few nearby lines, plus (optionally) the
// next departures from one station. Self-contained: no globals besides
// window.KioskTiles.tube, and all styles are scoped under .tube-tile.
//
// Config (from window.KIOSK_CONFIG, written from balena env vars at startup):
//   KIOSK_TUBE_LINES  comma-separated TfL line ids, e.g. "victoria,mildmay,windrush"
//   KIOSK_TUBE_STOP   optional StopPoint id for departures, e.g. "940GZZLUHAI"
//   KIOSK_TFL_APP_KEY optional TfL API key (anonymous access works, with lower limits)
(() => {
  const API = "https://api.tfl.gov.uk";
  const STATUS_EVERY_MS = 2 * 60_000;
  const DEPARTURES_EVERY_MS = 30_000;
  const STALE_AFTER_MS = 5 * 60_000;
  const DEFAULT_LINES = "victoria,mildmay,windrush";   // Highbury & Islington
  const MAX_DEPARTURE_ROWS = 2;
  const TIMES_PER_ROW = 3;

  // TfL brand colours. Unknown lines fall back to grey.
  const COLOURS: Readonly<Record<string, string>> = {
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
  type Level = 0 | 1 | 2 | 3;
  function level(sev: number): Level {
    if (GOOD.has(sev)) return 0;
    if (CLOSED.has(sev)) return 1;
    if (SEVERE.has(sev)) return 3;
    return 2;                                   // minor delays, part closures, reduced service...
  }
  const LEVEL_CLASS = ["good", "closed", "minor", "severe"] as const;

  interface LineState { id: string; name: string; level: Level; text: string }
  interface DepartureRow { line: string; label: string; mins: number[] }

  // Follows the kiosk design system (dashboard canvas): zones hero 368x160, pair 134x64,
  // cap 220x60; line colour as a 4x14 bar; status 14px bold in --ok / --warn.
  // Pi Zero 2: no transitions, shadows, blur or gradients; DOM writes only on change.
  const CSS = `
    .tube-tile { box-sizing: border-box; overflow: hidden; color: var(--fg, #eef2f5);
      font-family: "DejaVu Sans", sans-serif; font-variant-numeric: tabular-nums; }
    .tube-tile .row { display: flex; align-items: center; gap: 8px; height: 26px; }
    .tube-tile .bar { width: 4px; height: 14px; flex: none; }
    .tube-tile .name { font-size: 16px; font-weight: bold; flex: 1; min-width: 0;
      white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .tube-tile .st { font-size: 14px; font-weight: bold; white-space: nowrap; }
    .tube-tile .good { color: var(--ok, #5fd38d); }
    .tube-tile .closed { color: var(--muted, #8a96a3); }
    .tube-tile .minor, .tube-tile .severe { color: var(--warn, #f2b84b); }
    .tube-tile .dep .name { font-weight: normal; color: #c9d1d9; }
    .tube-tile .times { font-size: 18px; font-weight: bold; white-space: nowrap; }
    .tube-tile .times small { font-size: 12px; font-weight: normal; color: var(--muted, #8a96a3); }
    .tube-tile .sep { border-top: 1px solid #222a33; margin: 3px 0; }
    .tube-tile .note { font-size: 12px; color: var(--muted, #8a96a3); }
    .tube-tile .stale { color: var(--warn, #f2b84b); }
    .tube-tile .lbl { display: flex; align-items: center; gap: 6px; font-size: 12px;
      color: var(--muted, #8a96a3); white-space: nowrap; overflow: hidden; }
    .tube-tile .val { font-size: 14px; font-weight: bold; margin-top: 6px;
      white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .tube-tile.z-hero { width: 368px; height: 160px; }
    .tube-tile.z-pair { width: 134px; height: 64px; padding: 8px 10px; background: #11161c;
      border-radius: 12px; }
    .tube-tile.z-cap { width: 220px; height: 60px; display: flex; flex-direction: column;
      justify-content: center; align-items: center; }
    .tube-tile.z-cap .val { margin-top: 4px; }
  `;

  function injectCss(): void {
    if (document.getElementById("tube-tile-css")) return;
    const s = document.createElement("style");
    s.id = "tube-tile-css";
    s.textContent = CSS;
    document.head.appendChild(s);
  }

  const ESCAPES: Readonly<Record<string, string>> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
  const esc = (s: string): string => s.replace(/[&<>"]/g, c => ESCAPES[c] ?? c);
  const hhmm = (t: number): string => new Date(t).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  const colour = (id: string): string => COLOURS[id] ?? "#8a96a3";
  const bar = (id: string): string => `<span class="bar" style="background:${colour(id)}"></span>`;
  const minsText = (ms: number[]): string => ms.map(m => m <= 0 ? "due" : m).join(", ");

  // ctx: { config, zone } where zone is "hero" | "pair" | "cap" (default hero).
  function mount(el: HTMLElement, ctx: KioskTileContext): KioskTileHandle {
    const { config, zone } = ctx;
    const lines = (config["KIOSK_TUBE_LINES"] || DEFAULT_LINES)
      .split(",").map(s => s.trim().toLowerCase()).filter(Boolean);
    const stop = (config["KIOSK_TUBE_STOP"] ?? "").trim();
    const key = (config["KIOSK_TFL_APP_KEY"] ?? "").trim();

    injectCss();
    el.classList.add("tube-tile", "z-" + zone);

    let statuses: LineState[] | null = null;
    let departures: DepartureRow[] | null = null;
    let lastOk = 0;
    let error = "";
    let visible = true;
    let shown: string | null = null;         // last HTML written, so unchanged renders skip the DOM

    async function getJson<T>(path: string): Promise<T> {
      const url = API + path + (key ? (path.includes("?") ? "&" : "?") + "app_key=" + encodeURIComponent(key) : "");
      const r = await fetch(url, { cache: "no-store" });
      if (!r.ok) throw new Error(`TfL ${r.status}`);
      return (await r.json()) as T;
    }

    async function refreshStatus(): Promise<void> {
      try {
        const data = await getJson<TflLine[]>(`/Line/${lines.map(encodeURIComponent).join(",")}/Status`);
        const byId = new Map(data.map(l => [l.id, l]));
        statuses = lines.flatMap((id): LineState[] => {
          const l = byId.get(id);
          if (!l) return [];
          // A line can report several statuses (e.g. part closure + minor delays): show the worst.
          const worst = (l.lineStatuses ?? []).reduce<TflLineStatus | null>((w, s) =>
            !w || level(s.statusSeverity) > level(w.statusSeverity) ? s : w, null);
          return [{
            id, name: l.name,
            level: worst ? level(worst.statusSeverity) : 0,
            text: !worst || GOOD.has(worst.statusSeverity) ? "Good service" : worst.statusSeverityDescription,
          }];
        });
        lastOk = Date.now();
        error = "";
      } catch (e) {
        console.warn("tube status failed", e);
        error = e instanceof Error ? e.message : String(e);
      }
      render();
    }

    async function refreshDepartures(): Promise<void> {
      if (!stop || zone !== "hero") return;
      try {
        const data = await getJson<TflArrival[]>(`/StopPoint/${encodeURIComponent(stop)}/Arrivals`);
        // Group by line + direction ("Southbound - Platform 3" -> "Southbound").
        const groups = new Map<string, { line: string; label: string; secs: number[] }>();
        for (const a of data) {
          if (!lines.includes(a.lineId)) continue;
          const dir = (a.platformName ?? "").split(" - ")[0]?.trim() ?? "";
          const label = /bound$/i.test(dir) ? dir
            : (a.destinationName || a.towards || dir || "").replace(/ (Underground|Rail|DLR) Station$/, "");
          const k = a.lineId + "|" + label;
          let g = groups.get(k);
          if (!g) { g = { line: a.lineId, label, secs: [] }; groups.set(k, g); }
          g.secs.push(a.timeToStation);
        }
        departures = [...groups.values()]
          .map(g => ({ line: g.line, label: g.label,
            mins: g.secs.sort((x, y) => x - y).slice(0, TIMES_PER_ROW).map(s => Math.floor(s / 60)) }))
          .sort((x, y) => lines.indexOf(x.line) - lines.indexOf(y.line) || (x.mins[0] ?? 0) - (y.mins[0] ?? 0));
      } catch (e) {
        console.warn("tube departures failed", e);   // keep the previous list
      }
      render();
    }

    // Worst line, or null when everything is running normally (or closed for the night).
    function worstLine(): LineState | null {
      return (statuses ?? []).reduce<LineState | null>((w, s) => s.level >= 2 && (!w || s.level > w.level) ? s : w, null);
    }

    // Cell form (pair) and glance form (cap): label row (bar + line name, 12px muted)
    // over one status. Shows the worst disrupted line, else the first configured line.
    function summary(): string {
      if (!statuses || !statuses.length) {
        return `<div class="lbl">Tube</div><div class="val closed">${error ? "TfL unavailable" : "loading…"}</div>`;
      }
      const w = worstLine();
      const nBad = statuses.filter(s => s.level >= 2).length;
      const s = w ?? statuses[0] ?? null;
      if (!s) return "";
      const allClosed = statuses.every(x => x.level === 1);
      const text = w ? w.text : allClosed ? "Service closed" : "Good service";
      const cls = w ? LEVEL_CLASS[w.level] : allClosed ? "closed" : "good";
      const more = nBad > 1 ? ` +${nBad - 1}` : "";
      return `<div class="lbl">${bar(s.id)}<span>${esc(s.name)}${more}</span></div>
        <div class="val ${cls}">${esc(text)}</div>`;
    }

    function staleNote(): string {
      return lastOk && Date.now() - lastOk > STALE_AFTER_MS
        ? `<div class="note stale">stale since ${hhmm(lastOk)}</div>` : "";
    }

    function html(): string {
      if (zone === "pair") return summary();
      if (zone === "cap") return summary();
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

    function render(): void {
      if (!visible) return;
      const h = html();
      if (h === shown) return;
      shown = h;
      el.innerHTML = h;
    }

    render();
    void refreshStatus();
    void refreshDepartures();
    const timers = [
      setInterval(() => void refreshStatus(), STATUS_EVERY_MS),
      setInterval(() => void refreshDepartures(), DEPARTURES_EVERY_MS),
      setInterval(render, 30_000),      // ages the stale note; no-op when nothing changed
    ];
    return {
      setVisible(v) { visible = !!v; render(); },
      unmount() { timers.forEach(clearInterval); el.innerHTML = ""; shown = null; },
    };
  }

  const tile: KioskTile = { mount };
  (window.KioskTiles ??= {})["tube"] = tile;
})();
