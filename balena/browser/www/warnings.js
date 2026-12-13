"use strict";
// Warnings page: every issue from window.KioskHealth, worst first, with what to
// do about it. Tap a row for details. Runs on the dashboard (index.html), where
// the page joins the strip while there are issues, and on the standalone
// warnings.html, where the warnings tile's link lands outside the dashboard.
(() => {
    const health = window.KioskHealth;
    function byId(id) {
        const e = document.getElementById(id);
        if (!e)
            throw new Error(`#${id} missing`);
        return e;
    }
    function el(tag, cls, text) {
        const e = document.createElement(tag);
        e.className = cls;
        if (text !== undefined)
            e.textContent = text;
        return e;
    }
    const sevClass = (s) => (s === "needs_you" ? "needs-you" : "soon");
    const rank = (s) => (s === "needs_you" ? 0 : 1);
    const hhmm = (iso) => new Date(iso).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
    function age(iso) {
        const mins = Math.max(0, Math.round((Date.now() - Date.parse(iso)) / 60_000));
        if (mins < 2)
            return "just now";
        if (mins < 60)
            return `${mins} min`;
        if (mins < 48 * 60)
            return `${Math.round(mins / 60)} h`;
        return `${Math.round(mins / 1440)} days`;
    }
    /** The row's third line: the fix if there is one, else the detail. */
    function fixLine(issue) {
        const fix = issue.fix;
        if (fix?.kind === "cli" && fix.service !== undefined)
            return `$ kiosk-creds login ${fix.service}`;
        return fix?.text ?? issue.detail ?? "";
    }
    let items = [];
    let open = null;
    let shown = "";
    function showDetail(item) {
        const { source: s, issue } = item;
        const title = byId("detail-title");
        title.textContent = issue.title;
        title.className = sevClass(issue.severity);
        byId("detail-text").textContent = issue.detail ?? `${s.label}, since ${hhmm(issue.since)} (${age(issue.since)} ago).`;
        const facts = [];
        facts.push(s.last_ok_at ? `Last good data ${hhmm(s.last_ok_at)} (${age(s.last_ok_at)} ago)` : "No good data yet");
        if (s.next_poll_at)
            facts.push(`Next try ${hhmm(s.next_poll_at)}`);
        if (s.auth)
            facts.push(`Logged in ${age(s.auth.issued_at)} ago`);
        byId("detail-facts").textContent = facts.join("\n");
        const fix = byId("detail-fix");
        if (issue.fix?.kind === "cli" && issue.fix.service !== undefined) {
            const code = el("code", "", `kiosk-creds login ${issue.fix.service}`);
            fix.replaceChildren("On your computer, run", code);
        }
        else {
            fix.replaceChildren(issue.fix?.text ?? "");
        }
        byId("detail").hidden = false;
        byId("list").hidden = true;
    }
    function closeDetail() {
        open = null;
        byId("detail").hidden = true;
        byId("list").hidden = false;
    }
    function render(r) {
        items = r.sources.flatMap(source => source.issues.map(issue => ({ source, issue })));
        items.sort((a, b) => rank(a.issue.severity) - rank(b.issue.severity) || a.issue.since.localeCompare(b.issue.since));
        const key = JSON.stringify(items) + (open ? `${open.source}/${open.code}` : "");
        if (key === shown)
            return; // DOM writes only on change (Pi Zero 2)
        shown = key;
        const needsYou = items.filter(i => i.issue.severity === "needs_you").length;
        const soon = items.length - needsYou;
        const counts = [];
        if (needsYou)
            counts.push(el("span", "needs-you", `${needsYou} needs you`));
        if (needsYou && soon)
            counts.push(el("span", "sep", " · "));
        if (soon)
            counts.push(el("span", "soon", `${soon} soon`));
        if (!items.length)
            counts.push(el("span", "sep", "all clear"));
        byId("counts").replaceChildren(...counts);
        byId("list").replaceChildren(...items.map(item => {
            const row = el("button", `row ${sevClass(item.issue.severity)}`);
            row.type = "button";
            const body = el("span", "body");
            body.append(el("span", "meta", `${item.source.label} · ${age(item.issue.since)}`), el("span", "title", item.issue.title), el("span", "fix", fixLine(item.issue)));
            row.append(el("span", "bar"), body);
            row.addEventListener("click", () => {
                open = { source: item.source.source, code: item.issue.code };
                showDetail(item);
            });
            return row;
        }));
        byId("empty").hidden = items.length > 0;
        const okCount = r.sources.filter(s => s.state === "ok").length;
        byId("caption").replaceChildren(el("span", "ok", items.length ? `${okCount} other source${okCount === 1 ? "" : "s"} OK` : `${okCount} sources OK`), el("br", ""), `checked ${hhmm(r.checked_at)}${items.length ? " · tap a row for details" : ""}`);
        if (open) {
            const cur = open;
            const still = items.find(i => i.source.source === cur.source && i.issue.code === cur.code);
            if (still)
                showDetail(still);
            else
                closeDetail();
        }
    }
    byId("detail-close").addEventListener("click", () => {
        closeDetail();
        shown = "";
        if (health)
            render(health.report());
    });
    if (!health) {
        byId("caption").textContent = "health.js not loaded";
        return;
    }
    window.addEventListener("kiosk:health", e => render(e.detail));
    render(health.report());
})();
