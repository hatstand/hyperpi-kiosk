"use strict";
// Touch test page (www/touch-test.html): a dot under every active pointer.
(() => {
    function byId(id) {
        const el = document.getElementById(id);
        if (!el)
            throw new Error(`#${id} missing`);
        return el;
    }
    const clock = byId("clock");
    const info = byId("info");
    const tick = () => {
        clock.textContent = new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
    };
    tick();
    setInterval(tick, 1000);
    const dots = new Map();
    function show(id, x, y) {
        let d = dots.get(id);
        if (!d) {
            d = document.createElement("div");
            d.className = "dot";
            document.body.appendChild(d);
            dots.set(id, d);
        }
        d.style.left = x + "px";
        d.style.top = y + "px";
        info.textContent = `${Math.round(x)}, ${Math.round(y)} (${dots.size} touch${dots.size === 1 ? "" : "es"})`;
    }
    function hide(id) { const d = dots.get(id); if (d) {
        d.remove();
        dots.delete(id);
    } }
    // Pointer events cover touch and mouse.
    addEventListener("pointerdown", e => show(e.pointerId, e.clientX, e.clientY));
    addEventListener("pointermove", e => { if (dots.has(e.pointerId))
        show(e.pointerId, e.clientX, e.clientY); });
    addEventListener("pointerup", e => hide(e.pointerId));
    addEventListener("pointercancel", e => hide(e.pointerId));
})();
