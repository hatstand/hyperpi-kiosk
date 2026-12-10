// Standalone home temperatures page (www/wirelesstag.html): mounts the
// wirelesstag tile in each design-system zone as a preview.
(() => {
  const config: KioskConfig = window.KIOSK_CONFIG ?? {};
  const tile = window.KioskTiles?.["wirelesstag"];
  if (!tile) throw new Error("wirelesstag tile not loaded");
  const zones: ReadonlyArray<readonly [string, KioskZone]> = [["hero", "hero"], ["cap", "cap"], ["pair1", "pair"]];
  for (const [id, zone] of zones) {
    const el = document.getElementById(id);
    if (el) tile.mount(el, { config, zone });
  }
})();
