// Weather tile: current conditions and the next few hours from Open-Meteo
// (free, no API key, sends Access-Control-Allow-Origin: *).
//
// Follows the shared tile contract: a classic script that registers
//   KioskTiles.weather = { mount(el, ctx) }
// with ctx = { config: window.KIOSK_CONFIG, zone: "hero" | "pair" | "cap" }.
//   hero 368x160  now + next few hours
//   pair 134x64   icon + temperature
//   cap  220x60   icon, temperature, short condition
// mount returns { setVisible(bool), refresh(), unmount() }.
//
// Location: KIOSK_WEATHER_LAT / KIOSK_WEATHER_LON / KIOSK_WEATHER_PLACE
// (balena env vars, passed through config.js). Defaults to central London.
(function () {
  "use strict";

  const API = "https://api.open-meteo.com/v1/forecast";
  const REFRESH_MS = 10 * 60_000;
  const STALE_AFTER_MS = 45 * 60_000;
  const HOURS = 4;          // hourly strip length on the hero
  const HOUR_STEP = 2;      // every Nth hour

  const DEFAULTS = { lat: 51.5074, lon: -0.1278, place: "London" };

  function settings(cfg) {
    cfg = cfg || window.KIOSK_CONFIG || {};
    const lat = parseFloat(cfg.KIOSK_WEATHER_LAT), lon = parseFloat(cfg.KIOSK_WEATHER_LON);
    const ok = Number.isFinite(lat) && Number.isFinite(lon)
      && Math.abs(lat) <= 90 && Math.abs(lon) <= 180;
    if (!ok && (cfg.KIOSK_WEATHER_LAT || cfg.KIOSK_WEATHER_LON)) {
      console.warn("weather: bad KIOSK_WEATHER_LAT/LON, using London", cfg.KIOSK_WEATHER_LAT, cfg.KIOSK_WEATHER_LON);
    }
    return {
      lat: ok ? lat : DEFAULTS.lat,
      lon: ok ? lon : DEFAULTS.lon,
      place: cfg.KIOSK_WEATHER_PLACE || (ok ? "" : DEFAULTS.place),
    };
  }

  // WMO weather interpretation codes -> [label, icon].
  function describe(code, isDay) {
    const sun = isDay ? "sun" : "moon";
    const part = isDay ? "partsun" : "partmoon";
    if (code === 0) return ["Clear", sun];
    if (code === 1) return ["Mainly clear", sun];
    if (code === 2) return ["Partly cloudy", part];
    if (code === 3) return ["Overcast", "cloud"];
    if (code === 45 || code === 48) return ["Fog", "fog"];
    if (code >= 51 && code <= 55) return ["Drizzle", "rain"];
    if (code === 56 || code === 57) return ["Freezing drizzle", "sleet"];
    if (code === 61) return ["Light rain", "rain"];
    if (code === 63) return ["Rain", "rain"];
    if (code === 65) return ["Heavy rain", "rain"];
    if (code === 66 || code === 67) return ["Freezing rain", "sleet"];
    if (code >= 71 && code <= 77) return [code === 71 ? "Light snow" : code === 75 ? "Heavy snow" : "Snow", "snow"];
    if (code >= 80 && code <= 82) return [code === 82 ? "Heavy showers" : "Showers", "rain"];
    if (code === 85 || code === 86) return ["Snow showers", "snow"];
    if (code >= 95) return [code === 95 ? "Thunderstorm" : "Thunderstorm, hail", "storm"];
    return ["—", "cloud"];
  }

  // Simple inline SVG icons (no font or network dependency). viewBox 0 0 64 64.
  const SUN = '<circle cx="32" cy="32" r="12" fill="#ffd25e"/>' +
    [0, 45, 90, 135, 180, 225, 270, 315].map(a =>
      `<line x1="32" y1="8" x2="32" y2="15" stroke="#ffd25e" stroke-width="4" stroke-linecap="round" transform="rotate(${a} 32 32)"/>`).join("");
  const MOON = '<path d="M40 12a20 20 0 1 0 12 30A16 16 0 0 1 40 12z" fill="#dfe6f0"/>';
  const CLOUD = (fill, dy = 0) => `<path transform="translate(0 ${dy})" d="M18 46h30a10 10 0 0 0 0-20 14 14 0 0 0-27-3 11 11 0 0 0-3 23z" fill="${fill}"/>`;
  const drops = (color) => [20, 32, 44].map(x =>
    `<line x1="${x}" y1="50" x2="${x - 4}" y2="60" stroke="${color}" stroke-width="3.5" stroke-linecap="round"/>`).join("");
  const flakes = [20, 32, 44].map(x => `<circle cx="${x}" cy="55" r="3.5" fill="#fff"/>`).join("");
  const ICONS = {
    sun: SUN,
    moon: MOON,
    partsun: `<g transform="translate(10 -8) scale(.75)">${SUN}</g>` + CLOUD("#c9d1d9", 4),
    partmoon: `<g transform="translate(14 -6) scale(.7)">${MOON}</g>` + CLOUD("#c9d1d9", 4),
    cloud: CLOUD("#aab4bf", 4),
    fog: CLOUD("#aab4bf", -4) + [48, 56].map(y => `<line x1="12" y1="${y}" x2="52" y2="${y}" stroke="#8a96a3" stroke-width="3.5" stroke-linecap="round"/>`).join(""),
    rain: CLOUD("#9aa6b2", -6) + drops("#5ab0ff"),
    sleet: CLOUD("#9aa6b2", -6) + drops("#5ab0ff").replace(/<line x1="32"[^>]*>/, '<circle cx="32" cy="55" r="3.5" fill="#fff"/>'),
    snow: CLOUD("#c9d1d9", -6) + flakes,
    storm: CLOUD("#7d8793", -6) + '<path d="M34 44l-8 11h7l-4 9 11-13h-7l4-7z" fill="#ffd25e"/>',
  };
  const icon = (name, size) =>
    `<svg width="${size}" height="${size}" viewBox="0 0 64 64" aria-hidden="true">${ICONS[name] || ICONS.cloud}</svg>`;

  const COMPASS = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
  const compass = deg => COMPASS[Math.round(deg / 45) % 8];
  const deg = t => `${Math.round(t)}°`;
  const hhmm = d => d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });

  const esc = s => String(s).replace(/[&<>"]/g, ch => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[ch]);

  // Only CSS vars from the dashboard plus fixed sizes: no transitions,
  // shadows, blur or gradients (Pi Zero 2).
  const STYLE = `
    .wx { box-sizing: border-box; display: flex; align-items: center; overflow: hidden;
      font-family: "DejaVu Sans", sans-serif; color: var(--fg, #eef2f5); }
    .wx svg { flex: none; }
    .wx-muted { color: var(--muted, #8a96a3); }
    .wx-stale { opacity: .5; }
    .wx-hero { width: 368px; height: 160px; justify-content: space-between; padding: 0 6px; }
    .wx-hero .wx-main { display: flex; flex-direction: column; align-items: center; width: 150px; }
    .wx-hero .wx-nowrow { display: flex; align-items: center; gap: 4px; }
    .wx-hero .wx-temp { font-size: 56px; font-weight: bold; line-height: 1; }
    .wx-hero .wx-cond { font-size: 16px; font-weight: bold; margin-top: 4px; white-space: nowrap; }
    .wx-hero .wx-meta { font-size: 13px; margin-top: 3px; white-space: nowrap; }
    .wx-hero .wx-hours { display: flex; gap: 10px; }
    .wx-h { display: flex; flex-direction: column; align-items: center; font-size: 16px; width: 40px; }
    .wx-h .wx-ht { font-size: 13px; }
    .wx-h .wx-hp { color: #5ab0ff; font-size: 12px; height: 14px; }
    .wx-cap { width: 220px; height: 60px; justify-content: center; gap: 6px; }
    .wx-cap .wx-temp { font-size: 30px; font-weight: bold; }
    .wx-cap .wx-cond { font-size: 15px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 110px; }
    .wx-pair { width: 134px; height: 64px; justify-content: center; gap: 4px; }
    .wx-pair .wx-temp { font-size: 28px; font-weight: bold; }
  `;
  let styled = false;
  function addStyle() {
    if (styled) return;
    const s = document.createElement("style");
    s.textContent = STYLE;
    document.head.appendChild(s);
    styled = true;
  }

  async function fetchWeather(c) {
    const q = new URLSearchParams({
      latitude: c.lat, longitude: c.lon, timezone: "auto", forecast_days: "2", timeformat: "unixtime",
      wind_speed_unit: "mph",
      current: "temperature_2m,apparent_temperature,weather_code,is_day,wind_speed_10m,wind_direction_10m",
      hourly: "temperature_2m,weather_code,precipitation_probability,is_day",
      daily: "temperature_2m_max,temperature_2m_min",
    });
    const r = await fetch(`${API}?${q}`, { cache: "no-store" });
    if (!r.ok) throw new Error(`open-meteo ${r.status}`);
    return r.json();
  }

  // unixtime keeps hours absolute, so they line up with the kiosk's own clock
  // whatever TZ the container runs in; timezone=auto still sets the day
  // boundaries for the daily high/low.
  const at = s => new Date(s * 1000);

  function nextHours(h, now) {
    const out = [];
    for (let i = 0; i < h.time.length && out.length < HOURS; i++) {
      const t = at(h.time[i]);
      if (t <= now) continue;
      if (!out.length || t - out[out.length - 1].t >= HOUR_STEP * 3_600_000) {
        out.push({ t, temp: h.temperature_2m[i], code: h.weather_code[i], day: h.is_day[i],
          pop: h.precipitation_probability[i] });
      }
    }
    return out;
  }

  // Each zone returns an HTML string; mount() only writes it when it changes.
  const ZONES = {
    hero(c, data, stale) {
      if (!data) return `<div class="wx wx-hero"><span class="wx-muted">Weather loading…</span></div>`;
      const cur = data.current;
      const [label, ic] = describe(cur.weather_code, cur.is_day);
      const hours = nextHours(data.hourly, Date.now()).map(x => `<div class="wx-h">
          <span class="wx-ht wx-muted">${String(x.t.getHours()).padStart(2, "0")}:00</span>
          ${icon(describe(x.code, x.day)[1], 32)}
          <span>${deg(x.temp)}</span>
          <span class="wx-hp">${x.pop >= 20 ? x.pop + "%" : ""}</span>
        </div>`).join("");
      const where = stale ? `stale since ${hhmm(stale)}` : esc(c.place);
      return `<div class="wx wx-hero">
        <div class="wx-main${stale ? " wx-stale" : ""}">
          <div class="wx-nowrow">${icon(ic, 52)}<span class="wx-temp">${deg(cur.temperature_2m)}</span></div>
          <div class="wx-cond">${label}</div>
          <div class="wx-meta wx-muted">H ${deg(data.daily.temperature_2m_max[0])} L ${deg(data.daily.temperature_2m_min[0])} · feels ${deg(cur.apparent_temperature)}</div>
          <div class="wx-meta wx-muted">${Math.round(cur.wind_speed_10m)} mph ${compass(cur.wind_direction_10m)}${where ? " · " + where : ""}</div>
        </div>
        <div class="wx-hours">${hours}</div>
      </div>`;
    },
    cap(c, data, stale) {
      if (!data) return `<div class="wx wx-cap"></div>`;
      const cur = data.current;
      const [label, ic] = describe(cur.weather_code, cur.is_day);
      return `<div class="wx wx-cap${stale ? " wx-stale" : ""}">${icon(ic, 40)}<span class="wx-temp">${deg(cur.temperature_2m)}</span><span class="wx-cond wx-muted">${label}</span></div>`;
    },
    pair(c, data, stale) {
      if (!data) return `<div class="wx wx-pair"></div>`;
      const cur = data.current;
      return `<div class="wx wx-pair${stale ? " wx-stale" : ""}">${icon(describe(cur.weather_code, cur.is_day)[1], 36)}<span class="wx-temp">${deg(cur.temperature_2m)}</span></div>`;
    },
  };

  function mount(el, ctx) {
    ctx = ctx || {};
    addStyle();
    const zone = ZONES[ctx.zone] ? ctx.zone : "hero";
    const c = settings(ctx.config);
    let data = null, lastOk = 0, visible = true, html = "";
    function draw() {
      if (!visible) return;
      const stale = lastOk && Date.now() - lastOk > STALE_AFTER_MS ? new Date(lastOk) : null;
      const next = ZONES[zone](c, data, stale);
      if (next !== html) { el.innerHTML = next; html = next; }
    }
    async function refresh() {
      try {
        data = await fetchWeather(c);
        lastOk = Date.now();
      } catch (e) {
        console.warn("weather fetch failed", e);   // keep showing the last good data
      }
      draw();
    }
    draw();
    refresh();
    const timers = [setInterval(refresh, REFRESH_MS), setInterval(draw, 60_000)];
    return {
      refresh,
      setVisible(v) { visible = !!v; draw(); },
      unmount() { timers.forEach(clearInterval); el.innerHTML = ""; html = ""; },
    };
  }

  window.KioskTiles = window.KioskTiles || {};
  window.KioskTiles.weather = { mount };
})();
