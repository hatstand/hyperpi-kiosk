"use strict";
// Tube tile preview page (www/tube.html): mounts the tile in every zone.
// ?zone=hero shows a single zone; ?lines=...&stop=... override config;
// ?departures shows the Tube page's departures hero instead of the zones.
(() => {
    const q = new URLSearchParams(location.search);
    const overrides = {};
    const lines = q.get("lines");
    const stop = q.get("stop");
    if (lines)
        overrides["KIOSK_TUBE_LINES"] = lines;
    if (stop)
        overrides["KIOSK_TUBE_STOP"] = stop;
    const config = { ...(window.KIOSK_CONFIG ?? {}), ...overrides };
    const only = q.get("zone");
    const tube = window.KioskTiles?.["tube"];
    if (!tube)
        throw new Error("tiles/tube.js not loaded");
    const deps = document.getElementById("departures");
    if (q.has("departures") && deps) {
        for (const id of ["cap", "hero", "pair"])
            document.getElementById(id)?.remove();
        deps.dataset["variant"] = "departures";
        tube.mount(deps, { config, zone: "hero" });
        return;
    }
    deps?.remove();
    for (const zone of ["cap", "hero", "pair"]) {
        const el = document.getElementById(zone);
        if (!el)
            continue;
        if (only && only !== zone) {
            el.remove();
            continue;
        }
        tube.mount(el, { config, zone });
    }
})();
