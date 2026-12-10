// Monimoto motorbike tracker tile.
//
// Reads the data sidecar's monimoto provider (balena/data/providers/monimoto.py)
// and renders into whatever box it's given:
//   hero (352x164): name and state, tracker and fob battery, last report
//   pair (140x84):  a design-system cell: "Bike tracker" over "Armed · 82%"
//   cap  (260x52):  one line, "Bike Armed · 82% · 3h"
//
// Styles are in www/tiles/monimoto.css; pages that mount the tile link it.
//
// Config (window.KIOSK_CONFIG, from KIOSK_* device variables):
//   KIOSK_DATA_URL         sidecar base URL, default http://127.0.0.1:8081
//   KIOSK_MONIMOTO_DEVICE  tracker name to show when the account has several
(() => {
  const POLL_MS = 60_000;
  /** Up to three lines of trusted HTML (all data is escaped before it gets here). */
  interface View { l1: string; l2?: string; l3?: string }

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
    const label = "Bike";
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
    // pair (Garage page): "Bike" over the state in big bold type. The tracker's
    // battery joins the label only when it's low, so the state stays readable.
    const low = d.battery_low || (d.battery_pct !== null && d.battery_pct <= 20);
    const pairLabel = low && d.battery_pct !== null
      ? `${label} <span class="warn">${Math.round(d.battery_pct)}%</span>` : label;
    const statePair = `<b class="${stateClass(d.state, stale)}">${esc(d.state ?? (stale ? "Stale" : "Unknown"))}</b>`;
    return { l1: pairLabel, l2: statePair };
  }

  const tile: KioskTile = {
    mount(el, ctx) {
      const zone = ctx.zone;
      const base = (ctx.config["KIOSK_DATA_URL"] ?? "http://127.0.0.1:8081").replace(/\/$/, "");
      const url = `${base}/monimoto`;
      const wanted = ctx.config["KIOSK_MONIMOTO_DEVICE"];

      el.innerHTML = "";
      const root = document.createElement("div");
      root.className = `monimoto-tile z-${zone}`;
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
