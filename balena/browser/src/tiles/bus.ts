// 153 bus tile: the next buses both ways from the stops at the end of the road,
// from TfL's unified API (no key needed). Moved here from the old single-page
// dashboard so the pager can show it on Home and Travel.
//
// Each direction lists stops in order of preference. A stop with an active TfL
// "Closure" disruption is skipped, so the tile switches back to Ellington Street
// by itself when it reopens.
//
// Zones:
//   hero  both directions as two cells. Home's form: route and destination, "then
//         9, 15 min", and the next bus in big minutes on the right. With
//         el.dataset.variant = "detail" (Travel): the stop in use and three times.
//   pair  one cell for the first direction: "153 Finsbury Park" over "3 min · 9".
//   cap   one line: "153  3 · 1 min".
// mount returns { setVisible(bool), refresh(), unmount() }. Every mounted zone
// shares one poller. Reports health as source "bus".
//
// Config (window.KIOSK_CONFIG): KIOSK_TFL_APP_KEY, optional, as for the tube tile.
// Styles: www/tiles/bus.css. Pi Zero 2: DOM writes only on change.
(() => {
  interface Stop { readonly id: string; readonly name: string }
  interface Direction { readonly to: string; readonly short: string; readonly stops: readonly [Stop, ...Stop[]] }

  const LINE = "153";
  const DIRECTIONS: readonly Direction[] = [
    {
      to: "Finsbury Park",
      short: "Finsbury Pk",   // fits beside the big minutes at 22px
      stops: [
        { id: "490004316N", name: "Ellington St (X)" },
        { id: "490010518N", name: "Westbourne Rd (W)" },
      ],
    },
    {
      to: "Liverpool Street",
      short: "Liverpool St",
      stops: [
        { id: "490003403S", name: "Ellington St (U)" },
        { id: "490010518S", name: "Offord Rd (V)" },
      ],
    },
  ];
  const API = "https://api.tfl.gov.uk";
  const ARRIVALS_EVERY_MS = 30_000;
  const CLOSURES_EVERY_MS = 10 * 60_000;
  const STALE_AFTER_MS = 2 * 60_000;
  const REDRAW_EVERY_MS = 15_000;   // minutes count down between fetches

  interface DirectionArrivals { stop: Stop; skipped: Stop[]; times: number[] }   // times: epoch ms

  // --- Shared poller ---------------------------------------------------------
  const closed = new Map<string, Date>();                // stopId -> closure end
  const arrivals = new Map<number, DirectionArrivals>(); // direction index -> arrivals
  let lastOk = 0;
  let appKey: string | undefined;
  const listeners = new Set<() => void>();
  let timers: number[] = [];
  let reporter: KioskHealthReporter | undefined;

  async function getJson<T>(path: string): Promise<T> {
    const url = new URL(API + path);
    if (appKey) url.searchParams.set("app_key", appKey);
    const r = await fetch(url, { cache: "no-store" });
    if (!r.ok) throw new Error(`TfL ${r.status}`);
    return (await r.json()) as T;
  }

  async function refreshClosures(): Promise<void> {
    const ids = DIRECTIONS.flatMap(d => d.stops.map(s => s.id));
    const now = Date.now();
    await Promise.all(ids.map(async id => {
      try {
        const ds = await getJson<TflDisruption[]>(`/StopPoint/${id}/Disruption`);
        const active = ds.find(d => d.type === "Closure"
          && Date.parse(d.fromDate) <= now && now < Date.parse(d.toDate));
        if (active) closed.set(id, new Date(active.toDate)); else closed.delete(id);
      } catch (e: unknown) {
        console.warn("bus: closure check failed", id, e);   // keep the previous answer
      }
    }));
  }

  function chooseStop(dir: Direction): { stop: Stop; skipped: Stop[] } {
    const skipped: Stop[] = [];
    for (const s of dir.stops) {
      if (!closed.has(s.id)) return { stop: s, skipped };
      skipped.push(s);
    }
    // All closed: show the last anyway.
    return { stop: dir.stops[dir.stops.length - 1] ?? dir.stops[0], skipped };
  }

  async function refreshArrivals(): Promise<void> {
    let failure: string | null = null;
    await Promise.all(DIRECTIONS.map(async (dir, i) => {
      const { stop, skipped } = chooseStop(dir);
      try {
        const list = await getJson<TflArrival[]>(`/StopPoint/${stop.id}/Arrivals`);
        const times = list.filter(a => a.lineName === LINE)
          .map(a => Date.parse(a.expectedArrival))
          .sort((a, b) => a - b);
        arrivals.set(i, { stop, skipped, times });
      } catch (e: unknown) {
        failure = e instanceof Error ? e.message : "fetch failed";
        console.warn("bus: arrivals failed", stop.id, e);
        const prev = arrivals.get(i);
        if (!prev || prev.stop.id !== stop.id) arrivals.set(i, { stop, skipped, times: [] });
      }
    }));
    if (failure === null) {
      lastOk = Date.now();
      reporter?.ok();
    } else {
      reporter?.failed(failure);
    }
    notify();
  }

  function notify(): void {
    for (const l of listeners) l();
  }

  function start(config: KioskConfig): void {
    appKey = config["KIOSK_TFL_APP_KEY"];
    reporter ??= window.KioskHealth?.source({ source: "bus", label: "153 buses", staleAfterMs: STALE_AFTER_MS });
    void refreshClosures().then(refreshArrivals);
    timers = [
      setInterval(() => void refreshArrivals(), ARRIVALS_EVERY_MS),
      setInterval(() => void refreshClosures().then(notify), CLOSURES_EVERY_MS),
      setInterval(notify, REDRAW_EVERY_MS),
    ];
  }

  function stop(): void {
    for (const t of timers) clearInterval(t);
    timers = [];
  }

  // --- Rendering ---------------------------------------------------------------
  const esc = (s: string): string =>
    s.replace(/[&<>"]/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c] ?? c);
  const route = `<span class="route">${LINE}</span>`;
  const shortDate = (d: Date): string => d.toLocaleDateString("en-GB", { day: "numeric", month: "short" });

  /** Whole minutes until each upcoming bus; 0 means due. */
  function upcoming(i: number, now: number, n: number): number[] | null {
    const a = arrivals.get(i);
    if (!a) return null;
    return a.times.filter(t => t - now > -30_000).slice(0, n).map(t => Math.max(0, Math.floor((t - now) / 60_000)));
  }

  const big = (m: number): string =>
    m === 0 ? `<span class="first due">due</span>` : `<span class="first">${m}<span class="unit">min</span></span>`;

  /** "Westbourne Rd (W) · Ellington St closed to 12 Dec", or the stop alone. */
  function stopLine(a: DirectionArrivals | undefined): string {
    if (!a) return "";
    const until = a.skipped.map(s => closed.get(s.id)).find((d): d is Date => d !== undefined);
    const skipped = a.skipped[0];
    const note = skipped && until ? ` · <span class="warn">${esc(skipped.name)} closed to ${shortDate(until)}</span>` : "";
    return esc(a.stop.name) + note;
  }

  /** Travel's third line, only when it matters: stale data, or a stop closed. */
  function detour(i: number, now: number): string {
    const a = arrivals.get(i);
    const note = staleNote(now) || (a?.skipped.length ? stopLine(a) : "");
    return note ? `<div class="sub">${note}</div>` : "";
  }

  function staleNote(now: number): string {
    if (lastOk === 0 || now - lastOk <= STALE_AFTER_MS) return "";
    return `<span class="warn">${Math.round((now - lastOk) / 60_000)} min old</span>`;
  }

  function heroHome(now: number): string {
    return DIRECTIONS.map((dir, i) => {
      const mins = upcoming(i, now, 3);
      const [first, ...later] = mins ?? [];
      const sub = staleNote(now)
        || (mins === null ? "loading…" : first === undefined ? "no buses due" : later.length ? `then ${later.join(", ")} min` : "");
      return `<div class="dir">
        <div class="left"><div class="head">${route}<span class="to">${esc(dir.short)}</span></div>
        <div class="sub">${sub}</div></div>
        ${first === undefined ? "" : big(first)}
      </div>`;
    }).join("");
  }

  function heroDetail(now: number): string {
    return DIRECTIONS.map((dir, i) => {
      const mins = upcoming(i, now, 3);
      const [first, ...later] = mins ?? [];
      const times = first === undefined
        ? `<span class="none">${mins === null ? "loading…" : "no buses due"}</span>`
        : big(first) + later.map(m => `<span class="t">${m}</span>`).join("");
      return `<div class="dir detail">
        <div class="head">${route}<span class="to">${esc(dir.short)}</span></div>
        <div class="times">${times}</div>
        ${detour(i, now)}
      </div>`;
    }).join("");
  }

  function pair(now: number): string {
    const dir = DIRECTIONS[0];
    const mins = upcoming(0, now, 2);
    const value = mins === null ? `<span class="none">loading…</span>`
      : mins.length === 0 ? `<span class="none">none due</span>`
      : mins.map((m, j) => j === 0 ? big(m) : `<span class="t">${m}</span>`).join(`<span class="sep">·</span>`);
    return `<div class="head">${route}<span class="to">${esc(dir?.short ?? "")}</span></div><div class="value">${value}</div>`;
  }

  function cap(now: number): string {
    const parts = DIRECTIONS.map((_, i) => {
      const m = upcoming(i, now, 1)?.[0];
      return m === undefined ? "–" : m === 0 ? "due" : String(m);
    });
    return `${route}<span class="glance">${parts.join(" · ")} <span class="unit">min</span></span>`;
  }

  function mount(el: HTMLElement, ctx: KioskTileContext): KioskTileHandle {
    const detail = el.dataset["variant"] === "detail";
    el.classList.add("bus-tile", "z-" + ctx.zone);
    let visible = true;
    let shown = "";

    function draw(): void {
      if (!visible) return;
      const now = Date.now();
      const html = ctx.zone === "pair" ? pair(now)
        : ctx.zone === "cap" || ctx.zone === "caption" ? cap(now)
        : detail ? heroDetail(now) : heroHome(now);
      if (html === shown) return;
      shown = html;
      el.innerHTML = html;
    }

    if (listeners.size === 0) start(ctx.config);
    listeners.add(draw);
    draw();
    return {
      setVisible(v) { visible = v; draw(); },
      refresh() { void refreshArrivals(); },
      unmount() {
        listeners.delete(draw);
        if (listeners.size === 0) stop();
        el.innerHTML = "";
        shown = "";
      },
    };
  }

  (window.KioskTiles ??= {})["bus"] = { mount };
})();
