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
//   pair  140x84 cell: label + temperature and condition
//   caption  one short line: the rain note, else temperature and condition
// mount returns { setVisible(bool), refresh(), unmount() }.
// Styles: www/tiles/weather.css (scoped under .weather-tile and .z-<zone>).
//
// Location: KIOSK_WEATHER_PLACE (balena env var, passed through config.js), a
// place name such as "Islington" or "Islington, GB". It's looked up once with
// Open-Meteo's geocoding API and cached in localStorage; unset means London.
interface WeatherSettings {
  /** Label for the place: the first part of KIOSK_WEATHER_PLACE, or "London". */
  place: string;
  /** KIOSK_WEATHER_PLACE, trimmed, or null when unset. */
  query: string | null;
  /** Temperatures in the kiosk's KIOSK_UNITS. */
  units: KioskUnitFormatter;
}

interface KioskTileRegistry {
  weather?: KioskTile & { settings(cfg?: KioskConfig): WeatherSettings };
}

(() => {
  type IconName = "sun" | "moon" | "partsun" | "partmoon" | "cloud" | "fog" | "rain" | "sleet" | "snow" | "storm";
  /** [full label, one word, icon] */
  type Description = readonly [string, string, IconName];
  interface Hour { t: Date; temp: number | null; pop: number }
  interface Located { lat: number; lon: number; issue: KioskIssueInput | null }
  /** data is null until the first forecast arrives; failing says the last attempt failed. */
  type ZoneRenderer = (c: WeatherSettings, data: OpenMeteoForecast | null, stale: Date | null, failing: boolean) => string;

  const API = "https://api.open-meteo.com/v1/forecast";
  const GEO_API = "https://geocoding-api.open-meteo.com/v1/search";
  const GEO_CACHE_PREFIX = "kiosk.weather.geo:";
  const REFRESH_MS = 10 * 60_000;
  const RETRY_MS = 60_000;          // after a failed fetch, try again this soon
  const FETCH_TIMEOUT_MS = 30_000;  // a request that hangs longer counts as failed
  const STALE_AFTER_MS = 45 * 60_000;
  const HOURS = 4;            // hourly cells on the hero (weather.css lays out 4)
  const BAR_PX = 22;          // rain bar box height, as in weather.css
  const RAINY_POP = 50;       // % chance that counts as "rain" for the note
  const NOTE_LOOKAHEAD = 12;  // hours the rain note looks ahead

  const LONDON = { lat: 51.5074, lon: -0.1278 } as const;

  function settings(cfg: KioskConfig = window.KIOSK_CONFIG ?? {}): WeatherSettings {
    const query = cfg["KIOSK_WEATHER_PLACE"]?.trim() || null;
    return { query, place: query ? (query.split(",")[0] ?? query).trim() : "London", units: window.KioskUnits.of(cfg) };
  }

  // --- Geocoding: place name -> coordinates, once per name -------------------
  const located = new Map<string, Promise<Located>>();

  const describePlace = (g: OpenMeteoPlace): string =>
    [g.name, g.admin1, g.country_code].filter(Boolean).join(", ");

  /** "Islington, GB" -> results named Islington whose country or region matches every qualifier. */
  function matching(results: readonly OpenMeteoPlace[], qualifiers: readonly string[]): OpenMeteoPlace[] {
    return results.filter(g => qualifiers.every(q => {
      const fields = [g.country_code, g.country, g.admin1, g.admin2, g.admin3, g.admin4];
      return fields.some(f => f?.toLowerCase() === q);
    }));
  }

  async function geocode(query: string): Promise<Located> {
    const cached = localStorage.getItem(GEO_CACHE_PREFIX + query);
    if (cached) {
      try {
        const { lat, lon } = JSON.parse(cached) as { lat: number; lon: number };
        if (Number.isFinite(lat) && Number.isFinite(lon)) return { lat, lon, issue: null };
      } catch { /* fall through and look it up again */ }
    }
    const [name = "", ...rest] = query.split(",").map(p => p.trim());
    const qualifiers = rest.filter(Boolean).map(q => q.toLowerCase());
    const q = new URLSearchParams({ name, count: "100", language: "en", format: "json" });
    const r = await fetch(`${GEO_API}?${q}`, { cache: "no-store", signal: AbortSignal.timeout(FETCH_TIMEOUT_MS) });
    if (!r.ok) throw new Error(`geocoding ${r.status}`);
    const found = matching((await r.json() as OpenMeteoGeocoding).results ?? [], qualifiers);
    const fix: KioskFix = {
      kind: "text",
      text: "Set KIOSK_WEATHER_PLACE in balena to a town or district, adding the country or region "
        + "if the name is common, e.g. \"Islington, GB\" or \"Richmond, England\".",
    };
    const [best, ...others] = found;
    if (!best) {
      return { ...LONDON, issue: {
        code: "unknown_place", severity: "needs_you", title: "Weather place not found",
        detail: `No place matches KIOSK_WEATHER_PLACE "${query}", so the tile shows London.`, fix,
      } };
    }
    // Ambiguous when another match is a real alternative (at least a tenth the size),
    // not a hamlet that shares a city's name.
    if (others.some(g => (g.population ?? 0) * 10 >= (best.population ?? 0))) {
      const options = found.slice(0, 3).map(describePlace).join("; ");
      return { lat: best.latitude, lon: best.longitude, issue: {
        code: "ambiguous_place", severity: "needs_you", title: "Weather place is ambiguous",
        detail: `KIOSK_WEATHER_PLACE "${query}" matches several places (${options}). Showing ${describePlace(best)}.`, fix,
      } };
    }
    localStorage.setItem(GEO_CACHE_PREFIX + query, JSON.stringify({ lat: best.latitude, lon: best.longitude }));
    return { lat: best.latitude, lon: best.longitude, issue: null };
  }

  /** Coordinates for the configured place, looked up at most once per page (retried after a failure). */
  function locate(c: WeatherSettings): Promise<Located> {
    if (!c.query) return Promise.resolve({ ...LONDON, issue: null });
    let p = located.get(c.query);
    if (!p) {
      p = geocode(c.query);
      located.set(c.query, p);
      const key = c.query;
      p.then(l => health()?.issues(l.issue ? [l.issue] : []), () => located.delete(key));
    }
    return p;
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
  // Colour comes from CSS (currentColor), size and stroke from the zone.
  const icon = (name: IconName, size: number, width: number): string =>
    `<svg class="icon" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${width}"`
    + ` stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name]}</svg>`;

  const esc = (s: string): string =>
    s.replace(/[&<>"]/g, ch => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[ch] ?? ch);
  const deg = (t: number | null | undefined, c: WeatherSettings): string => t == null ? "–" : `${c.units.temp(t)}°`;
  const hh = (d: Date): string => `${String(d.getHours()).padStart(2, "0")}:00`;
  const hhmm = (d: Date): string => d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });

  async function fetchWeather(where: Located): Promise<OpenMeteoForecast> {
    const q = new URLSearchParams({
      latitude: String(where.lat), longitude: String(where.lon), timezone: "auto", forecast_days: "2", timeformat: "unixtime",
      current: "temperature_2m,weather_code,is_day",
      hourly: "temperature_2m,precipitation_probability",
      daily: "temperature_2m_max,temperature_2m_min",
    });
    const r = await fetch(`${API}?${q}`, { cache: "no-store", signal: AbortSignal.timeout(FETCH_TIMEOUT_MS) });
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
    hero(c, data, stale, failing) {
      if (!data) return `<div class="line muted">${failing ? "Weather unavailable, retrying…" : "Loading weather…"}</div>`;
      const now = Date.now();
      const cur = data.current;
      const [label, , ic] = describe(cur.weather_code, cur.is_day === 1);
      const cells = hoursFrom(data.hourly, now, HOURS).map(x => `<div class="cell">
          <div class="time muted">${hh(x.t)}</div>
          <div class="value">${deg(x.temp, c)}</div>
          <div class="bar"><div class="bar-fill" data-pop="${x.pop}"></div></div>
          <div class="pop">${x.pop}%</div>
        </div>`).join("");
      const note = stale ? `Weather stale since ${hhmm(stale)}` : rainNote(data.hourly, now);
      const dim = stale ? " dim" : "";
      return `<div class="now${dim}">${icon(ic, 72, 1.5)}<span class="temp">${deg(cur.temperature_2m, c)}</span></div>
        <div class="line${dim}">${label} · H ${deg(data.daily.temperature_2m_max[0], c)} L ${deg(data.daily.temperature_2m_min[0], c)}</div>
        <div class="hours${dim}">${cells}</div>
        <div class="note">${note}</div>`;
    },
    cap(c, data, stale) {
      if (!data) return "";
      const cur = data.current;
      const [, , ic] = describe(cur.weather_code, cur.is_day === 1);
      // Icon and temperature only: the condition word is too small to read at a glance.
      return `<span class="glance${stale ? " dim" : ""}">${icon(ic, 30, 2)}`
        + `<span class="temp">${deg(cur.temperature_2m, c)}</span></span>`;
    },
    caption(c, data, stale) {
      if (!data) return "";
      if (stale) return `<span class="note">Weather stale since ${hhmm(stale)}</span>`;
      const note = rainNote(data.hourly, Date.now());
      if (note) return `<span class="note">${note}</span>`;
      const [label] = describe(data.current.weather_code, data.current.is_day === 1);
      return `${deg(data.current.temperature_2m, c)} ${label}`;
    },
    pair(c, data, stale) {
      const head = `<div class="label">${esc(c.place || "Weather")}</div>`;
      if (!data) return `${head}<div class="temp muted">–</div>`;
      const cur = data.current;
      const [, word] = describe(cur.weather_code, cur.is_day === 1);
      return `${head}<div class="temp${stale ? " dim" : ""}">${deg(cur.temperature_2m, c)}<span class="cond"> ${word}</span></div>`;
    },
  };

  // One reporter for the weather source, shared by every mounted zone.
  let reporter: KioskHealthReporter | undefined;
  function health(): KioskHealthReporter | undefined {
    reporter ??= window.KioskHealth?.source({ source: "weather", label: "Weather", staleAfterMs: 3 * REFRESH_MS });
    return reporter;
  }

  // --- One forecast per place, shared by every mounted zone --------------------
  // The Home cap mounts at boot and the Weather page's hero only when its page first
  // comes near, so the hero draws the cap's forecast straight away instead of
  // starting its own fetch, and both go stale (or recover) together.
  interface Poller {
    data: OpenMeteoForecast | null;
    lastOk: number;
    failing: boolean;
    busy: boolean;
    timer: number | undefined;
    readonly listeners: Set<() => void>;
  }
  const pollers = new Map<string, Poller>();

  function poller(c: WeatherSettings): Poller {
    const key = c.query ?? "";
    let p = pollers.get(key);
    if (!p) pollers.set(key, p = { data: null, lastOk: 0, failing: false, busy: false, timer: undefined, listeners: new Set() });
    return p;
  }

  /** Fetch now (unless a fetch is already running), then again in REFRESH_MS, or RETRY_MS after a failure. */
  async function load(p: Poller, c: WeatherSettings): Promise<void> {
    if (p.busy) return;
    p.busy = true;
    clearTimeout(p.timer);
    let next = REFRESH_MS;
    try {
      p.data = await fetchWeather(await locate(c));
      p.lastOk = Date.now();
      p.failing = false;
      health()?.ok();
    } catch (e: unknown) {
      console.warn("weather fetch failed", e);   // keep showing the last good data
      health()?.failed(e instanceof Error && /^(open-meteo|geocoding) \d+$/.test(e.message) ? e.message : "Open-Meteo unreachable");
      p.failing = true;
      next = RETRY_MS;
    } finally {
      p.busy = false;
    }
    if (p.listeners.size > 0) p.timer = setTimeout(() => void load(p, c), next);
    p.listeners.forEach(fn => fn());
  }

  function mount(el: HTMLElement, ctx: KioskTileContext): KioskTileHandle {
    el.classList.add("weather-tile", "z-" + ctx.zone);
    const render = ZONES[ctx.zone];
    const c = settings(ctx.config);
    const p = poller(c);
    let visible = true, html = "";
    function draw(): void {
      if (!visible) return;
      const stale = p.lastOk && Date.now() - p.lastOk > STALE_AFTER_MS ? new Date(p.lastOk) : null;
      const next = render(c, p.data, stale, p.failing);
      if (next === html) return;
      el.innerHTML = next;
      html = next;
      // Rain bars: one computed height each (bar box is BAR_PX tall).
      el.querySelectorAll<HTMLElement>(".bar-fill").forEach(bar => {
        const pop = Number(bar.dataset["pop"] ?? 0);
        bar.style.height = `${Math.max(2, Math.round(BAR_PX * pop / 100))}px`;
      });
    }
    const first = p.listeners.size === 0;
    p.listeners.add(draw);
    draw();
    if (first || !p.data) void load(p, c);
    const ticker = setInterval(draw, 60_000);   // flips to "stale" without a fetch
    return {
      refresh() { void load(p, c); },
      setVisible(v) { visible = !!v; draw(); },
      unmount() {
        clearInterval(ticker);
        p.listeners.delete(draw);
        if (p.listeners.size === 0) clearTimeout(p.timer);
        el.innerHTML = "";
        html = "";
      },
    };
  }

  (window.KioskTiles ??= {}).weather = { mount, settings };
})();
