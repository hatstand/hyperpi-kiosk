// Weather glance above the clock on the bus page (www/index.html), until the
// design system's Home page replaces it.
(() => {
  const el = document.getElementById("weather");
  if (!el) throw new Error("#weather missing");
  window.KioskTiles?.weather?.mount(el, { config: window.KIOSK_CONFIG ?? {}, zone: "cap" });
})();
