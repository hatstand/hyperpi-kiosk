// Response shapes for the EV charger tile (src/tiles/chargers.ts): OEVM's published
// files (github.com/MCRDavid/OEVM, served from GitHub Pages). Only the fields the tile
// reads; everything is optional because it comes over the network.

/** A connector in OEVM's normalised location. Power is in kW. */
interface OevmConnector {
  id?: string;
  power_type?: string;
  max_kw?: number | null;
}

/** An EVSE. status is a lower case OCPI 2.2.1 value, or "working" (in service, free or not unknown). */
interface OevmEvse {
  uid?: string;
  status?: string;
  status_at?: string | null;
  connectors?: OevmConnector[];
}

/** Detail file, data/loc/<key[0:2]>/<key>.json, refreshed daily. */
interface OevmDetail {
  fetched_at?: string;
  sent_copy?: unknown;
  location?: {
    id?: string;
    name?: string | null;
    provenance?: { source_id?: string };
    evses?: OevmEvse[];
  };
}

/** Hourly status shard, data/live/<key[0:2]>.json. */
interface OevmLiveShard {
  schema_version?: number;
  generated_at?: string;
  locations?: Record<string, { operator?: string; fetched_at?: string; evses?: OevmEvse[] }>;
}
