// EV charger availability tile.
//
// Three kinds of source, mixed freely in one list:
//  - OCPI 2.2.1 open-data feeds, which the Public Charge Point Regulations 2023
//    require UK operators to publish for free. Each site is fetched with OCPI's
//    "get one Location" call ({locations_url}/{location_id}), not a whole network.
//  - OEVM (github.com/MCRDavid/OEVM), which collects those feeds for ~50 UK
//    operators and republishes statuses hourly as static files: no keys, but up to
//    about an hour old. Operator data is used under the Open Government Licence.
//  - Google Places (New) evChargeOptions, for networks with no usable feed (Source
//    London / TotalEnergies). It's billed per call, so it's polled slowly, inside a
//    monthly budget, and only during waking hours.
//
// Configuration comes from balena device variables (window.KIOSK_CONFIG), never
// from the repo, because feed keys are personal:
//
//   KIOSK_EV_SITES  JSON array, nearest first. Each entry is either OCPI:
//     {
//       "name":  "Holloway Rd hub",                        // label on screen
//       "url":   "https://example.cpo/ocpi/2.2.1/locations/GB-XYZ-123",
//       "token": "abc123",                                  // optional; sent as "Authorization: Token abc123"
//       "evses": ["GB*XYZ*E1", "GB*XYZ*E2"],                // optional; uid or evse_id; default all
//       "minKw": 50                                         // optional; skip slower EVSEs
//     }
//   or Google Places:
//     { "name": "Source London, Ellington St", "placeId": "ChIJ…", "minKw": 0 }
//   or OEVM, by the location key of its detail file (data/loc/<2>/<key>.json):
//     { "name": "Holloway Rd hub", "oevm": "0123456789abcdef", "minKw": 50 }
//
//   KIOSK_EV_EVERY_S          OCPI poll interval in seconds (default 120)
//   KIOSK_EV_OEVM_EVERY_S     OEVM poll interval in seconds (default 900; it updates hourly)
//   KIOSK_EV_OEVM_URL         OEVM data folder (default https://mcrdavid.github.io/OEVM/data)
//   KIOSK_EV_GOOGLE_KEY       Places API key (restrict it to the Places API)
//   KIOSK_EV_GOOGLE_BUDGET    Places calls per month across all Google sites (default
//                             950, just under the 1,000 free Enterprise + Atmosphere calls)
//   KIOSK_EV_GOOGLE_HOURS     local hours to poll Google, "start-end" (default "7-23")
//
// Styles: www/tiles/chargers.css (with css/tokens.css). A page that mounts this
// tile links both. Pi Zero 2: DOM writes only on change.

/** "unk": in service, but whether it's free isn't published (OEVM "working"). */
type EvState = "free" | "busy" | "down" | "unk";

interface EvSite {
  name?: string;
  url?: string;
  token?: string;
  evses?: string[];
  minKw?: number;
  placeId?: string;
  oevm?: string;
}

interface EvSummary {
  free: number;
  busy: number;
  down: number;
  unk: number;
  total: number;
  maxKw: number;
  evses: EvState[];
  /** Google and OEVM: when the availability was read upstream (ms), else 0. */
  at: number;
  /** Google only: connectors with no live data. */
  unknown: number;
}

interface EvResult extends EvSummary {
  /** When this site was last fetched successfully (ms). */
  ok: number;
  /** How old ok may get before the data counts as stale. */
  staleMs: number;
}

interface KioskTileRegistry {
  chargers?: KioskTile & {
    _summarise(site: EvSite, loc: OcpiLocation | undefined): EvSummary;
    _summariseGoogle(site: EvSite, place: PlacesPlace | undefined): EvSummary;
    _googleEveryMs(config: KioskConfig, nGoogle: number): number;
    _summariseOevm(site: EvSite, detail: OevmDetail | undefined, live: OevmLiveShard | undefined): EvSummary;
  };
}

