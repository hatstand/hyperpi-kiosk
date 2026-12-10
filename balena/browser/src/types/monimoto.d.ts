// What the data sidecar serves at /monimoto (balena/data/providers/monimoto.py).
// The server adds "status", "checked_at" and, after a failed poll, "error".

interface MonimotoLocation {
  lat: number | null;
  lon: number | null;
  updated_at: string | null;   // ISO 8601
}

interface MonimotoDevice {
  name: string;
  state: string | null;        // Monimoto's own label, e.g. "Armed"
  tracking: boolean;
  battery_pct: number | null;
  battery_low: boolean;
  charging: boolean;
  fob_battery_pct: number | null;
  temperature_c: number | null;
  last_report_at: number | null;   // unix seconds
  last_message: string | null;
  location: MonimotoLocation | null;
}

interface MonimotoState {
  status: string;              // "starting" | "ok" | "login_needed" | ...
  checked_at?: string;
  message?: string;
  error?: string;
  devices?: MonimotoDevice[];
}

interface KioskTileRegistry {
  monimoto?: KioskTile;
}
