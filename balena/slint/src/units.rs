//! KIOSK_UNITS: the one place SI values from data sources (°C, km) become what
//! the screen shows, as browser/src/units.ts did.
//!
//!   uk      (default) °C, miles
//!   metric  °C, km
//!   us      °F, miles
//!
//! Power stays kW/W and rain stays % in every system.

const KM_PER_MILE: f64 = 1.609_344;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Units {
    #[default]
    Uk,
    Metric,
    Us,
}

impl Units {
    /// The system for KIOSK_UNITS, and the raw value when it isn't one (UK is used).
    pub fn parse(raw: Option<&str>) -> (Units, Option<String>) {
        match raw.map(|s| s.trim().to_lowercase()).as_deref() {
            None | Some("") | Some("uk") => (Units::Uk, None),
            Some("metric") => (Units::Metric, None),
            Some("us") => (Units::Us, None),
            Some(other) => (Units::Uk, Some(other.to_owned())),
        }
    }

    /// A temperature without its unit (tiles draw the °), e.g. "12" or "12.3"; "--" for none.
    pub fn temp(self, c: Option<f64>, digits: usize) -> String {
        match c.filter(|c| c.is_finite()) {
            None => "--".into(),
            Some(c) => fixed(
                if self == Units::Us {
                    c * 9.0 / 5.0 + 32.0
                } else {
                    c
                },
                digits,
            ),
        }
    }

    /// "190 mi" or "305 km"; "--" for none.
    pub fn distance(self, km: Option<f64>) -> String {
        match km.filter(|k| k.is_finite()) {
            None => "--".into(),
            Some(km) if self == Units::Metric => format!("{:.0} km", km),
            Some(km) => format!("{:.0} mi", km / KM_PER_MILE),
        }
    }
}

/// Rounded, and never "-0".
fn fixed(v: f64, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    if s.parse::<f64>().is_ok_and(|x| x == 0.0) {
        format!("{:.digits$}", 0.0)
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_systems() {
        assert_eq!(Units::parse(None), (Units::Uk, None));
        assert_eq!(Units::parse(Some(" US ")), (Units::Us, None));
        assert_eq!(
            Units::parse(Some("imperial")),
            (Units::Uk, Some("imperial".into()))
        );
    }

    #[test]
    fn formats() {
        assert_eq!(Units::Uk.temp(Some(12.3), 0), "12");
        assert_eq!(Units::Uk.temp(Some(-0.2), 0), "0");
        assert_eq!(Units::Us.temp(Some(20.0), 0), "68");
        assert_eq!(Units::Uk.temp(None, 1), "--");
        assert_eq!(Units::Uk.distance(Some(305.0)), "190 mi");
        assert_eq!(Units::Metric.distance(Some(305.0)), "305 km");
    }
}