(() => {
  // OCPI 2.2.1 EVSE status -> what it means for someone wanting to plug in.
  // null: not built yet or gone, so ignore it.
  const STATE: Readonly<Record<string, EvState | null>> = {
    AVAILABLE: "free",
    CHARGING: "busy",
    BLOCKED: "busy",
    RESERVED: "busy",
    OUTOFORDER: "down",
    INOPERATIVE: "down",
    UNKNOWN: "down",
    WORKING: "unk",
    PLANNED: null,
    REMOVED: null,
  };

  const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null;
  const str = (v: unknown): string | undefined => (typeof v === "string" && v ? v : undefined);
  const num = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);

  function parseSites(raw: string | undefined): EvSite[] {
    if (!raw) return [];
    let list: unknown;
    try {
      list = JSON.parse(raw);
    } catch (e) {
      console.warn("chargers: KIOSK_EV_SITES is not valid JSON", e);
      return [];
    }
    if (!Array.isArray(list)) return [];
    const sites: EvSite[] = [];
    for (const v of list as unknown[]) {
      if (!isObj(v)) continue;
      const site: EvSite = {};
      const name = str(v["name"]), url = str(v["url"]), token = str(v["token"]);
      const placeId = str(v["placeId"]), minKw = num(v["minKw"]);
      const oevm = str(v["oevm"])?.toLowerCase();
      if (oevm !== undefined && /^[0-9a-f]{16}$/.test(oevm)) site.oevm = oevm;
      if (name !== undefined) site.name = name;
      if (url !== undefined) site.url = url;
      if (token !== undefined) site.token = token;
      if (placeId !== undefined) site.placeId = placeId;
      if (minKw !== undefined) site.minKw = minKw;
      const evses = v["evses"];
      if (Array.isArray(evses)) site.evses = evses.filter((x): x is string => typeof x === "string");
      if (site.url || site.placeId || site.oevm) sites.push(site);
    }
    return sites;
  }

  const empty = (): EvSummary => ({ free: 0, busy: 0, down: 0, unk: 0, total: 0, maxKw: 0, evses: [], at: 0, unknown: 0 });

  // Peak power of an EVSE in kW, from its connectors.
  function evseKw(evse: OcpiEvse): number {
    let w = 0;
    for (const c of evse.connectors ?? []) {
      const p = c.max_electric_power
        || (c.max_kw ? c.max_kw * 1000 : 0)
        || (c.max_voltage && c.max_amperage
          ? c.max_voltage * c.max_amperage * (c.power_type === "AC_3_PHASE" ? 3 : 1)   // OCPI voltage is line-to-neutral
          : 0);
      if (p > w) w = p;
    }
    return Math.round(w / 1000);
  }

  // Summarise one OCPI Location for the site's filter.
  function summarise(site: EvSite, loc: OcpiLocation | undefined): EvSummary {
    const wanted = site.evses && site.evses.length ? new Set(site.evses) : null;
    const out = empty();
    for (const e of loc?.evses ?? []) {
      if (wanted && !(e.uid && wanted.has(e.uid)) && !(e.evse_id && wanted.has(e.evse_id))) continue;
      const kw = evseKw(e);
      if (site.minKw && kw && kw < site.minKw) continue;
      const state = STATE[String(e.status || "UNKNOWN").toUpperCase().replace(/_/g, "")];
      if (state === null) continue;
      const s: EvState = state ?? "down";
      out[s]++;
      out.total++;
      if (kw > out.maxKw) out.maxKw = kw;
      out.evses.push(s);
    }
    return out;
  }

  // Summarise a Google Places evChargeOptions. Places counts connectors, not EVSEs,
  // so a twin-cable charger counts twice.
  function summariseGoogle(site: EvSite, place: PlacesPlace | undefined): EvSummary {
    const out = empty();
    for (const a of place?.evChargeOptions?.connectorAggregation ?? []) {
      const kw = Math.round(a.maxChargeRateKw ?? 0);
      if (site.minKw && kw && kw < site.minKw) continue;
      const n = a.count ?? 0;
      if (a.availableCount === undefined && a.outOfServiceCount === undefined) {
        out.unknown += n;     // no live data for this group
        continue;
      }
      const free = Math.min(n, a.availableCount ?? 0);
      const down = Math.min(n - free, a.outOfServiceCount ?? 0);
      out.free += free; out.down += down; out.busy += n - free - down; out.total += n;
      for (let i = 0; i < n; i++) out.evses.push(i < free ? "free" : i < free + down ? "down" : "busy");
      if (kw > out.maxKw) out.maxKw = kw;
      const t = Date.parse(a.availabilityLastUpdateTime ?? "");
      if (t > out.at) out.at = t;
    }
    return out;
  }

  // An OEVM detail file with the hourly status refresh laid over it, the way OEVM's own
  // map does (site/assets/js/live.js withLiveStatuses): a refresh counts only when it's
  // newer than the detail file and for the same operator, and EVSEs are matched by
  // position when the lists line up, else by a uid that's unique in both. at is when the
  // statuses were read from the operator's feed.
  function summariseOevm(site: EvSite, detail: OevmDetail | undefined, live: OevmLiveShard | undefined): EvSummary {
    const loc = detail?.location;
    if (!loc) return empty();
    let evses: OcpiEvse[] = loc.evses ?? [];
    let at = Date.parse(detail.fetched_at ?? "") || 0;
    const entry = site.oevm && live?.schema_version === 1 && live.locations ? live.locations[site.oevm] : undefined;
    const liveAt = Date.parse(entry?.fetched_at ?? "") || 0;
    const sameOperator = !loc.provenance?.source_id || entry?.operator === loc.provenance.source_id;
    if (entry && Array.isArray(entry.evses) && !detail.sent_copy && liveAt > at && sameOperator) {
      const fresh = entry.evses;
      const count = (l: { uid?: string }[]): Map<string | undefined, number> => {
        const m = new Map<string | undefined, number>();
        for (const e of l) m.set(e.uid, (m.get(e.uid) ?? 0) + 1);
        return m;
      };
      const inDetail = count(evses), inLive = count(fresh);
      const byUid = new Map(fresh.map(e => [e.uid, e]));
      const sameOrder = fresh.length === evses.length && evses.every((e, i) => e.uid === fresh[i]?.uid);
      evses = evses.map((e, i) => {
        const unique = inDetail.get(e.uid) === 1 && inLive.get(e.uid) === 1;
        const read = sameOrder ? fresh[i] : unique ? byUid.get(e.uid) : undefined;
        return { ...e, status: read?.status ?? "unknown" };
      });
      at = liveAt;
    }
    const out = summarise(site, { evses });
    out.at = at;
    return out;
  }

  async function getJson<T>(url: string): Promise<T> {
    const r = await fetch(url, { cache: "no-store" });
    if (!r.ok) throw new Error(`${r.status} ${url}`);
    return await r.json() as T;
  }

  async function fetchGoogle(site: EvSite & { placeId: string }, key: string): Promise<PlacesPlace> {
    const r = await fetch(`https://places.googleapis.com/v1/places/${encodeURIComponent(site.placeId)}`, {
      headers: { "X-Goog-Api-Key": key, "X-Goog-FieldMask": "evChargeOptions" },
      cache: "no-store",
    });
    if (!r.ok) throw new Error(`${r.status} Places ${site.placeId}`);
    return await r.json() as PlacesPlace;
  }

  function hours(config: KioskConfig): [number, number] {
    const m = /^(\d{1,2})-(\d{1,2})$/.exec(String(config["KIOSK_EV_GOOGLE_HOURS"] ?? "7-23").trim());
    return m ? [Number(m[1]) % 24, Number(m[2]) % 24] : [7, 23];
  }

  /** Hours a day that Google is polled (a range like "0-0" means all day). */
  function activeHours(config: KioskConfig): number {
    const [h0, h1] = hours(config);
    return (h1 - h0 + 24) % 24 || 24;
  }

  function inHours(config: KioskConfig, d: Date): boolean {
    const [h0, h1] = hours(config);
    const h = d.getHours();
    return h0 <= h1 ? h >= h0 && h < h1 : h >= h0 || h < h1;
  }

  // Milliseconds between Places calls for one site, spreading the monthly budget
  // over the polling hours. 2 sites, 950 calls, 16 h/day: about every 63 minutes.
  function googleEveryMs(config: KioskConfig, nGoogle: number): number {
    const budget = Number(config["KIOSK_EV_GOOGLE_BUDGET"]) || 950;
    const activeMs = 31 * activeHours(config) * 3600_000;
    return Math.max(10 * 60_000, Math.ceil(activeMs * Math.max(1, nGoogle) / budget));
  }

  async function fetchSite(site: EvSite & { url: string }): Promise<OcpiLocation | undefined> {
    const headers: Record<string, string> = { Accept: "application/json" };
    if (site.token) headers["Authorization"] = "Token " + site.token;
    const r = await fetch(site.url, { headers, cache: "no-store" });
    if (!r.ok) throw new Error(`${r.status} ${site.url}`);
    const body = await r.json() as unknown;
    // OCPI wraps payloads as { data, status_code, ... }; some open-data feeds don't.
    const loc = isObj(body) && "data" in body ? (body as OcpiEnvelope<unknown>).data : body;
    const one = Array.isArray(loc) ? loc[0] as unknown : loc;
    return isObj(one) ? one as OcpiLocation : undefined;
  }

  const ESC: Readonly<Record<string, string>> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
  const esc = (s: string): string => s.replace(/[&<>"]/g, c => ESC[c] ?? c);
  const hhmm = (t: number): string => new Date(t).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });

  // results[i]: null until site i's first good fetch.
  function render(zone: KioskZone, sites: readonly EvSite[], results: readonly (EvResult | null)[], now: number): string {
    const known = results.filter((r): r is EvResult => r !== null);
    const free = known.reduce((n, r) => n + r.free, 0);
    const total = known.reduce((n, r) => n + r.total, 0);
    const staleOnes = known.filter(r => now - r.ok > r.staleMs);
    const oldest = staleOnes.length ? Math.min(...staleOnes.map(r => r.ok)) : 0;

    if (!sites.length) {
      return `<div class="label muted">Set KIOSK_EV_SITES</div>`;
    }
    const staleText = oldest ? `stale · ${hhmm(oldest)}` : "";

    if (zone === "cap") {
      const sub = !known.length ? "loading…" : `${free} of ${total} free`;
      return `<div class="title">Chargers</div>`
        + `<div class="label ${oldest ? "stale" : "muted"}">${oldest ? staleText : sub}</div>`;
    }

    if (zone === "pair") {
      // "Chargers nearby" / "3 of 4 free"; the label turns into a stale warning.
      const value = known.length ? `${free}<small> of ${total} free</small>`
        : `<small>loading…</small>`;
      return `<div class="label ${oldest ? "stale" : "muted"}">${oldest ? "Chargers " + staleText : "Chargers nearby"}</div>`
        + `<div class="big">${value}</div>`;
    }

    // hero: one row per site, up to four.
    const rows = sites.slice(0, 4).map((s, i) => {
      const r = results[i] ?? null;
      const dots = r ? r.evses.slice(0, 8).map(st => `<span class="dot ${st}"></span>`).join("") : "";
      const count = r && r.total ? `<span class="count">${r.free}<small>/${r.total}</small></span>`
        : `<span class="count muted">–</span>`;
      // Slow (Google) sites show when the data is from, since it can be an hour old.
      const side = r && r.at && r.staleMs > 10 * 60_000 ? hhmm(r.at) : r && r.maxKw ? `${r.maxKw} kW` : "";
      return `<div class="row"><span class="name">${esc(s.name || `Site ${i + 1}`)}</span>`
        + `<span class="kw">${side}</span>`
        + `<span class="dots">${dots}</span>${count}</div>`;
    }).join("");
    const foot = oldest ? `<span class="stale">Charger data stale (last ${hhmm(oldest)})</span>` : "";
    return `${rows}<div class="foot">${foot}</div>`;
  }

  interface Poller {
    sites: EvSite[];
    results: (EvResult | null)[];
    listeners: Set<() => void>;
  }

  // One poller per configuration, shared by every mount, so showing the tile in
  // two zones (say a hero page and a pair cell) doesn't double the Places bill.
  const pollers = new Map<string, Poller>();
  const CONFIG_KEYS = ["KIOSK_EV_SITES", "KIOSK_EV_EVERY_S", "KIOSK_EV_GOOGLE_KEY", "KIOSK_EV_GOOGLE_BUDGET", "KIOSK_EV_GOOGLE_HOURS"] as const;

  function poller(config: KioskConfig): Poller {
    const id = CONFIG_KEYS.map(k => config[k] ?? "").join("\u0000");
    const existing = pollers.get(id);
    if (existing) return existing;

    const key = config["KIOSK_EV_GOOGLE_KEY"];
    const all = parseSites(config["KIOSK_EV_SITES"]);
    const sites = all.filter(s => !s.placeId || key);
    const oevmBase = (config["KIOSK_EV_OEVM_URL"] ?? "https://mcrdavid.github.io/OEVM/data").replace(/\/+$/, "");
    const oevmMs = Math.max(60, Number(config["KIOSK_EV_OEVM_EVERY_S"]) || 900) * 1000;
    // Detail files change once a day; keep each for six hours.
    const details = new Map<string, { at: number; detail: OevmDetail }>();
    if (sites.length < all.length) console.warn("chargers: Google sites skipped, KIOSK_EV_GOOGLE_KEY not set");
    const ocpiMs = Math.max(30, Number(config["KIOSK_EV_EVERY_S"]) || 120) * 1000;
    const nGoogle = sites.filter(s => s.placeId).length;
    const googleMs = googleEveryMs(config, nGoogle);
    const offHoursMs = (24 - activeHours(config)) * 3600_000;   // overnight gap isn't "stale"
    const p: Poller = { sites, results: sites.map(() => null), listeners: new Set() };
    const notify = (): void => p.listeners.forEach(fn => fn());

    async function refresh(i: number): Promise<void> {
      const s = sites[i];
      if (!s) return;
      try {
        let sum: EvSummary;
        let staleMs: number;
        if (s.oevm) {
          const shard = s.oevm.slice(0, 2);
          let d = details.get(s.oevm);
          if (!d || Date.now() - d.at > 6 * 3600_000) {
            d = { at: Date.now(), detail: await getJson<OevmDetail>(`${oevmBase}/loc/${shard}/${s.oevm}.json`) };
            details.set(s.oevm, d);
          }
          sum = summariseOevm(s, d.detail, await getJson<OevmLiveShard>(`${oevmBase}/live/${shard}.json`));
          // Stale by the data's own age: OEVM refreshes hourly, so allow three hours.
          p.results[i] = { ...sum, ok: sum.at || Date.now(), staleMs: 3 * 3600_000 };
          notify();
          return;
        } else if (s.placeId && key) {
          sum = summariseGoogle(s, await fetchGoogle({ ...s, placeId: s.placeId }, key));
          staleMs = 2.5 * googleMs + offHoursMs;
        } else if (s.url) {
          sum = summarise(s, await fetchSite({ ...s, url: s.url }));
          staleMs = Math.max(10 * 60_000, 2.5 * ocpiMs);
        } else {
          return;
        }
        p.results[i] = { ...sum, ok: Date.now(), staleMs };
      } catch (e) {
        console.warn("chargers: fetch failed", s.name ?? s.url ?? s.placeId ?? s.oevm, e);   // keep the previous answer
      }
      notify();
    }

    let g = 0;
    sites.forEach((s, i) => {
      void refresh(i);   // once at start, so a restart shows something straight away
      if (!s.placeId) {
        setInterval(() => void refresh(i), s.oevm ? oevmMs : ocpiMs);
      } else {
        // Budgeted interval, waking hours only, staggered so calls don't bunch up.
        setTimeout(() => setInterval(() => { if (inHours(config, new Date())) void refresh(i); }, googleMs),
          (googleMs / nGoogle) * g++);
      }
    });
    if (sites.length) setInterval(notify, 60_000);   // flips to "stale" without a fetch
    pollers.set(id, p);
    return p;
  }

  const tile: KioskTile = {
    mount(el, ctx) {
      el.classList.add("chargers-tile", "z-" + ctx.zone);
      const p = poller(ctx.config);
      let visible = true;
      let html = "";

      const paint = (): void => {
        if (!visible) return;
        const next = render(ctx.zone, p.sites, p.results, Date.now());
        if (next !== html) { el.innerHTML = next; html = next; }   // touch the DOM only on change
      };
      p.listeners.add(paint);
      paint();
      return {
        setVisible(v) { visible = v; if (visible) { html = ""; paint(); } },
        unmount() { p.listeners.delete(paint); },
      };
    },
  };

  (window.KioskTiles ??= {}).chargers = { ...tile, _summarise: summarise, _summariseGoogle: summariseGoogle, _googleEveryMs: googleEveryMs, _summariseOevm: summariseOevm };
})();
