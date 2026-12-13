"use strict";
// The dashboard (www/index.html): the design system's swipeable pages.
//
// Pages are the <section class="page"> elements in index.html, side by side in one
// strip. Swiping (or tapping a dot, or the arrow keys) moves the strip; only the
// current page and its neighbours are displayed, and tiles on the others are told
// setVisible(false) so they stop touching the DOM (Pi Zero 2, gpu_mem=16). A slot
// (.slot[data-tile][data-zone]) mounts its tile the first time its page comes near.
//
// The Warnings page (data-when="issues") is in the strip only while some source
// has an issue; the warning chip on Home jumps to it.
//
// Config (window.KIOSK_CONFIG):
//   KIOSK_PAGES        comma-separated pages to show, in index.html's order is kept;
//                      default all: home,travel,tube,garage,weather,house,heating,energy
//   KIOSK_HEATING_SOURCE  ha: one Heating page of Home Assistant's heating zones replaces
//                      House and the Mill Heating page (kiosk-creds login homeassistant sets it)
//   KIOSK_HOME_AFTER_S return to Home after this long without a touch (default 120, 0 = never)
//   KIOSK_TUBE_LINES   Travel's two tube cells show its first and second lines
(() => {
    const W = 480;
    const SWIPE_MS = 180; // one translateX animation on the strip, nothing else moves
    const DRAG_START_PX = 12; // horizontal travel before a touch becomes a swipe
    // A swipe turns the page if it goes a quarter of the way, ends fast, or is quick.
    // Measured on the Pi (touch reports every ~11 ms): a short deliberate swipe is
    // 35-60 px in 90-115 ms and ends at 0.4-0.9 px/ms, so speed alone sat right on
    // the old 0.4 px/ms line and some short swipes snapped back.
    const FLICK_PX_PER_MS = 0.25; // ending at least this fast turns the page
    const FLICK_WINDOW_MS = 100; // flick speed is measured over the last part of the swipe
    const QUICK_SWIPE_MS = 250; // a swipe this short in time...
    const QUICK_SWIPE_PX = 30; // ...turns the page if it went this far
    const config = window.KIOSK_CONFIG ?? {};
    const ZONES = ["hero", "pair", "cap", "caption"];
    function byId(id) {
        const el = document.getElementById(id);
        if (!el)
            throw new Error(`#${id} missing`);
        return el;
    }
    const pager = byId("pager");
    const strip = byId("strip");
    const dotsEl = byId("dots");
    const wanted = (config["KIOSK_PAGES"] ?? "").split(",").map(s => s.trim()).filter(Boolean);
    const heating = config["KIOSK_HEATING_SOURCE"] === "ha" ? "ha" : "local";
    const pages = [];
    for (const el of strip.querySelectorAll("section.page")) {
        const name = el.dataset["page"] ?? "";
        const onlyWithIssues = el.dataset["when"] === "issues";
        const source = el.dataset["heating"];
        if ((source !== undefined && source !== heating) || (!onlyWithIssues && wanted.length && !wanted.includes(name))) {
            el.remove();
            continue;
        }
        const slots = [...el.querySelectorAll(".slot[data-tile]")].map(s => ({ el: s, handle: null, mounted: false }));
        pages.push({ name, el, slots, onlyWithIssues });
    }
    /** The tile's config: Travel's tube cells each get one of KIOSK_TUBE_LINES. */
    function slotConfig(el) {
        const n = el.dataset["tubeLine"];
        if (n === undefined)
            return config;
        const line = (config["KIOSK_TUBE_LINES"] ?? "").split(",").map(s => s.trim()).filter(Boolean)[Number(n)];
        return line === undefined ? null : { ...config, KIOSK_TUBE_LINES: line };
    }
    function mountSlot(slot) {
        slot.mounted = true;
        const name = slot.el.dataset["tile"] ?? "";
        const zone = ZONES.find(z => z === slot.el.dataset["zone"]);
        const tile = window.KioskTiles?.[name];
        const cfg = slotConfig(slot.el);
        if (!tile || !zone || !cfg) {
            if (cfg)
                console.warn(`pager: no tile "${name}" or bad zone`);
            slot.el.hidden = true;
            return;
        }
        try {
            slot.handle = tile.mount(slot.el, { config: cfg, zone }) ?? null;
        }
        catch (e) {
            console.error(`pager: ${name} failed to mount`, e); // one broken tile mustn't stop the rest
        }
    }
    // --- Strip state ---------------------------------------------------------------
    let hasIssues = false;
    let active = [];
    let current;
    const near = new Set();
    const index = () => Math.max(0, current ? active.indexOf(current) : 0);
    function setStrip(x) {
        strip.style.transform = `translateX(${x}px)`;
    }
    /** Show the current page and its neighbours; hide and pause the rest. */
    function layout() {
        const ci = index();
        for (const p of pages) {
            const i = active.indexOf(p);
            const isNear = i >= 0 && Math.abs(i - ci) <= 1;
            if (i >= 0)
                p.el.style.left = `${i * W}px`;
            p.el.hidden = !isNear;
            if (isNear === near.has(p))
                continue;
            if (isNear)
                near.add(p);
            else
                near.delete(p);
            for (const s of p.slots) {
                if (isNear && !s.mounted)
                    mountSlot(s);
                else
                    s.handle?.setVisible?.(isNear);
            }
        }
        for (const [i, d] of [...dotsEl.children].entries())
            d.classList.toggle("on", i === ci);
    }
    function rebuild() {
        active = pages.filter(p => !p.onlyWithIssues || hasIssues);
        if (!current || !active.includes(current))
            current = active[Math.min(index(), active.length - 1)] ?? active[0];
        dotsEl.replaceChildren(...active.map((p, i) => {
            const d = document.createElement("button");
            d.type = "button";
            d.className = p.onlyWithIssues ? "dot alert" : "dot";
            d.setAttribute("aria-label", `${p.name} (page ${i + 1} of ${active.length})`);
            d.addEventListener("click", () => goTo(i));
            return d;
        }));
        setStrip(-index() * W);
        layout();
    }
    let animation = null;
    /** Move to page i. `from` is the strip's x now, if a drag left it mid-way. */
    function goTo(i, from) {
        const target = Math.max(0, Math.min(active.length - 1, i));
        const start = from ?? -index() * W;
        const hop = Math.abs(target - index());
        current = active[target];
        const end = -target * W;
        animation?.cancel();
        animation = null;
        setStrip(end);
        // Slide one page at a time; a jump across pages (a dot, the idle return) cuts.
        if (start === end || hop > 1) {
            layout();
            return;
        }
        // The target page is already shown (it was a neighbour), so the slide needs no
        // layout. Revealing the next neighbour and mounting its tiles is main-thread
        // work (DOM, style, paint) that would stall the slide's first frames on the
        // Pi Zero, so it waits until the slide is over.
        const slide = strip.animate([{ transform: `translateX(${start}px)` }, { transform: `translateX(${end}px)` }], { duration: SWIPE_MS, easing: "ease-out" });
        animation = slide;
        slide.onfinish = () => {
            if (animation !== slide)
                return;
            animation = null;
            layout();
        };
    }
    let touch = null;
    let swallowClick = false;
    let lastTouch = Date.now();
    pager.addEventListener("pointerdown", e => {
        lastTouch = Date.now();
        if (touch || (e.target instanceof Element && e.target.closest("#dots")))
            return;
        touch = { id: e.pointerId, x: e.clientX, y: e.clientY, t: e.timeStamp, dragging: false, trail: [{ x: e.clientX, t: e.timeStamp }] };
    });
    pager.addEventListener("pointermove", e => {
        if (!touch || e.pointerId !== touch.id)
            return;
        const dx = e.clientX - touch.x;
        touch.trail.push({ x: e.clientX, t: e.timeStamp });
        while (touch.trail.length > 2 && e.timeStamp - touch.trail[0].t > FLICK_WINDOW_MS)
            touch.trail.shift();
        if (!touch.dragging) {
            if (Math.abs(dx) < DRAG_START_PX || Math.abs(dx) < Math.abs(e.clientY - touch.y))
                return;
            touch.dragging = true;
            if (animation) {
                // Caught mid-slide: stop it and catch up on the layout it was saving for
                // its end, so the page beyond is there to drag in.
                animation.cancel();
                animation = null;
                layout();
            }
            pager.setPointerCapture(e.pointerId);
        }
        const ci = index();
        const edge = (dx > 0 && ci === 0) || (dx < 0 && ci === active.length - 1);
        setStrip(-ci * W + (edge ? dx / 3 : dx)); // resist past the ends
    });
    function release(e, cancelled) {
        if (!touch || e.pointerId !== touch.id)
            return;
        const t = touch;
        touch = null;
        if (!t.dragging)
            return;
        // The swipe's pointerup mustn't also tap a tile. If no click follows (it
        // usually doesn't after a drag), stop swallowing so the next tap still works.
        swallowClick = true;
        setTimeout(() => { swallowClick = false; }, 400);
        // A cancelled touch is judged where it last was, like a release there: WebKit
        // can cancel a fast or long swipe (one that runs off the glass, say) part way,
        // and treating that as "no swipe" snapped the page back. The touch-up itself
        // carries no new position (the controller just reports the finger gone), so the
        // last move is as good as the pointerup's own coordinates.
        const last = t.trail[t.trail.length - 1];
        const endX = cancelled ? last.x : e.clientX;
        const endT = cancelled ? last.t : e.timeStamp;
        const dx = endX - t.x;
        // Speed over the last FLICK_WINDOW_MS, not since the finger landed: a swipe
        // that starts slowly and ends fast is still a flick.
        const from = t.trail[0];
        const v = (endX - from.x) / Math.max(1, endT - from.t);
        const quick = endT - t.t <= QUICK_SWIPE_MS && Math.abs(dx) >= QUICK_SWIPE_PX;
        const turn = Math.abs(dx) > W / 4 || Math.abs(v) > FLICK_PX_PER_MS || quick;
        // Direction from where the finger ended up, so a flick back the other way cancels.
        const step = !turn || dx === 0 || (Math.abs(v) > FLICK_PX_PER_MS && Math.sign(v) !== Math.sign(dx)) ? 0 : dx < 0 ? 1 : -1;
        const ci = index();
        const edge = (dx > 0 && ci === 0) || (dx < 0 && ci === active.length - 1);
        goTo(ci + step, -ci * W + (edge ? dx / 3 : dx));
    }
    pager.addEventListener("pointerup", e => release(e, false));
    pager.addEventListener("pointercancel", e => release(e, true));
    // Belt and braces with touch-action: none: never let the browser take a swipe
    // as a pan (which is what cancels the pointer). Only touchmove, so taps still click.
    pager.addEventListener("touchmove", e => { if (e.cancelable)
        e.preventDefault(); }, { passive: false });
    pager.addEventListener("click", e => {
        if (swallowClick) {
            swallowClick = false;
            e.preventDefault();
            e.stopPropagation();
            return;
        }
        // The warning chip links to warnings.html; here that page is in the strip.
        const link = e.target instanceof Element ? e.target.closest("a[href$='warnings.html']") : null;
        const warnings = active.findIndex(p => p.onlyWithIssues);
        if (link && warnings >= 0) {
            e.preventDefault();
            goTo(warnings);
        }
    }, true);
    window.addEventListener("keydown", e => {
        if (e.key === "ArrowRight")
            goTo(index() + 1);
        if (e.key === "ArrowLeft")
            goTo(index() - 1);
    });
    const homeAfterS = Number(config["KIOSK_HOME_AFTER_S"] ?? "120");
    if (Number.isFinite(homeAfterS) && homeAfterS > 0) {
        setInterval(() => {
            if (index() !== 0 && !touch && Date.now() - lastTouch > homeAfterS * 1000)
                goTo(0);
        }, 5000);
    }
    // --- Page furniture: clocks, date, the Garage ring, Weather's place -------------
    const pad = (n) => String(n).padStart(2, "0");
    const clocks = [...document.querySelectorAll("[data-clock]")];
    const dates = [...document.querySelectorAll("[data-date]")];
    const setText = (el, text) => {
        if (el.textContent !== text)
            el.textContent = text; // DOM writes only on change
    };
    function tick() {
        const now = new Date();
        const time = `${pad(now.getHours())}:${pad(now.getMinutes())}`;
        const day = now.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });
        for (const c of clocks)
            setText(c, time);
        for (const d of dates)
            setText(d, day);
    }
    tick();
    setInterval(tick, 1000);
    const place = document.querySelector("[data-weather-place]");
    const weather = window.KioskTiles?.weather;
    if (place && weather)
        place.textContent = weather.settings(config).place;
    // Garage's bezel ring: a 300° arc (1183 of the 1420px circumference) filled to the
    // Taycan's battery level, which the taycan tile announces as "kiosk:value".
    const ring = document.querySelector("[data-ring]");
    const RING_ARC = 1183;
    const LOW_PERCENT = 20;
    let ringShown = "";
    window.addEventListener("kiosk:value", e => {
        if (!ring || e.detail.name !== "taycan.battery")
            return;
        const v = e.detail.value;
        const dash = v === null ? 0 : Math.round(RING_ARC * Math.max(0, Math.min(100, v)) / 100);
        const key = `${dash}/${v !== null && v <= LOW_PERCENT}`;
        if (key === ringShown)
            return;
        ringShown = key;
        ring.setAttribute("stroke-dasharray", `${dash} 1420`);
        ring.classList.toggle("low", v !== null && v <= LOW_PERCENT);
    });
    // --- Start -------------------------------------------------------------------
    const health = window.KioskHealth;
    const anyIssues = (r) => r.sources.some(s => s.issues.length > 0);
    if (health)
        hasIssues = anyIssues(health.report());
    window.addEventListener("kiosk:health", e => {
        const next = anyIssues(e.detail);
        if (next === hasIssues)
            return;
        hasIssues = next;
        rebuild();
    });
    const start = location.hash.slice(1);
    rebuild();
    const first = active.findIndex(p => p.name === start);
    if (first > 0)
        goTo(first);
})();
