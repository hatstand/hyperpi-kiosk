// Wireless Tag tile: temperatures (and humidity) from the tags around the
// house, read from the local data sidecar's /wirelesstag provider
// (balena/data/providers/wirelesstag.py), which holds the cloud token.
//
// Follows the shared tile contract: a classic script that registers
//   KioskTiles.wirelesstag = { mount(el, ctx) }
// with ctx = { config: window.KIOSK_CONFIG, zone: "hero" | "pair" | "cap" }.
//   hero 368x160  up to six tag cells (two rows)
//   pair 134x64   one cell, the first tag
//   cap  220x60   glance line with the first two tags
// mount returns { setVisible(bool), refresh(), unmount() }.
//
// Which tags and their order is set on the data service with WIRELESSTAG_TAGS.
(() => {
  const URL = "http://127.0.0.1:8081/wirelesstag";
  const REFRESH_MS = 60_000;
  const STALE_AFTER_MS = 60 * 60_000; // tags report every 10 min by default
  const LIMIT: Record<KioskZone, number> = { hero: 6, pair: 1, cap: 2 };

  const ESCAPES: Readonly<Record<string, string>> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
  const esc = (s: string): string => s.replace(/[&<>"]/g, ch => ESCAPES[ch] ?? ch);

  // Project design system (dashboard-tiles.md / design canvas): #11161c cells,
  // radius 12, 12px muted label over a 20-22px bold number with a 12px muted
  // unit; --warn only for problems such as stale data. No transitions,
  // shadows, blur or gradients (Pi Zero 2).
  const STYLE = `
    .wt { box-sizing: border-box; overflow: hidden; font-family: "DejaVu Sans", sans-serif;
      color: var(--fg, #eef2f5); font-variant-numeric: tabular-nums; }
    .wt-grid { display: grid; gap: 6px; }
    .wt-cell { box-sizing: border-box; background: #11161c; border-radius: 12px; padding: 8px 10px;
      display: flex; flex-direction: column; justify-content: center; min-width: 0; }
    .wt-name { font-size: 12px; color: var(--muted, #8a96a3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .wt-row { display: flex; align-items: baseline; gap: 6px; white-space: nowrap; }
    .wt-temp { font-size: 22px; font-weight: bold; line-height: 1.15; }
    .wt-unit { font-size: 12px; color: var(--muted, #8a96a3); font-weight: normal; }
    .wt-hum { font-size: 12px; color: #c9d1d9; }
    .wt-age { font-size: 12px; color: var(--warn, #f2b84b); }
    .wt-msg { font-size: 14px; color: var(--muted, #8a96a3); text-align: center; align-self: center; }
    .wt-hero { width: 368px; height: 160px; }
    .wt-hero.wt-grid { grid-template-rows: repeat(2, 1fr); }
    .wt-hero.wt-c1 { grid-template-columns: 1fr; } .wt-hero.wt-c2 { grid-template-columns: 1fr 1fr; }
    .wt-hero.wt-c3 { grid-template-columns: 1fr 1fr 1fr; }
    .wt-hero.wt-n1 { grid-template-rows: 1fr; } .wt-hero.wt-n1 .wt-temp, .wt-hero.wt-n2 .wt-temp { font-size: 40px; }
    .wt-hero.wt-n2 { grid-template-rows: 1fr; }
    .wt-pair { width: 134px; height: 64px; }
    .wt-pair .wt-cell { height: 64px; }
    .wt-pair .wt-hum { display: none; }
    .wt-cap { width: 220px; height: 60px; display: flex; align-items: center; justify-content: center;
      gap: 14px; font-size: 13px; color: #c9d1d9; white-space: nowrap; }
    .wt-g { display: flex; gap: 5px; min-width: 0; }
    .wt-gn { overflow: hidden; text-overflow: ellipsis; }
    .wt-cap b { color: var(--fg, #eef2f5); }
    .wt-cap .wt-stale b { color: var(--warn, #f2b84b); }
  `;
  let styled = false;
  function addStyle(): void {
    if (styled) return;
    const s = document.createElement("style");
    s.textContent = STYLE;
    document.head.appendChild(s);
    styled = true;
  }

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

  function cell(tag: WirelessTagReading, now: number): string {
    const extra = isStale(tag, now) ? `<span class="wt-age">${age(tag, now)}</span>`
      : tag.humidity == null ? "" : `<span class="wt-hum">${tag.humidity}%</span>`;
    const value = tag.temp_c == null ? "--" : tag.temp_c.toFixed(1);
    return `<div class="wt-cell"><div class="wt-name">${esc(tag.name)}</div>` +
      `<div class="wt-row"><span class="wt-temp">${value}<span class="wt-unit">°</span></span>${extra}</div></div>`;
  }

  function glance(tag: WirelessTagReading, now: number): string {
    const value = tag.temp_c == null ? "--" : `${tag.temp_c.toFixed(1)}°`;
    return `<span class="wt-g${isStale(tag, now) ? " wt-stale" : ""}"><span class="wt-gn">${esc(tag.name)}</span><b>${value}</b></span>`;
  }

  // state: undefined = not fetched yet, null = sidecar unreachable.
  function render(state: WirelessTagState | null | undefined, zone: KioskZone): { cls: string; html: string } {
    const tags = (state?.tags ?? []).slice(0, LIMIT[zone]);
    if (!tags.length) {
      let msg = "Loading…";
      if (state === null) msg = "Data service offline";
      else if (state?.status === "login_needed") msg = "Wireless Tag sign-in needed";
      else if (state?.status === "ok") msg = "No tags";
      return { cls: "", html: `<div class="wt-msg">${msg}</div>` };
    }
    const now = Date.now();
    if (zone === "cap") return { cls: "", html: tags.map(t => glance(t, now)).join("") };
    const cls = zone === "hero" ? ` wt-grid wt-n${tags.length} wt-c${tags.length <= 2 ? tags.length : Math.min(Math.ceil(tags.length / 2), 3)}` : "";
    return { cls, html: tags.map(t => cell(t, now)).join("") };
  }

  function mount(el: HTMLElement, ctx: KioskTileContext): Required<KioskTileHandle> {
    addStyle();
    const zone = ctx.zone;
    const box = document.createElement("div");
    el.appendChild(box);
    let visible = true;
    let last = "";
    let latest: WirelessTagState | null | undefined;

    function draw(): void {
      const { cls, html } = render(latest, zone);
      const key = cls + html;
      if (key === last) return; // touch the DOM only when something changed
      last = key;
      box.className = `wt wt-${zone}${cls}`;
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
