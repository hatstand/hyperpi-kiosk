"use strict";
// window.KioskUnits: the one place that turns the SI values data sources give us
// (°C, km, km/h) into the units the kiosk shows. Every tile formats measurements
// through it, so one setting changes the whole screen. Load it after config.js
// (and health.js, where the page has it) and before any tile script:
//
//   <script src="config.js"></script>
//   <script src="health.js"></script>
//   <script src="units.js"></script>
//   <script src="tiles/weather.js"></script>
//
// Config: KIOSK_UNITS, one of
//   uk      (default) °C, miles, mph
//   metric  °C, km, km/h
//   us      °F, miles, mph
// Power stays kW/W and rain stays %/mm in every system. An unknown value falls back
// to uk and shows a warning.
//
// A tile reads the units from its own ctx.config, so preview pages can override them:
//   const units = window.KioskUnits.of(ctx.config);
//   units.temp(12.3)        -> "12"   (rounded, no unit: tiles draw the ° themselves)
//   units.temp(12.3, 1)     -> "12.3"
//   units.distance(305)     -> "190 mi"
//   units.speed(20)         -> "12 mph"
(() => {
    const KM_PER_MILE = 1.609344;
    const SYSTEMS = {
        uk: { temp: "°C", distance: "mi", speed: "mph" },
        metric: { temp: "°C", distance: "km", speed: "km/h" },
        us: { temp: "°F", distance: "mi", speed: "mph" },
    };
    const DEFAULT = "uk";
    const isSystem = (s) => Object.hasOwn(SYSTEMS, s);
    function systemOf(config) {
        const raw = config["KIOSK_UNITS"]?.trim().toLowerCase() || DEFAULT;
        return isSystem(raw) ? { system: raw, unknown: null } : { system: DEFAULT, unknown: raw };
    }
    // A rounded number that never shows as "-0".
    function fixed(v, digits) {
        const s = v.toFixed(digits);
        return Number(s) === 0 ? (0).toFixed(digits) : s;
    }
    function make(system) {
        const names = SYSTEMS[system];
        const miles = names.distance === "mi";
        return {
            system,
            unit: names,
            temp(c, digits = 0) {
                if (c == null || !Number.isFinite(c))
                    return "--";
                return fixed(names.temp === "°F" ? c * 9 / 5 + 32 : c, digits);
            },
            distance(km) {
                if (km == null || !Number.isFinite(km))
                    return "--";
                return `${Math.round(miles ? km / KM_PER_MILE : km)} ${names.distance}`;
            },
            speed(kmh) {
                if (kmh == null || !Number.isFinite(kmh))
                    return "--";
                return `${Math.round(names.speed === "mph" ? kmh / KM_PER_MILE : kmh)} ${names.speed}`;
            },
        };
    }
    const formatters = new Map();
    function of(config = window.KIOSK_CONFIG ?? {}) {
        const { system } = systemOf(config);
        let f = formatters.get(system);
        if (!f)
            formatters.set(system, f = make(system));
        return f;
    }
    // A typo in balena shows on the warnings page (on pages that load health.js).
    const { unknown } = systemOf(window.KIOSK_CONFIG ?? {});
    if (unknown !== null) {
        const health = window.KioskHealth?.source({ source: "units", label: "Units", staleAfterMs: 86_400_000 });
        health?.ok();
        health?.issues([{
                code: "unknown_units", severity: "needs_you", title: "Unknown KIOSK_UNITS",
                detail: `KIOSK_UNITS "${unknown}" isn't a unit system, so the kiosk shows UK units.`,
                fix: { kind: "text", text: "Set KIOSK_UNITS in balena to uk, metric or us, or delete it for uk." },
            }]);
    }
    window.KioskUnits = { of };
})();
