// State served by the data sidecar's wirelesstag provider
// (balena/data/providers/wirelesstag.py) on http://127.0.0.1:8081/wirelesstag.

interface WirelessTagReading {
  name: string;
  uuid: string | null;
  temp_c: number | null;      // °C, one decimal
  humidity: number | null;    // %RH, null for tags without the sensor
  battery: number | null;     // 0-100
  updated_at: string | null;  // ISO 8601 UTC of the tag's last report
  alive: boolean;
  out_of_range: boolean;
}

interface WirelessTagState {
  status: string;             // "starting" | "ok" | "login_needed" | ...
  checked_at?: string;
  message?: string;
  error?: string;
  tags?: WirelessTagReading[];
}
