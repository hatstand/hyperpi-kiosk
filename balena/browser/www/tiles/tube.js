"use strict";
// Tube tile: line status for a few nearby lines (pair, cap, hero), or next
// departures from one or more stations (hero with data-variant="departures"). Self-contained: no globals besides
// window.KioskTiles.tube, and its styles (www/tiles/tube.css) are scoped under .tube-tile.
//
// Config (from window.KIOSK_CONFIG, written from balena env vars at startup):
//   KIOSK_TUBE_LINES  comma-separated TfL line ids, e.g. "victoria,mildmay,windrush"
//   KIOSK_TUBE_STOP   comma-separated StopPoint ids for departures, in display order,
//                     e.g. "940GZZLUHAI,940GZZLUAGL" (default Highbury & Islington)
//   KIOSK_TFL_APP_KEY optional TfL API key (anonymous access works, with lower limits)
(() => {
    const API = "https://api.tfl.gov.uk";
    const STATUS_EVERY_MS = 2 * 60_000;
    const DEPARTURES_EVERY_MS = 30_000;
    const STALE_AFTER_MS = 5 * 60_000;
    const DEFAULT_LINES = "victoria,mildmay,windrush"; // Highbury & Islington
    const DEFAULT_STOPS = "940GZZLUHAI"; // Highbury & Islington Underground
    const MAX_DEPARTURE_ROWS = 4; // 64px rows in the tall hero (280px)
    // TfL statusSeverity codes -> how alarming they are.
    const GOOD = new Set([10, 18, 19]); // Good Service, No Issues, Information
    const SEVERE = new Set([1, 2, 4, 6, 16]); // Closed, Suspended, Planned Closure, Severe Delays, Not Running
    const CLOSED = new Set([20]); // Service Closed (e.g. overnight)
    function level(sev) {
        if (GOOD.has(sev))
            return 0;
        if (CLOSED.has(sev))
            return 1;
        if (SEVERE.has(sev))
            return 3;
        return 2; // minor delays, part closures, reduced service...
    }
    const LEVEL_CLASS = ["good", "closed", "minor", "severe"];
    // Styles: www/tiles/tube.css (link it from any page that mounts the tile).
    const ESCAPES = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
    const esc = (s) => s.replace(/[&<>"]/g, c => ESCAPES[c] ?? c);
    const hhmm = (t) => new Date(t).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
    // Line ids come from config, so keep only safe class characters; tube.css colours known ids.
    const bar = (id) => `<span class="bar l-${id.replace(/[^a-z0-9-]/g, "")}"></span>`;
    // "Highbury & Islington Underground Station" -> "Highbury & Islington"
    const placeName = (s) => s.replace(/ \(.*\)$/, "").replace(/ (Underground|Rail|DLR|Overground|Elizabeth line)? ?Station$/, "").trim();
    // ctx: { config, zone } where zone is "hero" | "pair" | "cap" (default hero).
    // One health source for every mount of the tile; source() returns the same reporter
    // for the same id. Stale after about three missed status polls.
    const health = window.KioskHealth?.source({ source: "tfl", label: "TfL", staleAfterMs: 3 * STATUS_EVERY_MS });
    const SHARE_MS = 10_000;
    const shared = new Map();
    const KEY_REJECTED = {
        code: "app_key_rejected", severity: "needs_you", title: "TfL app key rejected",
        fix: { kind: "text", text: "Check KIOSK_TFL_APP_KEY in balena device variables" },
    };
    const parseLines = (v) => (v || DEFAULT_LINES).split(",").map(x => x.trim().toLowerCase()).filter(Boolean);
    function mount(el, ctx) {
        const { config, zone } = ctx;
        const lines = parseLines(config["KIOSK_TUBE_LINES"]);
        // Ask TfL for the page-wide lines plus this mount's, so mounts that each show a
        // subset of KIOSK_TUBE_LINES (one line per cell) share one status request.
        const statusLines = [...new Set([...parseLines(window.KIOSK_CONFIG?.["KIOSK_TUBE_LINES"]), ...lines])];
        const departuresView = zone === "hero" && el.dataset["variant"] === "departures";
        const stops = [...new Set((config["KIOSK_TUBE_STOP"] || DEFAULT_STOPS)
                .split(",").map(x => x.trim()).filter(Boolean))];
        const key = (config["KIOSK_TFL_APP_KEY"] ?? "").trim();
        el.classList.add("tube-tile", "z-" + zone);
        if (departuresView)
            el.classList.add("v-departures");
        let statuses = null;
        let departures = null;
        let lastOk = 0;
        let error = "";
        let visible = true;
        let shown = null; // last HTML written, so unchanged renders skip the DOM
        // Mounts of the tile share fetches (the same path within SHARE_MS reuses one
        // request), so TfL sees one call per poll and health counts one result per poll.
        // report=false leaves health to the caller (departures report once per poll, not per stop).
        function getJson(path, report = true) {
            const now = Date.now();
            const hit = shared.get(path);
            if (hit && now - hit.at < SHARE_MS)
                return hit.promise;
            const promise = fetchJson(path, report);
            shared.set(path, { at: now, promise });
            return promise;
        }
        // Every TfL fetch reports to the warnings page (if health.js is loaded). Reasons
        // are short and never include the URL, which can carry the app key.
        async function fetchJson(path, report) {
            const h = report ? health : undefined;
            const url = API + path + (key ? (path.includes("?") ? "&" : "?") + "app_key=" + encodeURIComponent(key) : "");
            let r;
            try {
                r = await fetch(url, { cache: "no-store" });
            }
            catch (e) {
                h?.failed("network error");
                throw new Error("network error", { cause: e });
            }
            if (!r.ok) {
                h?.failed(`HTTP ${r.status}`);
                if (key && (r.status === 401 || r.status === 403))
                    health?.issues([KEY_REJECTED]);
                throw new Error(`HTTP ${r.status}`);
            }
            let data;
            try {
                data = (await r.json());
            }
            catch (e) {
                h?.failed("bad response");
                throw new Error("bad response", { cause: e });
            }
            h?.ok();
            if (key)
                health?.issues([]);
            return data;
        }
        async function refreshStatus() {
            try {
                const data = await getJson(`/Line/${statusLines.map(encodeURIComponent).join(",")}/Status`);
                const byId = new Map(data.map(l => [l.id, l]));
                statuses = lines.flatMap((id) => {
                    const l = byId.get(id);
                    if (!l)
                        return [];
                    // A line can report several statuses (e.g. part closure + minor delays): show the worst.
                    const worst = (l.lineStatuses ?? []).reduce((w, s) => !w || level(s.statusSeverity) > level(w.statusSeverity) ? s : w, null);
                    return [{
                            id, name: l.name,
                            level: worst ? level(worst.statusSeverity) : 0,
                            text: !worst || GOOD.has(worst.statusSeverity) ? "Good service" : worst.statusSeverityDescription,
                        }];
                });
                lastOk = Date.now();
                error = "";
            }
            catch (e) {
                console.warn("tube status failed", e);
                error = e instanceof Error ? e.message : String(e);
            }
            render();
        }
        async function refreshDepartures() {
            if (!departuresView)
                return;
            const results = await Promise.allSettled(stops.map(id => getJson(`/StopPoint/${encodeURIComponent(id)}/Arrivals`, false)));
            // One health result per poll: ok only if every stop answered.
            const failed = results.find(r => r.status === "rejected");
            if (failed) {
                const why = failed.reason instanceof Error ? failed.reason.message : "fetch failed";
                console.warn("tube departures failed", why);
                health?.failed(why);
            }
            else {
                health?.ok();
            }
            if (results.every(r => r.status === "rejected")) { // keep the previous list
                error = "No data";
                render();
                return;
            }
            error = "";
            // One row per station + line + direction ("Southbound - Platform 3" -> "Southbound").
            const rows = [];
            results.forEach((r, stopIndex) => {
                if (r.status !== "fulfilled")
                    return;
                for (const a of r.value) {
                    const dir = (a.platformName ?? "").split(" - ")[0]?.trim() ?? "";
                    const label = /bound$/i.test(dir) ? dir : placeName(a.destinationName || a.towards || dir || "");
                    const station = placeName(a.stationName ?? "");
                    let row = rows.find(x => x.order === stopIndex && x.line === a.lineId && x.label === label);
                    if (!row) {
                        row = { order: stopIndex, line: a.lineId, station, label, mins: [], secs: [] };
                        rows.push(row);
                    }
                    row.secs.push(a.timeToStation);
                }
            });
            departures = rows
                .map(r => ({ ...r, mins: r.secs.sort((x, y) => x - y).slice(0, 2).map(t => Math.floor(t / 60)) }))
                .sort((x, y) => x.order - y.order || x.line.localeCompare(y.line) || x.label.localeCompare(y.label))
                .slice(0, MAX_DEPARTURE_ROWS)
                .map(({ line, station, label, mins }) => ({ line, station, label, mins }));
            lastOk = Date.now();
            render();
        }
        // Worst line, or null when everything is running normally (or closed for the night).
        function worstLine() {
            return (statuses ?? []).reduce((w, s) => s.level >= 2 && (!w || s.level > w.level) ? s : w, null);
        }
        // Cell form (pair) and glance form (cap): label row (bar + line name, 12px muted)
        // over one status. Shows the worst disrupted line, else the first configured line.
        // A cell's status in a word or two, big enough to read from a metre away.
        function short(text) {
            const t = text.toLowerCase();
            if (t.startsWith("good"))
                return "Good";
            if (t.includes("part"))
                return "Partial";
            if (t.includes("suspend"))
                return "Stopped";
            if (t.includes("closed") || t.includes("closure") || t.includes("not running"))
                return "Closed";
            if (t.includes("severe"))
                return "Severe";
            if (t.includes("minor") || t.includes("delay"))
                return "Delays";
            return text;
        }
        function summary() {
            if (!statuses || !statuses.length) {
                return `<div class="lbl">Tube</div><div class="val closed">${error ? "No data" : "…"}</div>`;
            }
            const w = worstLine();
            const nBad = statuses.filter(s => s.level >= 2).length;
            const s = w ?? statuses[0] ?? null;
            if (!s)
                return "";
            const allClosed = statuses.every(x => x.level === 1);
            const text = short(w ? w.text : allClosed ? "Closed" : "Good");
            const cls = w ? LEVEL_CLASS[w.level] : allClosed ? "closed" : "good";
            const more = nBad > 1 ? ` +${nBad - 1}` : "";
            return `<div class="lbl">${bar(s.id)}<span>${esc(s.name)}${more}</span></div>
        <div class="val ${cls}">${esc(text)}</div>`;
        }
        function staleNote() {
            return lastOk && Date.now() - lastOk > STALE_AFTER_MS
                ? `<div class="note stale">stale since ${hhmm(lastOk)}</div>` : "";
        }
        // Departures: one row per station + line + direction, read from a metre away:
        // direction over station on the left, next train big on the right.
        function departuresHtml() {
            if (!departures)
                return `<div class="msg">${error ? "No data" : "…"}</div>`;
            if (!departures.length)
                return `<div class="msg">No trains due</div>`;
            return departures.map(d => {
                const [next, then] = d.mins;
                const big = next === undefined ? "" : next <= 0 ? `<span class="due">due</span>` : `${next}<small> min</small>`;
                return `<div class="drow">${bar(d.line)}
          <div class="where"><div class="dir">${esc(d.label)}</div><div class="stn">${esc(d.station)}</div></div>
          <div class="when"><div class="next">${big}</div>${then === undefined ? "" : `<div class="then">then ${then <= 0 ? "due" : then}</div>`}</div>
        </div>`;
            }).join("") + staleNote();
        }
        function html() {
            if (departuresView)
                return departuresHtml();
            if (zone === "pair")
                return summary();
            if (zone === "cap")
                return summary();
            // hero: one row per line with its status.
            if (!statuses)
                return `<div class="note">${error ? "TfL unavailable: " + esc(error) : "loading…"}</div>`;
            const rows = statuses.slice(0, 5).map(s => `<div class="row">${bar(s.id)}
          <span class="name">${esc(s.name)}</span>
          <span class="st ${LEVEL_CLASS[s.level]}">${esc(s.text)}</span></div>`);
            return rows.join("") + staleNote();
        }
        function render() {
            if (!visible)
                return;
            const h = html();
            if (h === shown)
                return;
            shown = h;
            el.innerHTML = h;
        }
        render();
        if (!departuresView)
            void refreshStatus();
        void refreshDepartures();
        const timers = [
            ...(departuresView ? [] : [setInterval(() => void refreshStatus(), STATUS_EVERY_MS)]),
            setInterval(() => void refreshDepartures(), DEPARTURES_EVERY_MS),
            setInterval(render, 30_000), // ages the stale note; no-op when nothing changed
        ];
        return {
            setVisible(v) { visible = !!v; render(); },
            unmount() { timers.forEach(clearInterval); el.innerHTML = ""; shown = null; },
        };
    }
    const tile = { mount };
    (window.KioskTiles ??= {})["tube"] = tile;
})();
