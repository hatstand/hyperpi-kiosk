"use strict";
// window.KioskHealth: merges the data sidecar's /health with sources the page
// fetches itself (TfL, weather, chargers), and fires window "kiosk:health"
// whenever the merged report changes. Load it before any tile script:
//
//   <script src="config.js"></script>
//   <script src="health.js"></script>
//   <script src="tiles/tube.js"></script>
//
// A page-side tile reports like this (optional chaining keeps it working on
// pages that don't load health.js):
//
//   const health = window.KioskHealth?.source({ source: "tfl", label: "TfL", staleAfterMs: 5 * 60_000 });
//   try { ...; health?.ok(); } catch (e) { health?.failed("fetch failed"); }
//   health?.issues(budgetLow ? [{ code: "budget_low", severity: "soon", title: "82% of API budget" }] : []);
//
// Config: KIOSK_DATA_URL (sidecar base URL, default http://127.0.0.1:8081).
(() => {
    const SIDECAR_EVERY_MS = 30_000;
    const RECHECK_EVERY_MS = 30_000; // re-evaluate staleness even when nothing reports
    const FAILURES_BEFORE_WARNING = 2;
    const config = window.KIOSK_CONFIG ?? {};
    const base = (config["KIOSK_DATA_URL"] ?? "http://127.0.0.1:8081").replace(/\/$/, "");
    const loadedAt = Date.now();
    const pageSources = new Map();
    const firstSeen = new Map(); // "source/code" -> ISO time
    let sidecar = [];
    let sidecarFailures = 0;
    let sidecarLastOk = null;
    let last = "";
    const iso = (ms) => new Date(ms).toISOString();
    function ago(ms) {
        const mins = Math.round(ms / 60_000);
        if (mins < 60)
            return `${mins} min`;
        if (mins < 48 * 60)
            return `${Math.round(mins / 60)} h`;
        return `${Math.round(mins / 1440)} days`;
    }
    /** The same common checks as balena/data/src/health.rs: at most one, most direct first. */
    function commonIssues(s, now) {
        if (s.failures >= FAILURES_BEFORE_WARNING) {
            return [{
                    code: "poll_failing", severity: "soon", title: "Updates failing",
                    detail: `${s.failures} updates in a row failed (${s.lastFailure ?? "unknown"}).`,
                }];
        }
        if (s.lastOkAt !== null) {
            const age = now - s.lastOkAt;
            if (age > s.def.staleAfterMs)
                return [{ code: "stale", severity: "soon", title: `No fresh data for ${ago(age)}` }];
        }
        else if (now - loadedAt > s.def.staleAfterMs) {
            return [{ code: "no_data", severity: "soon", title: "No data since the page loaded" }];
        }
        return [];
    }
    function withSince(source, list, now) {
        return list.map(i => {
            const key = `${source}/${i.code}`;
            let since = firstSeen.get(key);
            if (since === undefined) {
                since = iso(now);
                firstSeen.set(key, since);
            }
            return { ...i, since };
        });
    }
    function stateOf(issues, started) {
        if (issues.some(i => i.severity === "needs_you"))
            return "needs_you";
        if (issues.length > 0)
            return "soon";
        return started ? "ok" : "starting";
    }
    function pageReport(s, now) {
        const issues = withSince(s.def.source, [...commonIssues(s, now), ...s.custom], now);
        return {
            source: s.def.source,
            label: s.def.label,
            state: stateOf(issues, s.lastAttemptAt !== null),
            last_ok_at: s.lastOkAt === null ? null : iso(s.lastOkAt),
            last_attempt_at: s.lastAttemptAt === null ? null : iso(s.lastAttemptAt),
            stale_after_s: Math.round(s.def.staleAfterMs / 1000),
            issues,
        };
    }
    /** The sidecar itself is a source: if it stops answering, every sidecar tile is stale. */
    function sidecarReport(now) {
        if (sidecarFailures < FAILURES_BEFORE_WARNING)
            return null;
        const issues = withSince("data", [{
                code: "poll_failing", severity: "needs_you", title: "Data service not responding",
                fix: { kind: "text", text: "Check the browser service logs in the balena dashboard (the data sidecar runs there)" },
            }], now);
        return {
            source: "data", label: "Data service", state: "needs_you",
            last_ok_at: sidecarLastOk === null ? null : iso(sidecarLastOk), issues,
        };
    }
    function report() {
        const now = Date.now();
        const page = [...pageSources.values()].map(s => pageReport(s, now));
        const live = new Set(page.flatMap(s => s.issues.map(i => `${s.source}/${i.code}`)));
        for (const key of [...firstSeen.keys()]) {
            if (!key.startsWith("data/") && !live.has(key) && pageSources.has(key.split("/")[0] ?? ""))
                firstSeen.delete(key);
        }
        const down = sidecarReport(now);
        if (!down)
            firstSeen.delete("data/poll_failing");
        const sources = [...(down ? [down] : []), ...sidecar, ...page]
            .sort((a, b) => a.label.localeCompare(b.label));
        return { checked_at: iso(now), sources };
    }
    /** Fire "kiosk:health" only when something other than checked_at changed. */
    function emit() {
        const r = report();
        const key = JSON.stringify(r.sources);
        if (key === last)
            return;
        last = key;
        window.dispatchEvent(new CustomEvent("kiosk:health", { detail: r }));
    }
    async function pollSidecar() {
        try {
            const r = await fetch(`${base}/health`, { cache: "no-store" });
            if (!r.ok)
                throw new Error(`sidecar ${r.status}`);
            const body = (await r.json());
            sidecar = body.sources;
            sidecarFailures = 0;
            sidecarLastOk = Date.now();
        }
        catch (e) {
            console.warn("health: sidecar unreachable", e);
            sidecarFailures += 1; // keep its last report: its sources' issues are still true
        }
        emit();
    }
    const api = {
        source(def) {
            let s = pageSources.get(def.source);
            if (!s) {
                s = { def, lastOkAt: null, lastAttemptAt: null, failures: 0, lastFailure: null, custom: [] };
                pageSources.set(def.source, s);
            }
            const src = s;
            return {
                ok() {
                    src.lastOkAt = src.lastAttemptAt = Date.now();
                    src.failures = 0;
                    src.lastFailure = null;
                    emit();
                },
                failed(reason) {
                    src.lastAttemptAt = Date.now();
                    src.failures += 1;
                    src.lastFailure = reason;
                    emit();
                },
                issues(list) {
                    src.custom = list;
                    emit();
                },
            };
        },
        report,
    };
    window.KioskHealth = api;
    void pollSidecar();
    setInterval(() => void pollSidecar(), SIDECAR_EVERY_MS);
    setInterval(emit, RECHECK_EVERY_MS);
})();
