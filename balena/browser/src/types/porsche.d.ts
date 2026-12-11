// The data sidecar's /porsche state (balena/data/src/porsche.rs).
// "status" and "checked_at" come from the sidecar; the rest only when status is "ok".

interface PorscheState {
  status: "starting" | "ok" | "login_needed" | "no_car" | (string & {});
  checked_at?: string;            // ISO 8601, when the sidecar last polled
  message?: string;               // human-readable, for problem statuses
  error?: string;                 // the last poll failed; fields are from the poll before
  name?: string | null;
  battery_percent?: number;
  range_km?: number | null;
  charging?: boolean;
  charging_status?: string | null;      // e.g. CHARGING, CHARGING_COMPLETED, NOT_PLUGGED
  charging_kw?: number | null;
  charge_target_percent?: number | null;
  charge_finish_at?: string | null;     // ISO 8601
  locked?: boolean | null;
  updated_at?: string | null;           // ISO 8601, when the car last reported
  picture?: string | null;              // path on the sidecar of the car's front-view picture, e.g. "/porsche/picture?v=1765450000"
}
