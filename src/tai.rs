use std::error::Error;
use std::fmt;

/// A TAI timestamp: seconds and nanoseconds.
///
/// > "In NMOS APIS, a TAI timestamp is represented as a string of the format:
/// > `<seconds>:<nanoseconds>`."
/// >
/// > [APIs: Common Keys, Version](https://specs.amwa.tv/is-04/v1.3.3/APIs%20-%20Common%20Keys/#version)
///
/// It is written in that format. Reading a clock is left to the vendor: nmoose
/// takes a time as a value and has no clock of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaiTime {
    seconds: u64,
    nanoseconds: u32,
}

impl TaiTime {
    const NANOSECONDS_PER_SECOND: u32 = 1_000_000_000;

    /// Makes a TAI time of its seconds and nanoseconds.
    ///
    /// # Errors
    ///
    /// Refuses `nanoseconds` that make a second or more. IS-04 does not limit
    /// them, nmoose does.
    pub fn new(seconds: u64, nanoseconds: u32) -> Result<Self, InvalidTaiTime> {
        if nanoseconds >= Self::NANOSECONDS_PER_SECOND {
            return Err(InvalidTaiTime { nanoseconds });
        }

        Ok(Self {
            seconds,
            nanoseconds,
        })
    }
}

impl fmt::Display for TaiTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.seconds, self.nanoseconds)
    }
}

/// Tells that seconds and nanoseconds are not a [`TaiTime`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidTaiTime {
    nanoseconds: u32,
}

impl fmt::Display for InvalidTaiTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} nanoseconds are not a part of a TAI time: they make a second or more",
            self.nanoseconds
        )
    }
}

impl Error for InvalidTaiTime {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tai_time_is_written_as_seconds_and_nanoseconds() {
        let time = TaiTime::new(1_439_299_836, 10).unwrap();

        assert_eq!(time.to_string(), "1439299836:10");
    }

    #[test]
    fn a_tai_time_has_fewer_nanoseconds_than_a_second() {
        assert!(TaiTime::new(0, 0).is_ok());
        assert!(TaiTime::new(0, 999_999_999).is_ok());
        assert!(TaiTime::new(0, 1_000_000_000).is_err());
        assert!(TaiTime::new(0, u32::MAX).is_err());
    }

    #[test]
    fn a_refused_tai_time_tells_the_nanoseconds_it_was_given() {
        let refusal = TaiTime::new(0, 1_000_000_000).unwrap_err();

        assert!(refusal.to_string().contains("1000000000"), "{refusal}");
    }
}
