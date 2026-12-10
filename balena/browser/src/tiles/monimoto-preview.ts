// Mounts the Monimoto tile in each zone size on tiles/monimoto-preview.html.
// Add ?mock to the URL to use canned data instead of the data sidecar.
(() => {
  if (location.search.includes("mock")) {
    const now = Date.now() / 1000;
    const mock: MonimotoState = {
      status: "ok",
      checked_at: new Date().toISOString(),
      devices: [{
        name: "Ducati", state: "Armed", tracking: false, battery_pct: 82, battery_low: false,
        charging: false, fob_battery_pct: 64, temperature_c: 9, last_report_at: now - 3 * 3600,
        last_message: "Daily check-in", location: null,
      }],
    };
    window.fetch = async () => new Response(JSON.stringify(mock), { status: 200 });
  }

  const zones: KioskZone[] = ["hero", "pair", "cap"];
  for (const zone of zones) {
    const el = document.getElementById(zone);
    const tile = window.KioskTiles?.monimoto;
    if (el && tile) tile.mount(el, { config: window.KIOSK_CONFIG ?? {}, zone });
  }
})();
