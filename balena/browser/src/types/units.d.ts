// window.KioskUnits (src/units.ts): one global unit setting, KIOSK_UNITS, for every tile.

type KioskUnitSystem = "uk" | "metric" | "us";

/** The unit labels of a system. */
interface KioskUnitNames {
  readonly temp: "°C" | "°F";
  readonly distance: "km" | "mi";
  readonly speed: "km/h" | "mph";
}

/** Formats SI values from data sources in the kiosk's units. Missing values give "--". */
interface KioskUnitFormatter {
  readonly system: KioskUnitSystem;
  /** Unit labels, e.g. unit.temp is "°C" (for a heading or a key). */
  readonly unit: KioskUnitNames;
  /** °C in, the number to show (no unit; tiles draw the ° themselves). Default 0 decimals. */
  temp(celsius: number | null | undefined, digits?: number): string;
  /** km in, e.g. "190 mi" or "305 km". */
  distance(km: number | null | undefined): string;
  /** km/h in, e.g. "12 mph" or "20 km/h". */
  speed(kmh: number | null | undefined): string;
}

interface KioskUnitsApi {
  /** The formatter for config's KIOSK_UNITS (default window.KIOSK_CONFIG); unset or unknown means uk. */
  of(config?: KioskConfig): KioskUnitFormatter;
}

interface Window {
  /** Set by units.js, which every page that mounts a tile loads before its tiles. */
  KioskUnits: KioskUnitsApi;
}
