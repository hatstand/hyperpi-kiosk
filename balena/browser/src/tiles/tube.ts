// Tube status tile: line status for a few nearby lines, plus (optionally) the
// next departures from one station. Self-contained: no globals besides
// window.KioskTiles.tube, and its styles (www/tiles/tube.css) are scoped under .tube-tile.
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

  // Styles: www/tiles/tube.css (link it from any page that mounts the tile).

  const ESCAPES: Readonly<Record<string, string>> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
  const esc = (s: string): string => s.replace(/[&<>"]/g, c => ESCAPES[c] ?? c);
  const hhmm = (t: number): string => new Date(t).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  // Line ids come from config, so keep only safe class characters; tube.css colours known ids.
  const bar = (id: string): string => `<span class="bar l-${id.replace(/[^a-z0-9-]/g, "")}"></span>`;
  const minsText = (ms: number[]): string => ms.map(m => m <= 0 ? "due" : m).join(", ");

  // ctx: { config, zone } where zone is "hero" | "pair" | "cap" (default hero).
  // One health source for every mount of the tile; source() returns the same reporter
  // for the same id. Stale after about three missed status polls.
  const health = window.KioskHealth?.source({ source: "tfl", label: "TfL", staleAfterMs: 3 * STATUS_EVERY_MS });
  const SHARE_MS = 10_000;
  const shared = new Map<string, { at: number; promise: Promise<unknown> }>();
  const KEY_REJECTED: KioskIssueInput = {
    code: "app_key_rejected", severity: "needs_you", title: "TfL app key rejected",
    fix: { kind: "text", text: "Check KIOSK_TFL_APP_KEY in balena device variables" },
  };

  const parseLines = (v: string | undefined): string[] =>
    (v || DEFAULT_LINES).split(",").map(x => x.trim().toLowerCase()).filter(Boolean);

  function mount(el: HTMLElement, ctx: KioskTileContext): KioskTileHandle {
    const { config, zone } = ctx;
    const lines = parseLines(config["KIOSK_TUBE_LINES"]);
    // Ask TfL for the page-wide lines plus this mount's, so mounts that each show a
    // subset of KIOSK_TUBE_LINES (one line per cell) share one status request.
    const statusLines = [...new Set([...parseLines(window.KIOSK_CONFIG?.["KIOSK_TUBE_LINES"]), ...lines])];
    const stop = (config["KIOSK_TUBE_STOP"] ?? "").trim();
    const key = (config["KIOSK_TFL_APP_KEY"] ?? "").trim();

    el.classList.add("tube-tile", "z-" + zone);

    let statuses: LineState[] | null = null;
    let departures: DepartureRow[] | null = null;
    let lastOk = 0;
    let error = "";
    let visible = true;
    let shown: string | null = null;         // last HTML written, so unchanged renders skip the DOM

    // Mounts of the tile share fetches (the same path within SHARE_MS reuses one
    // request), so TfL sees one call per poll and health counts one result per poll.
    function getJson<T>(path: string): Promise<T> {
      const now = Date.now();
      const hit = shared.get(path);
      if (hit && now - hit.at < SHARE_MS) return hit.promise as Promise<T>;
      const promise = fetchJson<T>(path);
      shared.set(path, { at: now, promise });
      return promise;
    }

    // Every TfL fetch reports to the warnings page (if health.js is loaded). Reasons
    // are short and never include the URL, which can carry the app key.
    async function fetchJson<T>(path: string): Promise<T> {
      const url = API + path + (key ? (path.includes("?") ? "&" : "?") + "app_key=" + encodeURIComponent(key) : "");
      let r: Response;
      try {
        r = await fetch(url, { cache: "no-store" });
      } catch (e) {
        health?.failed("network error");
        throw e;
      }
      if (!r.ok) {
        health?.failed(`HTTP ${r.status}`);
        if (key && (r.status === 401 || r.status === 403)) health?.issues([KEY_REJECTED]);
        throw new Error(`TfL ${r.status}`);
      }
      let data: T;
      try {
        data = (await r.json()) as T;
      } catch (e) {
        health?.failed("bad response");
        throw e;
      }
      health?.ok();
      health?.issues([]);
      return data;
    }

    async function refreshStatus(): Promise<void> {
      try {
        const data = await getJson<TflLine[]>(`/Line/${statusLines.map(encodeURIComponent).join(",")}/Status`);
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
    // A cell's status in a word or two, big enough to read from a metre away.
    function short(text: string): string {
      const t = text.toLowerCase();
      if (t.startsWith("good")) return "Good";
      if (t.includes("part")) return "Partial";
      if (t.includes("suspend")) return "Stopped";
      if (t.includes("closed") || t.includes("closure") || t.includes("not running")) return "Closed";
      if (t.includes("severe")) return "Severe";
      if (t.includes("minor") || t.includes("delay")) return "Delays";
      return text;
    }

    function summary(): string {
      if (!statuses || !statuses.length) {
        return `<div class="lbl">Tube</div><div class="val closed">${error ? "No data" : "…"}</div>`;
      }
      const w = worstLine();
      const nBad = statuses.filter(s => s.level >= 2).length;
      const s = w ?? statuses[0] ?? null;
      if (!s) return "";
      const allClosed = statuses.every(x => x.level === 1);
      const text = short(w ? w.text : allClosed ? "Closed" : "Good");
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
