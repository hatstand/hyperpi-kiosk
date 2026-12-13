"use strict";
// Warnings tile: the small summary of source health from window.KioskHealth
// (src/health.ts, which must load first). Tapping it opens warnings.html.
//
// Zones:
//   caption  a chip with the worst issue and a count ("Porsche login expired · +2");
//            empty (and hidden) when every source is OK, so the page's own caption shows.
//   pair     a cell: "Warnings" over "1 needs you · 2" or "2 soon", "All OK" when clear.
// Other zones render like pair.
(() => {
    const WARNINGS_PAGE = "warnings.html";
    const rank = (s) => (s === "needs_you" ? 0 : 1);
    /** CSS class for a severity (class names are kebab-case). */
    const sevClass = (s) => (s === "needs_you" ? "needs-you" : "soon");
    function summarise(r) {
        const all = r.sources.flatMap(s => s.issues.map(issue => ({ label: s.label, issue })));
        all.sort((a, b) => rank(a.issue.severity) - rank(b.issue.severity) || a.issue.since.localeCompare(b.issue.since));
        return {
            worst: all[0] ?? null,
            needsYou: all.filter(i => i.issue.severity === "needs_you").length,
            soon: all.filter(i => i.issue.severity === "soon").length,
        };
    }
    /** "Porsche login expired": prefix the source unless the title already names it. */
    function headline(label, issue) {
        const short = label.split(" ")[0] ?? label;
        return issue.title.toLowerCase().includes(short.toLowerCase()) ? issue.title : `${short}: ${issue.title}`;
    }
    function el(tag, cls, text) {
        const e = document.createElement(tag);
        e.className = cls;
        if (text !== undefined)
            e.textContent = text;
        return e;
    }
    function chip(s) {
        if (!s.worst)
            return null;
        const a = el("a", `warnings-chip ${sevClass(s.worst.issue.severity)}`);
        a.href = WARNINGS_PAGE;
        a.append(el("span", "dot"), el("span", "text", headline(s.worst.label, s.worst.issue)));
        const more = s.needsYou + s.soon - 1;
        if (more > 0)
            a.append(el("span", "more", `· +${more}`));
        return a;
    }
    function cell(s) {
        const a = el("a", `warnings-cell${s.needsYou ? " needs-you" : ""}`);
        a.href = WARNINGS_PAGE;
        a.append(el("span", "label", "Warnings"));
        const v = el("span", "value");
        if (s.needsYou) {
            v.classList.add("needs-you");
            v.textContent = `${s.needsYou} needs you`;
            if (s.soon)
                v.append(el("span", "extra", ` · ${s.soon}`));
        }
        else if (s.soon) {
            v.classList.add("soon");
            v.textContent = `${s.soon} soon`;
        }
        else {
            v.classList.add("ok");
            v.textContent = "All OK";
        }
        a.append(v);
        return a;
    }
    const tile = {
        mount(root, ctx) {
            root.classList.add("warnings-tile", `z-${ctx.zone}`);
            let visible = true;
            let shown = "";
            function render(r) {
                if (!visible)
                    return;
                const s = summarise(r);
                const key = JSON.stringify(s);
                if (key === shown)
                    return; // DOM writes only on change (Pi Zero 2)
                shown = key;
                const node = ctx.zone === "caption" ? chip(s) : cell(s);
                root.replaceChildren(...(node ? [node] : []));
                root.hidden = node === null;
            }
            const onHealth = (e) => render(e.detail);
            window.addEventListener("kiosk:health", onHealth);
            const health = window.KioskHealth;
            if (health)
                render(health.report());
            else
                console.warn("warnings tile: health.js not loaded");
            return {
                setVisible(v) {
                    visible = v;
                    if (v && health)
                        render(health.report());
                },
                unmount() {
                    window.removeEventListener("kiosk:health", onHealth);
                    root.replaceChildren();
                },
            };
        },
    };
    (window.KioskTiles ??= {})["warnings"] = tile;
})();
