// TfL 153 bus dashboard: the default kiosk page (www/index.html).
(() => {
  // --- Configuration -------------------------------------------------------
  // Each direction lists stops in order of preference. A stop with an active
  // TfL "Closure" disruption is skipped, so the page switches back to Ellington
  // Street by itself when it reopens.
  interface Stop { readonly id: string; readonly name: string }
  interface Direction { readonly to: string; readonly stops: readonly [Stop, ...Stop[]] }

  const LINE = "153";
  const DIRECTIONS: readonly Direction[] = [
    {
      to: "Finsbury Park",
      stops: [
        { id: "490004316N", name: "Ellington St (X)" },
        { id: "490010518N", name: "Westbourne Rd (W)" },
      ],
    },
    {
      to: "Liverpool Street",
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
  const SHOW = 3;

  // --- State ---------------------------------------------------------------
  interface DirectionArrivals { stop: Stop; skipped: Stop[]; times: number[] }   // times: epoch ms

  const closed = new Map<string, Date>();               // stopId -> closure end, or absent
  const arrivals = new Map<number, DirectionArrivals>(); // direction index -> arrivals
  let lastOk = 0;

  function byId<T extends HTMLElement = HTMLElement>(id: string): T {
    const el = document.getElementById(id);
    if (!el) throw new Error(`#${id} missing`);
    return el as T;
  }

  async function getJson<T>(path: string): Promise<T> {
    const r = await fetch(API + path, { cache: "no-store" });
    if (!r.ok) throw new Error(`${r.status} ${path}`);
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
      } catch (e) {
        console.warn("closure check failed", id, e);   // keep the previous answer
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
    let ok = true;
    await Promise.all(DIRECTIONS.map(async (dir, i) => {
      const { stop, skipped } = chooseStop(dir);
      try {
        const list = await getJson<TflArrival[]>(`/StopPoint/${stop.id}/Arrivals`);
        const times = list.filter(a => a.lineName === LINE)
          .map(a => Date.parse(a.expectedArrival))
          .sort((a, b) => a - b);
        arrivals.set(i, { stop, skipped, times });
      } catch (e) {
        ok = false;
        console.warn("arrivals failed", stop.id, e);
        const prev = arrivals.get(i);
        if (!prev || prev.stop.id !== stop.id) arrivals.set(i, { stop, skipped, times: [] });
      }
    }));
    if (ok) lastOk = Date.now();
    render();
  }

  // --- Rendering -----------------------------------------------------------
  const pad = (n: number): string => String(n).padStart(2, "0");
  const fmtDay = (d: Date): string =>
    d.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });

  function renderClock(): void {
    const now = new Date();
    byId("clock").textContent = `${pad(now.getHours())}:${pad(now.getMinutes())}`;
    byId("date").textContent = fmtDay(now);
  }

  function timeHtml(t: number, idx: number, now: number): string {
    const mins = Math.floor((t - now) / 60_000);
    if (mins <= 0) return `<span class="t due">due</span>`;
    return `<span class="t${idx ? " later" : ""}">${mins}<small>min</small></span>`;
  }

  function render(): void {
    const now = Date.now();
    const html = DIRECTIONS.map((dir, i) => {
      const a = arrivals.get(i);
      const upcoming = a ? a.times.filter(t => t - now > -30_000).slice(0, SHOW) : [];
      const times = upcoming.length
        ? upcoming.map((t, idx) => timeHtml(t, idx, now)).join("")
        : `<span class="none">${a ? "no buses due" : "loading…"}</span>`;
      const stop = a ? `from ${a.stop.name}` : "";
      return `<div class="dir">
        <div class="head"><span class="route">${LINE}</span><span class="to">${dir.to}</span></div>
        <div class="times">${times}</div>
        <div class="stop">${stop}</div>
      </div>`;
    }).join("");
    byId("dirs").innerHTML = html;

    // One status line: staleness wins, otherwise any closure we're routing around.
    const status = byId("status");
    const stale = lastOk !== 0 && now - lastOk > STALE_AFTER_MS;
    const skippedUntil = [...arrivals.values()]
      .flatMap(a => a.skipped)
      .map(s => closed.get(s.id))
      .find((d): d is Date => d !== undefined);
    status.className = stale ? "stale" : "closure";
    status.textContent = stale
      ? `TfL data stale (last ${new Date(lastOk).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })})`
      : skippedUntil
        ? `Ellington St stop closed until ${skippedUntil.toLocaleDateString("en-GB", { day: "numeric", month: "short" })}`
        : "";
  }

  // --- Main loop -----------------------------------------------------------
  async function start(): Promise<void> {
    renderClock();
    render();
    await refreshClosures();
    await refreshArrivals();
    setInterval(() => void refreshArrivals(), ARRIVALS_EVERY_MS);
    setInterval(() => void refreshClosures().then(render), CLOSURES_EVERY_MS);
    setInterval(() => { renderClock(); render(); }, 1000);
  }
  // Warning chip (tiles/warnings.ts). It sits at the top until the Home page from the
  // design system replaces this one; there it goes in the caption line.
  const warningsEl = document.getElementById("warnings");
  const warningsTile = window.KioskTiles?.["warnings"];
  if (warningsEl && warningsTile) warningsTile.mount(warningsEl, { config: window.KIOSK_CONFIG ?? {}, zone: "caption" });

  void start();
})();
