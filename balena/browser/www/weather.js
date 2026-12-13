"use strict";
// Standalone Weather page (www/weather.html): the cap's place subline and the
// weather tile's tall hero.
(() => {
    const tile = window.KioskTiles?.weather;
    const place = document.getElementById("place");
    const hero = document.getElementById("hero");
    if (!tile || !place || !hero)
        throw new Error("weather page: tile or elements missing");
    const config = window.KIOSK_CONFIG ?? {};
    place.textContent = tile.settings(config).place;
    tile.mount(hero, { config, zone: "hero" });
})();
