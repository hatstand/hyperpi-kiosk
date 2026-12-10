// Weather tile (compiles to www/tiles/weather.js): current conditions and the next few hours from Open-Meteo
// (free, no API key, sends Access-Control-Allow-Origin: *).
//
// Follows the shared tile contract: a classic script that registers
//   KioskTiles.weather = { mount(el, ctx) }
// with ctx = { config: window.KIOSK_CONFIG, zone: "hero" | "pair" | "cap" }.
//   hero  tall hero (hero + pair rows, 368px wide): 60px icon, 80px temperature,
//         "Condition · H x° L y°", 5 hourly cells, then a one-line rain/stale note
//   cap   compact glance for the Home cap, beside the page's clock:
//         22px stroke icon, 18px bold temperature, one-word condition
//   pair  134x64 cell: label + temperature and condition
// mount returns { setVisible(bool), refresh(), unmount() }.
// Visual rules: the project design system (dashboard-tiles in project notes).
//
// Location: KIOSK_WEATHER_LAT / KIOSK_WEATHER_LON / KIOSK_WEATHER_PLACE
// (balena env vars, passed through config.js). Defaults to central London.
interface WeatherSettings { lat: number; lon: number; place: string }

interface KioskTileRegistry {
  weather?: KioskTile & { settings(cfg?: KioskConfig): WeatherSettings };
}

