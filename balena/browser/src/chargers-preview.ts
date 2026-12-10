// Dev preview of the chargers tile (www/chargers.html) in all three
// zones, with made-up OCPI and Google Places data. Not loaded by the kiosk.
(() => {
  const evse = (uid: string, status: string, kw: number): OcpiEvse => ({
    uid, evse_id: uid, status,
    connectors: [{ id: "1", standard: "IEC_62196_T2_COMBO", power_type: "DC", max_electric_power: kw * 1000 }],
  });
  const KEY = "0123456789abcdef";
  const hourAgo = new Date(Date.now() - 50 * 60_000).toISOString();
  const MOCK: Record<string, OcpiEnvelope<OcpiLocation> | PlacesPlace | OevmDetail | OevmLiveShard> = {
    [`https://mcrdavid.github.io/OEVM/data/loc/01/${KEY}.json`]: {
      fetched_at: new Date(Date.now() - 10 * 3600_000).toISOString(),
      location: { id: "op:1", provenance: { source_id: "op" }, evses: [
        { uid: "A", status: "available", connectors: [{ max_kw: 7 }] },
        { uid: "B", status: "available", connectors: [{ max_kw: 7 }] },
        { uid: "C", status: "working", connectors: [{ max_kw: 7 }] }] } },
    "https://mcrdavid.github.io/OEVM/data/live/01.json": { schema_version: 1, locations: {
      [KEY]: { operator: "op", fetched_at: hourAgo, evses: [
        { uid: "A", status: "charging" }, { uid: "B", status: "available" }, { uid: "C", status: "working" }] } } },
    "mock://hub": { data: { id: "hub", evses: [
      evse("H1", "CHARGING", 150), evse("H2", "AVAILABLE", 150), evse("H3", "AVAILABLE", 150),
      evse("H4", "OUTOFORDER", 150), evse("H5", "AVAILABLE", 22)] } },
    "mock://street": { data: { id: "street", evses: [evse("S1", "CHARGING", 7), evse("S2", "BLOCKED", 7)] } },
    "mock://retail": { data: { id: "retail", evses: [
      evse("R1", "AVAILABLE", 50), evse("R2", "CHARGING", 50), evse("R3", "PLANNED", 50)] } },
    "https://places.googleapis.com/v1/places/mock-sl": { evChargeOptions: { connectorCount: 4,
      connectorAggregation: [{ type: "EV_CONNECTOR_TYPE_TYPE_2", maxChargeRateKw: 7, count: 4,
        availableCount: 1, outOfServiceCount: 1, availabilityLastUpdateTime: new Date(Date.now() - 20 * 60_000).toISOString() }] } },
  };
  window.fetch = async (input: RequestInfo | URL): Promise<Response> =>
    new Response(JSON.stringify(MOCK[String(input)] ?? {}), { status: 200 });

  const config: KioskConfig = {
    KIOSK_EV_GOOGLE_KEY: "mock",
    KIOSK_EV_SITES: JSON.stringify([
      { name: "Source London, Ellington St", placeId: "mock-sl" },
      { name: "Holloway Rd rapid hub", url: "mock://hub", minKw: 50 },
      { name: "Liverpool Rd lamp posts", oevm: KEY },
      { name: "Ellington St lamp posts", url: "mock://street" },
    ]),
  };
  const tile = window.KioskTiles?.chargers;
  for (const zone of ["hero", "pair", "cap"] as const) {
    const el = document.getElementById(zone);
    if (tile && el) tile.mount(el, { config, zone });
  }
})();
