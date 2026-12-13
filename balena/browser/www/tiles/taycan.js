"use strict";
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
//
// The hero shows the car's front-view picture (cached and served by the
// sidecar) beside the number once the sidecar has a copy.
//
// Styles: www/tiles/taycan.css (with css/tokens.css). A page that mounts this
// tile links both. Pi Zero 2: DOM writes only on change.
(() => {
    const REFRESH_MS = 60_000; // the sidecar is local; Porsche is polled far less often
    const OLD_AFTER_MS = 6 * 3600_000; // car hasn't reported for this long: show its age in warn colour
    const LOW_PERCENT = 20;
    const ESCAPES = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
    const esc = (s) => s.replace(/[&<>"]/g, c => ESCAPES[c] ?? c);
    const hhmm = (iso) => new Date(iso).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
    function age(iso) {
        const mins = Math.round((Date.now() - Date.parse(iso)) / 60_000);
        if (mins < 2)
            return "just now";
        if (mins < 60)
            return `${mins} min ago`;
        if (mins < 48 * 60)
            return `${Math.round(mins / 60)} h ago`;
        return `${Math.round(mins / 1440)} days ago`;
    }
    const STATUS_TEXT = {
        no_car: "No electric car on this Porsche ID",
        login_needed: "Porsche login expired",
    };
    const tile = {
        mount(el, ctx) {
            const { config, zone } = ctx;
            const units = window.KioskUnits.of(config);
            const base = (config["KIOSK_DATA_URL"] ?? "http://127.0.0.1:8081").replace(/\/$/, "");
            const url = `${base}/porsche`;
            el.classList.add("taycan-tile", "z-" + zone);
            let car = null; // the sidecar's last state
            let unreachable = false;
            let visible = true;
            let shown = null; // last HTML written, so unchanged renders skip the DOM
            let announced = ""; // last kiosk:value sent
            async function refresh() {
                try {
                    const r = await fetch(url, { cache: "no-store" });
                    if (!r.ok)
                        throw new Error(`sidecar ${r.status}`);
                    car = (await r.json());
                    unreachable = false;
                }
                catch (e) {
                    console.warn("taycan refresh failed", e);
                    unreachable = true; // keep the last reading
                }
                announce();
                render();
            }
            function reading() {
                return car && car.status === "ok" && typeof car.battery_percent === "number"
                    ? { ...car, battery_percent: car.battery_percent } : null;
            }
            function announce() {
                const r = reading();
                if (!r)
                    return;
                const detail = { name: "taycan.battery", value: r.battery_percent, charging: !!r.charging };
                const key = JSON.stringify(detail);
                if (key === announced)
                    return;
                announced = key;
                window.dispatchEvent(new CustomEvent("kiosk:value", { detail }));
            }
            // The number stays --fg; amber only when low (warnings only). Charging is text in --ok.
            const pctClass = (r) => r.battery_percent <= LOW_PERCENT ? "low" : "";
            // "Charging 11 kW · 06:30" (when it will be done), "Charged to 80%", or "" when unplugged.
            function chargingText(r, short) {
                if (r.charging) {
                    const kw = r.charging_kw ? ` ${Math.round(r.charging_kw)} kW` : "";
                    const until = !short && r.charge_finish_at ? ` · ${hhmm(r.charge_finish_at)}` : "";
                    return `<span class="chg">${short ? "charging" : "Charging"}${kw}${until}</span>`;
                }
                if (r.charging_status === "CHARGING_COMPLETED") {
                    return short ? "Charged" : `Charged to ${r.charge_target_percent ?? r.battery_percent}%`;
                }
                return "";
            }
            function updatedNote(r) {
                if (unreachable)
                    return `<span class="old">data service down</span>`;
                if (!r.updated_at)
                    return "";
                const old = Date.now() - Date.parse(r.updated_at) > OLD_AFTER_MS;
                return `<span class="${old ? "old" : ""}">updated ${age(r.updated_at)}</span>`;
            }
            function problem() {
                if (!car)
                    return unreachable ? "Taycan data unavailable" : "loading…";
                if (car.status === "starting")
                    return "loading…";
                return STATUS_TEXT[car.status] ?? car.message ?? "Taycan data unavailable";
            }
            function html() {
                const r = reading();
                if (!r)
                    return `<div class="note msg">${esc(problem())}</div>`;
                const pct = r.battery_percent;
                const range = typeof r.range_km === "number" ? units.distance(r.range_km) : "";
                const name = esc(config["KIOSK_TAYCAN_NAME"] ?? r.name ?? "Taycan");
                if (zone === "pair") {
                    // Home page cell: "Taycan" (or "Charging" in green) over a big "78%".
                    const label = r.charging ? `<span class="chg">Charging</span>` : name;
                    return `<div class="label line">${label}</div>
            <div class="line"><span class="pct ${pctClass(r)}">${pct}<span class="unit">%</span></span></div>`;
                }
                if (zone === "cap") {
                    const extra = chargingText(r, true) || range;
                    return `<div class="line glance"><b class="${pctClass(r)}">${pct}%</b>${extra ? ` <span class="sec">· ${extra}</span>` : ""}</div>
            <div class="note line">${name} · ${updatedNote(r)}</div>`;
                }
                // Garage hero: the bezel ring (driven by kiosk:value) draws the level, so no bar here.
                const chg = chargingText(r, false);
                // Big number, range, charging; the age only once it's worth a look.
                const old = unreachable || (r.updated_at !== undefined && r.updated_at !== null
                    && Date.now() - Date.parse(r.updated_at) > OLD_AFTER_MS);
                const lines = [
                    range ? `<div class="line sec">${range} range</div>` : "",
                    chg ? `<div class="line">${chg}</div>` : "",
                    old ? `<div class="note line">${updatedNote(r)}</div>` : "",
                ].filter(Boolean);
                const number = `<div class="pct ${pctClass(r)}">${pct}<span class="unit">%</span></div>`;
                if (!r.picture)
                    return number + lines.join("");
                // With the car's picture beside the number there's room for two lines under them.
                const beside = `<div class="pct beside ${pctClass(r)}">${pct}<span class="unit">%</span></div>`;
                return `<div class="row"><img class="car" src="${esc(base + r.picture)}" alt="">${beside}</div>
          ${lines.slice(0, 2).join("")}`;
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
