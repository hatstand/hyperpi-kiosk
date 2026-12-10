// State served by the data sidecar's mill provider
// (balena/data/providers/mill.py) on http://127.0.0.1:8081/mill.

interface MillState {
  status: string;         // "starting" | "ok" | "unreachable" | "bad_response"
  checked_at?: string;
  message?: string;
  error?: string;         // set when the latest poll failed; the values are the last good ones
  name?: string;          // tile label, MILL_NAME (default "Heater")
  temp_c?: number;        // °C at the heater's own sensor, one decimal
  set_temp_c?: number;    // the target it's heating to
  power_w?: number;       // drawn right now, 0 when idle
  control_pct?: number;   // regulator output, 0-100
  mode?: string;          // "Weekly program" | "Control individually" | "Off" | ...
  open_window?: boolean;
  locked?: boolean;
}
