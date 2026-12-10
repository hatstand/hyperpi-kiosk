// EV charger availability tile.
//
// Reads OEVM (github.com/MCRDavid/OEVM), which collects UK operators' open-data feeds
// (required by the Public Charge Point Regulations 2023) and republishes them as static
// files on GitHub Pages: no keys, statuses up to about an hour old. For each site the
// tile reads the daily detail file and the hourly status shard, and combines them the
// way OEVM's own map does. Operator data is used under the Open Government Licence;
// OEVM lists each operator's attribution.
//
// Configuration comes from balena device variables (window.KIOSK_CONFIG):
//
//   KIOSK_EV_SITES  JSON array, nearest first. Each entry:
//     {
//       "name":  "Holloway Rd hub",       // label on screen
//       "oevm":  "0123456789abcdef",      // OEVM location key (its detail file's name),
//                                         // or a list of keys shown as one row
//                                         // (e.g. a street's lamp-post chargers)
//       "evses": ["GB*XYZ*E1"],           // optional; EVSE uids to count; default all
//       "minKw": 50                       // optional; skip slower EVSEs
//     }
//   KIOSK_EV_EVERY_S  how often to check, in seconds (default 900; OEVM updates hourly)
//   KIOSK_EV_OEVM_URL OEVM data folder (default https://mcrdavid.github.io/OEVM/data)
//
// Styles: www/tiles/chargers.css (with css/tokens.css). A page that mounts this
// tile links both. Pi Zero 2: DOM writes only on change.

/** "unk": in service, but whether it's free isn't published (OEVM "working"). */
type EvState = "free" | "busy" | "down" | "unk";

interface EvSite {
  name?: string;
  /** OEVM location keys, summed into one row. */
  oevm: string[];
  evses?: string[];
  minKw?: number;
}

interface EvSummary {
  free: number;
  busy: number;
  down: number;
  unk: number;
  total: number;
  maxKw: number;
  evses: EvState[];
  /** When the statuses were read from the operator's feed (ms), else 0. */
  at: number;
}

interface KioskTileRegistry {
  chargers?: KioskTile & {
    _summarise(site: EvSite, key: string, detail: OevmDetail | undefined, live: OevmLiveShard | undefined): EvSummary;
    _parseSites(raw: string | undefined): EvSite[];
  };
}

