// The parts of TfL Unified API responses the kiosk reads. Fields are as TfL
// documents them; only what we use is listed.

interface TflDisruption {
  type: string;          // e.g. "Closure"
  fromDate: string;      // ISO 8601
  toDate: string;
}

interface TflArrival {
  lineName: string;
  expectedArrival: string;   // ISO 8601
}