(() => {
  type IconName = "sun" | "moon" | "partsun" | "partmoon" | "cloud" | "fog" | "rain" | "sleet" | "snow" | "storm";
  /** [full label, one word, icon] */
  type Description = readonly [string, string, IconName];
  interface Hour { t: Date; temp: number | null; pop: number }
  type ZoneRenderer = (c: WeatherSettings, data: OpenMeteoForecast | null, stale: Date | null) => string;

  const API = "https://api.open-meteo.com/v1/forecast";
  const REFRESH_MS = 10 * 60_000;
  const STALE_AFTER_MS = 45 * 60_000;
  const HOURS = 5;            // hourly cells on the hero
  const RAINY_POP = 50;       // % chance that counts as "rain" for the note
  const NOTE_LOOKAHEAD = 12;  // hours the rain note looks ahead

  const DEFAULTS: WeatherSettings = { lat: 51.5074, lon: -0.1278, place: "London" };

  function settings(cfg: KioskConfig = window.KIOSK_CONFIG ?? {}): WeatherSettings {
    const rawLat = cfg["KIOSK_WEATHER_LAT"], rawLon = cfg["KIOSK_WEATHER_LON"];
    const lat = parseFloat(rawLat ?? ""), lon = parseFloat(rawLon ?? "");
    const ok = Number.isFinite(lat) && Number.isFinite(lon)
      && Math.abs(lat) <= 90 && Math.abs(lon) <= 180;
    if (!ok && (rawLat || rawLon)) {
      console.warn("weather: bad KIOSK_WEATHER_LAT/LON, using London", rawLat, rawLon);
    }
    return {
      lat: ok ? lat : DEFAULTS.lat,
      lon: ok ? lon : DEFAULTS.lon,
      place: cfg["KIOSK_WEATHER_PLACE"] || (ok ? "" : DEFAULTS.place),
    };
  }

  // WMO weather interpretation codes -> [label, one word, icon].
  function describe(code: number, isDay: boolean): Description {
    const sun: IconName = isDay ? "sun" : "moon";
    const part: IconName = isDay ? "partsun" : "partmoon";
    if (code === 0) return ["Clear", "Clear", sun];
    if (code === 1) return ["Mainly clear", "Clear", sun];
    if (code === 2) return ["Partly cloudy", "Cloudy", part];
    if (code === 3) return ["Overcast", "Cloudy", "cloud"];
    if (code === 45 || code === 48) return ["Fog", "Fog", "fog"];
    if (code >= 51 && code <= 55) return ["Drizzle", "Drizzle", "rain"];
    if (code === 56 || code === 57) return ["Freezing drizzle", "Sleet", "sleet"];
    if (code === 61) return ["Light rain", "Rain", "rain"];
    if (code === 63) return ["Rain", "Rain", "rain"];
    if (code === 65) return ["Heavy rain", "Rain", "rain"];
    if (code === 66 || code === 67) return ["Freezing rain", "Sleet", "sleet"];
    if (code === 71) return ["Light snow", "Snow", "snow"];
    if (code === 75) return ["Heavy snow", "Snow", "snow"];
    if (code >= 71 && code <= 77) return ["Snow", "Snow", "snow"];
    if (code === 80) return ["Light showers", "Showers", "rain"];
    if (code >= 81 && code <= 82) return [code === 82 ? "Heavy showers" : "Showers", "Showers", "rain"];
    if (code === 85 || code === 86) return ["Snow showers", "Snow", "snow"];
    if (code >= 95) return [code === 95 ? "Thunderstorm" : "Thunderstorm, hail", "Storm", "storm"];
    return ["Unknown", "—", "cloud"];
  }

  // Stroke icons on a 24px grid, drawn in the current text colour.
  const CLOUD = "M7 16a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 9a3.5 3.5 0 0 1 0 7z";
  const CLOUD_UP = "M7 13a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 6a3.5 3.5 0 0 1 0 7z";
  const SMALL_CLOUD = "M9 20a3.5 3.5 0 0 1-.5-6.96A4.8 4.8 0 0 1 17.5 13.5a3.25 3.25 0 0 1 0 6.5z";
  const RAYS = "M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4";
  const ICONS: Record<IconName, string> = {
    sun: `<circle cx="12" cy="12" r="4"/><path d="${RAYS}"/>`,
    moon: '<path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z"/>',
    partsun: '<circle cx="8" cy="8" r="3"/><path d="M8 2v1.5M2 8h1.5M3.8 3.8l1 1M12.2 3.8l-1 1"/>'
      + `<path d="${SMALL_CLOUD}"/>`,
    partmoon: '<path d="M13 8.5A5 5 0 0 1 6.5 2a5 5 0 1 0 6.5 6.5z"/>' + `<path d="${SMALL_CLOUD}"/>`,
    cloud: `<path d="${CLOUD}"/>`,
    fog: `<path d="${CLOUD_UP}"/><path d="M5 17h14M7 21h10"/>`,
    rain: `<path d="${CLOUD}"/><path d="M9 19l-1 2M13 19l-1 2M17 19l-1 2"/>`,
    sleet: `<path d="${CLOUD}"/><path d="M9 19l-1 2M17 19l-1 2"/><circle cx="12.5" cy="20" r=".6"/>`,
    snow: `<path d="${CLOUD}"/><circle cx="8.5" cy="20" r=".6"/><circle cx="12.5" cy="20" r=".6"/><circle cx="16.5" cy="20" r=".6"/>`,
    storm: `<path d="${CLOUD_UP}"/><path d="M13 13l-3 4h4l-3 4"/>`,
  };
  const icon = (name: IconName, size: number, color: string, width: number): string =>
    `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="${color}" stroke-width="${width}"`
    + ` stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name]}</svg>`;

  const esc = (s: string): string =>
    s.replace(/[&<>"]/g, ch => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[ch] ?? ch);
  const deg = (t: number | null | undefined): string => t == null ? "–" : `${Math.round(t)}°`;
  const hh = (d: Date): string => `${String(d.getHours()).padStart(2, "0")}:00`;
  const hhmm = (d: Date): string => d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });

  // Design tokens; the page's CSS vars win where they're defined.
  const STYLE = `
    .wx { box-sizing: border-box; font-family: "DejaVu Sans", sans-serif; color: var(--fg, #eef2f5);
      font-variant-numeric: tabular-nums; }
    .wx-muted { color: var(--muted, #8a96a3); }
    .wx-dim { opacity: .5; }
    .wx-cap { display: inline-flex; align-items: center; gap: 6px; height: 100%; white-space: nowrap; }
    .wx-cap .wx-temp { font-size: 18px; font-weight: bold; }
    .wx-cap .wx-cond { font-size: 13px; }
    .wx-hero { width: 368px; display: flex; flex-direction: column; align-items: center; }
    .wx-hero .wx-now { display: flex; align-items: center; gap: 14px; }
    .wx-hero .wx-temp { font-size: 80px; font-weight: bold; line-height: 1; }
    .wx-hero .wx-line { font-size: 15px; color: #c9d1d9; margin-top: 6px; height: 19px; }
    .wx-hero .wx-hours { width: 330px; display: grid; grid-template-columns: repeat(${HOURS}, minmax(0, 1fr));
      gap: 6px; margin-top: 30px; }
    .wx-cell { height: 92px; box-sizing: border-box; padding: 8px 0; border-radius: 12px; background: #11161c;
      display: flex; flex-direction: column; align-items: center; justify-content: space-between; }
    .wx-cell .wx-ct { font-size: 11px; }
    .wx-cell .wx-cv { font-size: 16px; font-weight: bold; }
    .wx-cell .wx-bar { width: 22px; height: 22px; display: flex; align-items: flex-end; }
    .wx-cell .wx-bar div { width: 22px; border-radius: 3px; background: #3a9bdc; }
    .wx-cell .wx-cp { font-size: 11px; color: #c9d1d9; }
    .wx-hero .wx-note { font-size: 13px; color: var(--warn, #f2b84b); margin-top: 16px; height: 16px; }
    .wx-pair { width: 134px; height: 64px; padding: 8px 10px; border-radius: 12px; background: #11161c;
      display: flex; flex-direction: column; justify-content: space-between; }
    .wx-pair .wx-label { font-size: 12px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .wx-pair .wx-temp { font-size: 22px; font-weight: bold; }
    .wx-pair .wx-cond { font-size: 12px; font-weight: normal; }
  `;
  let styled = false;
  function addStyle(): void {
    if (styled) return;
    const s = document.createElement("style");
    s.textContent = STYLE;
    document.head.appendChild(s);
    styled = true;
  }

  async function fetchWeather(c: WeatherSettings): Promise<OpenMeteoForecast> {
    const q = new URLSearchParams({
      latitude: String(c.lat), longitude: String(c.lon), timezone: "auto", forecast_days: "2", timeformat: "unixtime",
      current: "temperature_2m,weather_code,is_day",
      hourly: "temperature_2m,precipitation_probability",
      daily: "temperature_2m_max,temperature_2m_min",
    });
    const r = await fetch(`${API}?${q}`, { cache: "no-store" });
    if (!r.ok) throw new Error(`open-meteo ${r.status}`);
    return await r.json() as OpenMeteoForecast;
  }

  // unixtime keeps hours absolute, so they line up with the kiosk's own clock
  // whatever TZ the container runs in; timezone=auto still sets the day
  // boundaries for the daily high/low.
  const at = (s: number): Date => new Date(s * 1000);

  // Hourly slots from the current hour on.
  function hoursFrom(h: OpenMeteoForecast["hourly"], now: number, n: number): Hour[] {
    const out: Hour[] = [];
    for (let i = 0; i < h.time.length && out.length < n; i++) {
      const time = h.time[i];
      if (time === undefined) continue;
      const t = at(time);
      if (t.getTime() + 3_600_000 <= now) continue;
      out.push({ t, temp: h.temperature_2m[i] ?? null, pop: h.precipitation_probability[i] ?? 0 });
    }
    return out;
  }

  // "Rain until about 18:00" / "Rain from about 15:00", or "".
  function rainNote(h: OpenMeteoForecast["hourly"], now: number): string {
    const hrs = hoursFrom(h, now, NOTE_LOOKAHEAD);
    const first = hrs[0];
    if (!first) return "";
    const wet = (x: Hour): boolean => x.pop >= RAINY_POP;
    if (wet(first)) {
      const dry = hrs.find(x => !wet(x));
      return dry ? `Rain until about ${hh(dry.t)}` : "Rain all day";
    }
    const next = hrs.find(wet);
    return next ? `Rain from about ${hh(next.t)}` : "";
  }

  // Each zone returns an HTML string; mount() only writes it when it changes.
  const ZONES: Record<KioskZone, ZoneRenderer> = {
    hero(_c, data, stale) {
      if (!data) return `<div class="wx wx-hero"><div class="wx-line wx-muted">Loading weather…</div></div>`;
      const now = Date.now();
      const cur = data.current;
      const [label, , ic] = describe(cur.weather_code, cur.is_day === 1);
      const cells = hoursFrom(data.hourly, now, HOURS).map(x => `<div class="wx-cell">
          <div class="wx-ct wx-muted">${hh(x.t)}</div>
          <div class="wx-cv">${deg(x.temp)}</div>
          <div class="wx-bar"><div style="height:${Math.max(2, Math.round(22 * x.pop / 100))}px"></div></div>
          <div class="wx-cp">${x.pop}%</div>
        </div>`).join("");
      const note = stale ? `Weather stale since ${hhmm(stale)}` : rainNote(data.hourly, now);
      return `<div class="wx wx-hero">
        <div class="wx-now${stale ? " wx-dim" : ""}">${icon(ic, 60, "#c9d1d9", 1.5)}<span class="wx-temp">${deg(cur.temperature_2m)}</span></div>
        <div class="wx-line${stale ? " wx-dim" : ""}">${label} · H ${deg(data.daily.temperature_2m_max[0])} L ${deg(data.daily.temperature_2m_min[0])}</div>
        <div class="wx-hours${stale ? " wx-dim" : ""}">${cells}</div>
        <div class="wx-note">${note}</div>
      </div>`;
    },
    cap(_c, data, stale) {
      if (!data) return `<div class="wx wx-cap"></div>`;
      const cur = data.current;
      const [, word, ic] = describe(cur.weather_code, cur.is_day === 1);
      return `<div class="wx wx-cap${stale ? " wx-dim" : ""}">${icon(ic, 22, "#8a96a3", 1.8)}`
        + `<span class="wx-temp">${deg(cur.temperature_2m)}</span><span class="wx-cond wx-muted">${word}</span></div>`;
    },
    pair(c, data, stale) {
      const head = `<div class="wx-label wx-muted">${esc(c.place || "Weather")}</div>`;
      if (!data) return `<div class="wx wx-pair">${head}<div class="wx-temp wx-muted">–</div></div>`;
      const cur = data.current;
      const [, word] = describe(cur.weather_code, cur.is_day === 1);
      return `<div class="wx wx-pair${stale ? " wx-dim" : ""}">${head}`
        + `<div class="wx-temp">${deg(cur.temperature_2m)}<span class="wx-cond wx-muted"> ${word}</span></div></div>`;
    },
  };

  function mount(el: HTMLElement, ctx: KioskTileContext): KioskTileHandle {
    addStyle();
    const render = ZONES[ctx.zone];
    const c = settings(ctx.config);
    let data: OpenMeteoForecast | null = null, lastOk = 0, visible = true, html = "";
    function draw(): void {
      if (!visible) return;
      const stale = lastOk && Date.now() - lastOk > STALE_AFTER_MS ? new Date(lastOk) : null;
      const next = render(c, data, stale);
      if (next !== html) { el.innerHTML = next; html = next; }
    }
    async function refresh(): Promise<void> {
      try {
        data = await fetchWeather(c);
        lastOk = Date.now();
      } catch (e) {
        console.warn("weather fetch failed", e);   // keep showing the last good data
      }
      draw();
    }
    draw();
    void refresh();
    const timers = [setInterval(() => void refresh(), REFRESH_MS), setInterval(draw, 60_000)];
    return {
      refresh() { void refresh(); },
      setVisible(v) { visible = !!v; draw(); },
      unmount() { timers.forEach(clearInterval); el.innerHTML = ""; html = ""; },
    };
  }

  (window.KioskTiles ??= {}).weather = { mount, settings };
})();
