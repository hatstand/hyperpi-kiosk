// Tube tile preview page (www/tube.html): mounts the tile in every zone.
// ?zone=hero shows a single zone; ?lines=...&stop=... override config.
(() => {
  const q = new URLSearchParams(location.search);
  const overrides: Record<`KIOSK_${string}`, string> = {};
  const lines = q.get("lines");
  const stop = q.get("stop");
  if (lines) overrides["KIOSK_TUBE_LINES"] = lines;
  if (stop) overrides["KIOSK_TUBE_STOP"] = stop;
  const config: KioskConfig = { ...(window.KIOSK_CONFIG ?? {}), ...overrides };
  const only = q.get("zone");
  const tube = window.KioskTiles?.["tube"];
  if (!tube) throw new Error("tiles/tube.js not loaded");
  for (const zone of ["cap", "hero", "pair"] as const) {
    const el = document.getElementById(zone);
    if (!el) continue;
    if (only && only !== zone) { el.remove(); continue; }
    tube.mount(el, { config, zone });
  }
})();
