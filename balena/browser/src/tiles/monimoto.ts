// Monimoto motorbike tracker tile.
//
// Reads the data sidecar's monimoto provider (balena/data/providers/monimoto.py)
// and renders into whatever box it's given:
//   hero (368x160): name and state, tracker and fob battery, last report
//   pair (134x64):  a design-system cell: "Bike tracker" over "Armed · 82%"
//   cap  (220x60):  one line, "Bike Armed · 82% · 3h"
//
// Config (window.KIOSK_CONFIG, from KIOSK_* device variables):
//   KIOSK_DATA_URL         sidecar base URL, default http://127.0.0.1:8081
//   KIOSK_MONIMOTO_DEVICE  tracker name to show when the account has several
(() => {
  const POLL_MS = 60_000;
  const CSS = `
    .mm { width: 100%; height: 100%; box-sizing: border-box; overflow: hidden;
          display: flex; flex-direction: column; justify-content: center;
          font-family: "DejaVu Sans", sans-serif; color: var(--fg, #eef2f5);
          font-variant-numeric: tabular-nums; }
    .mm .l1, .mm .l2, .mm .l3 { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .mm .muted { color: var(--muted, #8a96a3); }
    .mm .warn { color: var(--warn, #f2b84b); }
    .mm .ok { color: var(--ok, #5fd38d); }
    /* Design-system cell: #11161c, radius 12, padding 8px 10px, 12px muted label. */
    .mm.pair { background: #11161c; border-radius: 12px; padding: 8px 10px; justify-content: flex-start; }
    .mm.pair .l1 { font-size: 12px; color: var(--muted, #8a96a3); }
    .mm.pair .l2 { font-size: 14px; margin-top: 6px; }
    .mm.pair .l2 b { font-weight: bold; }
    .mm.cap { flex-direction: row; align-items: center; justify-content: center; font-size: 17px; }
    .mm.hero { align-items: flex-start; padding: 0 8px; }
    .mm.hero .l1 { font-size: 30px; font-weight: bold; width: 100%; }
    .mm.hero .l2 { font-size: 20px; margin-top: 8px; color: #c9d1d9; }
    .mm.hero .l3 { font-size: 16px; margin-top: 6px; width: 100%; }
  `;

  /** Up to three lines of trusted HTML (all data is escaped before it gets here). */
  interface View { l1: string; l2?: string; l3?: string }

  function injectCss(): void {
    if (document.getElementById("mm-tile-css")) return;
    const s = document.createElement("style");
    s.id = "mm-tile-css";
    s.textContent = CSS;
    document.head.appendChild(s);
  }

  const ESCAPES: Record<string, string> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
  const esc = (s: string | null | undefined): string => String(s ?? "").replace(/[&<>"]/g, c => ESCAPES[c] ?? c);

  function ago(unixSeconds: number | null, now: number): string {
    if (!unixSeconds) return "";
    const m = Math.max(0, Math.round((now - unixSeconds * 1000) / 60_000));
    if (m < 2) return "now";
    if (m < 60) return `${m}m`;
    if (m < 48 * 60) return `${Math.round(m / 60)}h`;
    return `${Math.round(m / 1440)}d`;
  }

  // Monimoto's labels are app wording ("Armed", "Sleeping", ...): show them as-is,
  // in --ok, but use --warn for anything that sounds like trouble or stale data.
  function stateClass(state: string | null, stale: boolean): "ok" | "warn" {
    return stale || /alarm|alert|motion|move|theft|tamper|track/i.test(state ?? "") ? "warn" : "ok";
  }

  function pct(v: number | null, low = false): string {
    if (v == null) return "";
    return `<span class="${low || v <= 20 ? "warn" : ""}">${Math.round(v)}%</span>`;
  }

  function view(data: MonimotoState | null, zone: KioskZone, wanted: string | undefined, now: number): View {
    const label = zone === "pair" ? "Bike tracker" : "Bike";
    if (!data) return { l1: label, l2: `<span class="muted">loading…</span>` };
    if (data.status === "login_needed") return { l1: label, l2: `<b class="warn">Login needed</b>` };
    const devices = data.devices ?? [];
    const d = devices.find(x => wanted !== undefined && x.name === wanted) ?? devices[0];
    if (!d) {
      const why = data.status === "starting" ? "loading…" : data.error ?? data.status;
      return { l1: label, l2: `<span class="muted">${esc(why)}</span>` };
    }
    const stale = data.status !== "ok" || data.error !== undefined;
    const name = esc(d.name);
    const state = d.state ? `<span class="${stateClass(d.state, stale)}">${esc(d.state)}</span>` : "";
    const seen = ago(d.last_report_at, now);
    const bat = pct(d.battery_pct, d.battery_low) + (d.charging ? " ⚡" : "");
    const seenHtml = seen ? `<span class="${stale ? "warn" : "muted"}">${seen}${stale ? " ⚠" : ""}</span>` : "";

    if (zone === "hero") {
      const fob = d.fob_battery_pct != null ? ` <span class="muted">· fob</span> ${pct(d.fob_battery_pct)}` : "";
      const msg = d.last_message ? `${esc(d.last_message)} · ` : "";
      const when = seen ? `last report ${seen === "now" ? "just now" : seen + " ago"}` : "";
      return {
        l1: `${name}${state ? ` <span class="muted">·</span> ${state}` : ""}`,
        l2: `<span class="muted">tracker</span> ${bat}${fob}`,
        l3: `<span class="muted">${msg}${when}</span>${stale ? ` <span class="warn">(stale)</span>` : ""}`,
      };
    }
    if (zone === "cap") {
      const parts = [bat, seenHtml].filter(Boolean).join(` <span class="muted">·</span> `);
      return { l1: `${name} ${state} <span class="muted">·</span> ${parts}` };
    }
    // pair (Garage page): "Bike tracker" over bold state, then tracker battery in muted.
    const batPair = d.battery_pct == null ? ""
      : ` <span class="${d.battery_low || d.battery_pct <= 20 ? "warn" : "muted"}">· ${Math.round(d.battery_pct)}%</span>`;
    const statePair = `<b class="${stateClass(d.state, stale)}">${esc(d.state ?? (stale ? "Stale" : "Unknown"))}</b>`;
    return { l1: label, l2: statePair + batPair };
  }

  const tile: KioskTile = {
    mount(el, ctx) {
      injectCss();
      const zone = ctx.zone;
      const base = (ctx.config["KIOSK_DATA_URL"] ?? "http://127.0.0.1:8081").replace(/\/$/, "");
      const url = `${base}/monimoto`;
      const wanted = ctx.config["KIOSK_MONIMOTO_DEVICE"];

      el.innerHTML = "";
      const root = document.createElement("div");
      root.className = `mm ${zone}`;
      el.appendChild(root);

      let data: MonimotoState | null = null;
      let visible = true;
      let lastHtml = "";

      function render(): void {
        if (!visible) return;
        const v = view(data, zone, wanted, Date.now());
        const lines: [string, string | undefined][] = [["l1", v.l1], ["l2", v.l2], ["l3", v.l3]];
        const html = lines.filter(([, h]) => h !== undefined).map(([k, h]) => `<div class="${k}">${h}</div>`).join("");
        if (html !== lastHtml) {   // touch the DOM only when something changed
          root.innerHTML = html;
          lastHtml = html;
        }
      }

      async function refresh(): Promise<void> {
        try {
          const r = await fetch(url, { cache: "no-store" });
          if (r.status === 404) data = { status: "not configured" };
          else if (r.ok) data = (await r.json()) as MonimotoState;
        } catch {
          if (data) data = { ...data, error: "sidecar unreachable" };
        }
        render();
      }

      void refresh();
      const timer = setInterval(() => void refresh(), POLL_MS);   // also keeps "3h" ages moving
      return {
        setVisible(v) {
          visible = v;
          if (v) render();
        },
        refresh() {
          void refresh();
        },
        unmount() {
          clearInterval(timer);
          el.innerHTML = "";
        },
      };
    },
  };

  (window.KioskTiles ??= {}).monimoto = tile;
})();