(() => {
  // OEVM's statuses are lower case OCPI 2.2.1 values -> what they mean for someone
  // wanting to plug in. null: not built yet or gone, so ignore it.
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

  // OEVM refreshes hourly; after three hours without newer statuses, say so.
  const STALE_MS = 3 * 3600_000;
  // Detail files change once a day; refetch each after six hours.
  const DETAIL_MS = 6 * 3600_000;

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
      const raw = v["oevm"];
      const oevm = (Array.isArray(raw) ? raw as unknown[] : [raw])
        .map(k => str(k)?.toLowerCase())
        .filter((k): k is string => k !== undefined && /^[0-9a-f]{16}$/.test(k));
      if (!oevm.length) {
        console.warn("chargers: skipping a site without a 16-hex-digit oevm key", v);
        continue;
      }
      const site: EvSite = { oevm };
      const name = str(v["name"]), minKw = num(v["minKw"]);
      if (name !== undefined) site.name = name;
      if (minKw !== undefined) site.minKw = minKw;
      const evses = v["evses"];
      if (Array.isArray(evses)) site.evses = evses.filter((x): x is string => typeof x === "string");
      sites.push(site);
    }
    return sites;
  }

  const empty = (): EvSummary => ({ free: 0, busy: 0, down: 0, unk: 0, total: 0, maxKw: 0, evses: [], at: 0 });

  // Peak power of an EVSE in kW, from its connectors.
  function evseKw(evse: OevmEvse): number {
    let kw = 0;
    for (const c of evse.connectors ?? []) if (c.max_kw && c.max_kw > kw) kw = c.max_kw;
    return Math.round(kw);
  }

  // The hourly refresh laid over the detail file, as OEVM's map does
  // (site/assets/js/live.js withLiveStatuses): a refresh counts only when it's newer
  // than the detail file and for the same operator, and EVSEs are matched by position
  // when the lists line up, else by a uid that's unique in both. An EVSE the refresh
  // doesn't list becomes unknown rather than keeping an older status.
  function overlay(key: string, detail: OevmDetail, live: OevmLiveShard | undefined): { evses: OevmEvse[]; at: number } {
    const loc = detail.location;
    const evses = loc?.evses ?? [];
    const at = Date.parse(detail.fetched_at ?? "") || 0;
    const entry = live?.schema_version === 1 && live.locations ? live.locations[key] : undefined;
    const liveAt = Date.parse(entry?.fetched_at ?? "") || 0;
    const operator = loc?.provenance?.source_id;
    if (!entry || !Array.isArray(entry.evses) || detail.sent_copy || liveAt <= at) return { evses, at };
    if (operator && entry.operator !== operator) return { evses, at };
    const fresh = entry.evses;
    const count = (l: OevmEvse[]): Map<string | undefined, number> => {
      const m = new Map<string | undefined, number>();
      for (const e of l) m.set(e.uid, (m.get(e.uid) ?? 0) + 1);
      return m;
    };
    const inDetail = count(evses), inLive = count(fresh);
    const byUid = new Map(fresh.map(e => [e.uid, e]));
    const sameOrder = fresh.length === evses.length && evses.every((e, i) => e.uid === fresh[i]?.uid);
    return {
      evses: evses.map((e, i) => {
        if (e.status === "planned" || e.status === "removed") return e;   // not a charger to count
        const unique = inDetail.get(e.uid) === 1 && inLive.get(e.uid) === 1;
        const read = sameOrder ? fresh[i] : unique ? byUid.get(e.uid) : undefined;
        return { ...e, status: read?.status ?? "unknown" };
      }),
      at: liveAt,
    };
  }

  // One location's chargers, after the site's filters.
  function summarise(site: EvSite, key: string, detail: OevmDetail | undefined, live: OevmLiveShard | undefined): EvSummary {
    const out = empty();
    if (!detail?.location) return out;
    const { evses, at } = overlay(key, detail, live);
    out.at = at;
    const wanted = site.evses && site.evses.length ? new Set(site.evses) : null;
    for (const e of evses) {
      if (wanted && !(e.uid && wanted.has(e.uid))) continue;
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

  // Sum a site's locations into one row; at is the oldest location's read time.
  function merge(parts: readonly EvSummary[]): EvSummary {
    const out = empty();
    for (const r of parts) {
      out.free += r.free; out.busy += r.busy; out.down += r.down; out.unk += r.unk; out.total += r.total;
      out.maxKw = Math.max(out.maxKw, r.maxKw);
      out.evses.push(...r.evses);
      if (r.at && (!out.at || r.at < out.at)) out.at = r.at;
    }
    return out;
  }

  async function getJson<T>(url: string): Promise<T> {
    const r = await fetch(url, { cache: "no-store" });
    if (!r.ok) throw new Error(`${r.status} ${url}`);
    return await r.json() as T;
  }

  const ESC: Readonly<Record<string, string>> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
  const esc = (s: string): string => s.replace(/[&<>"]/g, c => ESC[c] ?? c);
  const hhmm = (t: number): string => new Date(t).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });

  // results[i]: null until site i's first good fetch.
  function render(zone: KioskZone, sites: readonly EvSite[], results: readonly (EvSummary | null)[], now: number): string {
    const known = results.filter((r): r is EvSummary => r !== null);
    const free = known.reduce((n, r) => n + r.free, 0);
    const total = known.reduce((n, r) => n + r.total, 0);
    const staleOnes = known.filter(r => now - r.at > STALE_MS);
    const oldest = staleOnes.length ? Math.min(...staleOnes.map(r => r.at)) : 0;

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
      // When the statuses were read: OEVM refreshes hourly, so this can be an hour old.
      const side = r && r.at ? hhmm(r.at) : r && r.maxKw ? `${r.maxKw} kW` : "";
      return `<div class="row"><span class="name">${esc(s.name || `Site ${i + 1}`)}</span>`
        + `<span class="kw">${side}</span>`
        + `<span class="dots">${dots}</span>${count}</div>`;
    }).join("");
    const foot = oldest ? `<span class="stale">Charger data stale (last ${hhmm(oldest)})</span>` : "";
    return `${rows}<div class="foot">${foot}</div>`;
  }

  interface Poller {
    sites: EvSite[];
    results: (EvSummary | null)[];
    listeners: Set<() => void>;
  }

  // One poller per configuration, shared by every mount, so showing the tile in two
  // zones (say a hero page and a pair cell) doesn't double the fetches.
  const pollers = new Map<string, Poller>();
  const CONFIG_KEYS = ["KIOSK_EV_SITES", "KIOSK_EV_EVERY_S", "KIOSK_EV_OEVM_URL"] as const;

  function poller(config: KioskConfig): Poller {
    const id = CONFIG_KEYS.map(k => config[k] ?? "").join("\u0000");
    const existing = pollers.get(id);
    if (existing) return existing;

    const sites = parseSites(config["KIOSK_EV_SITES"]);
    const base = (config["KIOSK_EV_OEVM_URL"] ?? "https://mcrdavid.github.io/OEVM/data").replace(/\/+$/, "");
    const everyMs = Math.max(60, Number(config["KIOSK_EV_EVERY_S"]) || 900) * 1000;
    const details = new Map<string, { got: number; detail: OevmDetail }>();
    const p: Poller = { sites, results: sites.map(() => null), listeners: new Set() };
    const notify = (): void => p.listeners.forEach(fn => fn());

    // Sites in the same shard share one status file per round.
    async function refresh(): Promise<void> {
      const shards = new Map<string, Promise<OevmLiveShard | undefined>>();
      const shard = (k: string): Promise<OevmLiveShard | undefined> => {
        let s = shards.get(k);
        if (!s) {
          s = getJson<OevmLiveShard>(`${base}/live/${k}.json`).catch((e: unknown) => {
            console.warn("chargers: status file failed", k, e);   // fall back to the detail file
            return undefined;
          });
          shards.set(k, s);
        }
        return s;
      };
      await Promise.all(sites.map(async (s, i) => {
        try {
          const parts = await Promise.all(s.oevm.map(async key => {
            const k = key.slice(0, 2);
            let d = details.get(key);
            if (!d || Date.now() - d.got > DETAIL_MS) {
              d = { got: Date.now(), detail: await getJson<OevmDetail>(`${base}/loc/${k}/${key}.json`) };
              details.set(key, d);
            }
            return summarise(s, key, d.detail, await shard(k));
          }));
          p.results[i] = merge(parts);
        } catch (e) {
          console.warn("chargers: fetch failed", s.name ?? s.oevm.join(","), e);   // keep the previous answer
        }
      }));
      notify();
    }

    if (sites.length) {
      void refresh();
      setInterval(() => void refresh(), everyMs);
      setInterval(notify, 60_000);   // flips to "stale" without a fetch
    }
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

  (window.KioskTiles ??= {}).chargers = { ...tile, _summarise: summarise, _parseSites: parseSites };
})();
