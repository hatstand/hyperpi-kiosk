// State served by the data sidecar's homeassistant provider
// (balena/data/src/homeassistant.rs) on http://127.0.0.1:8081/homeassistant.

interface HomeAssistantState {
  status: string;              // "starting" | "ok" | "login_needed" | "entity_missing"
  checked_at?: string;
  message?: string;
  error?: string;              // set when the latest poll failed; values are the last good ones
  // Each null while its entity is unset or unavailable in Home Assistant.
  power_w?: number | null;     // whole watts, right now
  power_at?: string | null;    // ISO 8601: when Home Assistant last heard the power reading
  energy_kwh?: number | null;  // used today, one decimal
  cost?: number | null;        // spent today, in currency units, to the penny
  currency?: string | null;    // the cost sensor's unit, e.g. "GBP"
}
