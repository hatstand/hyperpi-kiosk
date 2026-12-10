// State served by the data sidecar's mill provider
// (balena/data/providers/mill.py) on http://127.0.0.1:8081/mill.

interface MillHeater {
  name: string;
  host: string;
  ok: boolean;                // false when its latest poll failed; values are the last good ones
  updated_at: string | null;  // ISO 8601 UTC of its last good reading
  // The reading: all null until the heater first answers.
  temp_c: number | null;      // °C at the heater's own sensor, one decimal
  set_temp_c: number | null;  // the target it's heating to
  power_w: number | null;     // drawn right now, 0 when idle
  control_pct: number | null; // regulator output, 0-100
  mode: string | null;        // "Weekly program" | "Control individually" | "Off" | ...
  open_window: boolean | null;
  locked: boolean | null;
}

interface MillState {
  status: string;             // "starting" | "ok" | "unreachable"
  checked_at?: string;
  message?: string;
  error?: string;             // set when the latest poll failed as a whole
  heaters?: MillHeater[];
}
