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
