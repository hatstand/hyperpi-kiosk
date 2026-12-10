// Response shapes for the EV charger tile (src/tiles/chargers.ts). Only the
// fields the tile reads; feeds vary, so everything is optional.

/** OCPI 2.2.1 Connector (open-data subset). */
interface OcpiConnector {
  id?: string;
  standard?: string;
  power_type?: "AC_1_PHASE" | "AC_2_PHASE" | "AC_2_PHASE_SPLIT" | "AC_3_PHASE" | "DC" | string;
  max_voltage?: number;
  max_amperage?: number;
  max_electric_power?: number;
  /** OEVM's normalised connectors give power in kW. */
  max_kw?: number | null;
}

/** OCPI 2.2.1 EVSE. status is e.g. AVAILABLE, CHARGING, OUTOFORDER (some feeds write OUT_OF_ORDER). */
interface OcpiEvse {
  uid?: string;
  evse_id?: string;
  status?: string;
  connectors?: OcpiConnector[];
}

/** OCPI 2.2.1 Location. */
interface OcpiLocation {
  id?: string;
  evses?: OcpiEvse[];
}

/** OCPI response envelope; some open-data feeds return the Location bare. */
interface OcpiEnvelope<T> {
  data?: T;
  status_code?: number;
}

/** Google Places API (New) Place, with the evChargeOptions field mask. */
interface PlacesConnectorAggregation {
  type?: string;
  maxChargeRateKw?: number;
  count?: number;
  availableCount?: number;
  outOfServiceCount?: number;
  availabilityLastUpdateTime?: string;
}

interface PlacesPlace {
  evChargeOptions?: {
    connectorCount?: number;
    connectorAggregation?: PlacesConnectorAggregation[];
  };
}

/** OEVM (github.com/MCRDavid/OEVM) detail file, data/loc/<key[0:2]>/<key>.json. */
interface OevmDetail {
  fetched_at?: string;
  sent_copy?: unknown;
  location?: {
    id?: string;
    name?: string | null;
    provenance?: { source_id?: string };
    /** Statuses are lower case OCPI values, plus "working" (in service, free or not unknown). */
    evses?: OcpiEvse[];
  };
}

/** OEVM hourly status shard, data/live/<key[0:2]>.json. */
interface OevmLiveShard {
  schema_version?: number;
  generated_at?: string;
  locations?: Record<string, { operator?: string; fetched_at?: string; evses?: { uid?: string; status?: string; status_at?: string | null }[] }>;
}
