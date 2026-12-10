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

// Used by the tube tile (src/tiles/tube.ts). Merges with TflArrival above.
interface TflArrival {
  lineId: string;
  platformName?: string;     // e.g. "Southbound - Platform 3"
  destinationName?: string;
  towards?: string;
  stationName?: string;      // e.g. "Highbury & Islington Underground Station"
  timeToStation: number;     // seconds
}

interface TflLineStatus {
  statusSeverity: number;    // 10 = Good Service; see the tube tile for the rest
  statusSeverityDescription: string;
}

interface TflLine {
  id: string;
  name: string;
  lineStatuses?: TflLineStatus[];
}
