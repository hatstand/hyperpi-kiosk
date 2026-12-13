"use strict";
// Preview page for the Taycan tile (www/taycan.html): mounts it in each zone.
// ?zone=hero shows a single zone; ?data=<url> points at another sidecar.
(() => {
    const q = new URLSearchParams(location.search);
    const data = q.get("data");
    const config = { ...window.KIOSK_CONFIG, ...(data ? { KIOSK_DATA_URL: data } : {}) };
    const tile = window.KioskTiles?.["taycan"];
    if (!tile)
        throw new Error("tiles/taycan.js not loaded");
    const zones = ["cap", "hero", "pair"];
    for (const zone of zones) {
        const el = document.getElementById(zone);
        if (!el)
            continue;
        const only = q.get("zone");
        if (only && only !== zone) {
            el.remove();
            continue;
        }
        tile.mount(el, { config, zone });
    }
})();
