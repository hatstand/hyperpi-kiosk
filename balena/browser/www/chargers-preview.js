"use strict";
// Dev preview of the chargers tile (www/chargers.html) in all three zones, with
// made-up OEVM files. Not loaded by the kiosk.
(() => {
    const BASE = "https://mcrdavid.github.io/OEVM/data";
    const ago = (min) => new Date(Date.now() - min * 60_000).toISOString();
    const evse = (uid, status, kw) => ({ uid, status, connectors: [{ id: "1", max_kw: kw }] });
    const site = (key, evses) => [`${BASE}/loc/${key.slice(0, 2)}/${key}.json`,
        { fetched_at: ago(600), location: { id: `op:${key}`, provenance: { source_id: "op" }, evses } }];
    const HUB = "0a00000000000001", STREET = "0a00000000000002", LAMP = "2c00000000000004", RETAIL = "1b00000000000003";
    const MOCK = Object.fromEntries([
        site(HUB, [evse("H1", "available", 150), evse("H2", "available", 150), evse("H3", "available", 150),
            evse("H4", "out_of_order", 150), evse("H5", "available", 22)]),
        site(STREET, [evse("S1", "available", 7), evse("S2", "available", 7), evse("S3", "working", 7)]),
        site(LAMP, [evse("L1", "available", 5)]),
        site(RETAIL, [evse("R1", "available", 50), evse("R2", "charging", 50), evse("R3", "planned", 50)]),
    ]);
    // Hourly refresh: newer statuses for two sites; the supermarket keeps its daily ones.
    MOCK[`${BASE}/live/0a.json`] = { schema_version: 1, locations: {
            [HUB]: { operator: "op", fetched_at: ago(40), evses: [
                    evse("H1", "charging", 150), evse("H2", "available", 150), evse("H3", "available", 150),
                    evse("H4", "out_of_order", 150), evse("H5", "available", 22)
                ] },
            [STREET]: { operator: "op", fetched_at: ago(40), evses: [
                    evse("S1", "charging", 7), evse("S2", "blocked", 7), evse("S3", "working", 7)
                ] }
        } };
    MOCK[`${BASE}/live/2c.json`] = { schema_version: 1, locations: {
            [LAMP]: { operator: "op", fetched_at: ago(35), evses: [evse("L1", "available", 5)] }
        } };
    MOCK[`${BASE}/live/1b.json`] = { schema_version: 1, locations: {} };
    window.fetch = async (input) => {
        const body = MOCK[String(input)];
        return new Response(body ? JSON.stringify(body) : "", { status: body ? 200 : 404 });
    };
    const config = {
        KIOSK_EV_SITES: JSON.stringify([
            { name: "Holloway Rd rapid hub", oevm: HUB, minKw: 50 },
            { name: "Ellington St lamp posts", oevm: [STREET, LAMP] },
            { name: "Supermarket car park", oevm: RETAIL },
        ]),
    };
    const tile = window.KioskTiles?.chargers;
    for (const zone of ["hero", "pair", "cap"]) {
        const el = document.getElementById(zone);
        if (tile && el)
            tile.mount(el, { config, zone });
    }
})();
