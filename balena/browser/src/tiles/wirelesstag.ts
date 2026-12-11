// Wireless Tag tile: temperatures (and humidity) from the tags around the
// house, read from the local data sidecar's /wirelesstag provider
// (balena/data/src/wirelesstag.rs), which holds the cloud token.
//
// Follows the shared tile contract: a classic script that registers
//   KioskTiles.wirelesstag = { mount(el, ctx) }
// with ctx = { config: window.KIOSK_CONFIG, zone: "hero" | "pair" | "cap" }.
//   hero 352x164  up to six tag cells (two rows)
//   pair 140x84   one cell, the first tag
//   cap  260x52   glance line with the first two tags
// mount returns { setVisible(bool), refresh(), unmount() }. Styles are in
// www/tiles/wirelesstag.css, which pages that mount the tile link.
//
// Which tags and their order is set on the browser service with WIRELESSTAG_TAGS.
(() => {
  const URL = "http://127.0.0.1:8081/wirelesstag";
  const REFRESH_MS = 60_000;
  const STALE_AFTER_MS = 60 * 60_000; // tags report every 10 min by default
  const LIMIT: Record<KioskZone, number> = { hero: 4, pair: 1, cap: 2, caption: 1 };   // hero: 2x2, big enough to read across a room

  const ESCAPES: Readonly<Record<string, string>> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
  const esc = (s: string): string => s.replace(/[&<>"]/g, ch => ESCAPES[ch] ?? ch);

  function isStale(tag: WirelessTagReading, now: number): boolean {
    if (tag.out_of_range || tag.alive === false) return true;
    const t = Date.parse(tag.updated_at || "");
    return Number.isFinite(t) && now - t > STALE_AFTER_MS;
  }

  function age(tag: WirelessTagReading, now: number): string {
    const t = Date.parse(tag.updated_at || "");
    if (tag.out_of_range) return "no signal";
    if (!Number.isFinite(t)) return "old";
    const h = Math.floor((now - t) / 3_600_000);
    return h >= 24 ? `${Math.floor(h / 24)}d ago` : `${Math.max(h, 1)}h ago`;
  }

  function cell(tag: WirelessTagReading, now: number, units: KioskUnitFormatter): string {
    const extra = isStale(tag, now) ? `<span class="age">${age(tag, now)}</span>`
      : tag.humidity == null ? "" : `<span class="hum">${tag.humidity}%</span>`;
    const value = units.temp(tag.temp_c, 1);
    return `<div class="cell"><div class="name">${esc(tag.name)}</div>` +
      `<div class="row"><span class="temp">${value}<span class="unit">°</span></span>${extra}</div></div>`;
  }

  function glance(tag: WirelessTagReading, now: number, units: KioskUnitFormatter): string {
    const value = `${units.temp(tag.temp_c, 1)}°`;
    return `<span class="glance${isStale(tag, now) ? " stale" : ""}"><span class="glance-name">${esc(tag.name)}</span><b>${value}</b></span>`;
  }

  // state: undefined = not fetched yet, null = sidecar unreachable.
  function render(
    state: WirelessTagState | null | undefined, zone: KioskZone, units: KioskUnitFormatter,
  ): { cls: string; html: string } {
    const tags = (state?.tags ?? []).slice(0, LIMIT[zone]);
    if (!tags.length) {
      let msg = "Loading…";
      if (state === null) msg = "Data service offline";
      else if (state?.status === "login_needed") msg = "Wireless Tag sign-in needed";
      else if (state?.status === "ok") msg = "No tags";
      return { cls: zone === "hero" ? "n1 c1" : "", html: `<div class="msg">${msg}</div>` };
    }
    const now = Date.now();
    if (zone === "cap") return { cls: "", html: tags.map(t => glance(t, now, units)).join("") };
    const cls = zone === "hero" ? `n${tags.length} c${tags.length <= 2 ? tags.length : Math.min(Math.ceil(tags.length / 2), 3)}` : "";
    return { cls, html: tags.map(t => cell(t, now, units)).join("") };
  }

  function mount(el: HTMLElement, ctx: KioskTileContext): Required<KioskTileHandle> {
    const zone = ctx.zone;
    const units = window.KioskUnits.of(ctx.config);
    const box = document.createElement("div");
    el.appendChild(box);
    let visible = true;
    let last = "";
    let latest: WirelessTagState | null | undefined;

    function draw(): void {
      const { cls, html } = render(latest, zone, units);
      const key = cls + html;
      if (key === last) return; // touch the DOM only when something changed
      last = key;
      box.className = `wirelesstag-tile z-${zone} ${cls}`.trimEnd();
      box.innerHTML = html;
    }

    async function refresh(): Promise<void> {
      try {
        const r = await fetch(URL, { cache: "no-store" });
        latest = r.ok ? (await r.json() as WirelessTagState) : null;
      } catch {
        latest = null;
      }
      if (visible) draw();
    }

    void refresh();
    const timer = setInterval(() => void refresh(), REFRESH_MS);
    return {
      setVisible(v) { visible = v; if (visible) draw(); },
      refresh() { void refresh(); },
      unmount() { clearInterval(timer); box.remove(); },
    };
  }

  const tile: KioskTile = { mount };
  (window.KioskTiles ??= {})["wirelesstag"] = tile;
})();
