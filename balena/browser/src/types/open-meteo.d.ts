// The parts of Open-Meteo /v1/forecast responses the weather tile reads, as
// requested with timeformat=unixtime. Only what we use is listed.

interface OpenMeteoForecast {
  current: {
    temperature_2m: number;
    weather_code: number;   // WMO weather interpretation code
    is_day: 0 | 1;
  };
  hourly: {
    time: number[];         // unix seconds
    temperature_2m: (number | null)[];
    precipitation_probability: (number | null)[];
  };
  daily: {
    temperature_2m_max: (number | null)[];
    temperature_2m_min: (number | null)[];
  };
}

/** One result from Open-Meteo's geocoding API (geocoding-api.open-meteo.com/v1/search). */
interface OpenMeteoPlace {
  name: string;
  latitude: number;
  longitude: number;
  country_code?: string;   // ISO 3166-1 alpha-2, e.g. "GB"
  country?: string;
  admin1?: string;         // e.g. "England"
  admin2?: string;         // e.g. "Greater London"
  admin3?: string;         // e.g. "Islington"
  admin4?: string;
  population?: number;
}

interface OpenMeteoGeocoding {
  /** Absent when nothing matches. */
  results?: OpenMeteoPlace[];
}
