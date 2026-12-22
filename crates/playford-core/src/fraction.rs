//! Exact fractions for durations and positions (DESIGN §3.3). Never floats.
//!
//! Values are measured in whole notes: a quarter note is `1/4`, a triplet eighth
//! `1/12`. In JSON a fraction is a string such as `"3/8"` or `"1"`.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;
use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};
use std::str::FromStr;

use num_rational::Ratio;
use num_traits::{Signed, Zero};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Largest numerator or denominator accepted when parsing a fraction.
pub const MAX_PARSED: i64 = 1_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Fraction(Ratio<i64>);

impl Fraction {
    pub const ZERO: Fraction = Fraction(Ratio::new_raw(0, 1));
    pub const ONE: Fraction = Fraction(Ratio::new_raw(1, 1));

    /// Panics if `den` is zero.
    pub fn new(num: i64, den: i64) -> Self {
        Fraction(Ratio::new(num, den))
    }

    pub fn from_int(n: i64) -> Self {
        Fraction(Ratio::from_integer(n))
    }

    pub fn numer(self) -> i64 {
        *self.0.numer()
    }

    pub fn denom(self) -> i64 {
        *self.0.denom()
    }

    pub fn is_zero(self) -> bool {
        self.0.is_zero()
    }

    pub fn is_positive(self) -> bool {
        self.0.is_positive()
    }

    pub fn is_negative(self) -> bool {
        self.0.is_negative()
    }

    pub fn is_integer(self) -> bool {
        self.0.is_integer()
    }

    /// Largest integer not greater than the value.
    pub fn floor(self) -> i64 {
        *self.0.floor().numer()
    }

    /// Whether `self` is a whole multiple of `unit` (`unit` must be non-zero).
    pub fn is_multiple_of(self, unit: Fraction) -> bool {
        (self / unit).is_integer()
    }

    pub fn min(self, other: Fraction) -> Fraction {
        if self <= other { self } else { other }
    }

    pub fn max(self, other: Fraction) -> Fraction {
        if self >= other { self } else { other }
    }
}

impl PartialOrd for Fraction {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Fraction {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.cmp(&other.0)
    }
}

macro_rules! binop {
    ($tr:ident, $f:ident, $op:tt) => {
        impl $tr for Fraction {
            type Output = Fraction;
            fn $f(self, rhs: Fraction) -> Fraction {
                Fraction(self.0 $op rhs.0)
            }
        }
    };
}
binop!(Add, add, +);
binop!(Sub, sub, -);
binop!(Mul, mul, *);
binop!(Div, div, /);

impl AddAssign for Fraction {
    fn add_assign(&mut self, rhs: Fraction) {
        self.0 += rhs.0;
    }
}

impl SubAssign for Fraction {
    fn sub_assign(&mut self, rhs: Fraction) {
        self.0 -= rhs.0;
    }
}

impl Neg for Fraction {
    type Output = Fraction;
    fn neg(self) -> Fraction {
        Fraction(-self.0)
    }
}

impl std::iter::Sum for Fraction {
    fn sum<I: Iterator<Item = Fraction>>(iter: I) -> Fraction {
        iter.fold(Fraction::ZERO, |a, b| a + b)
    }
}

impl fmt::Display for Fraction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.denom() == 1 {
            write!(f, "{}", self.numer())
        } else {
            write!(f, "{}/{}", self.numer(), self.denom())
        }
    }
}

impl fmt::Debug for Fraction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseFractionError(pub String);

impl fmt::Display for ParseFractionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "not a fraction: {:?} (expected e.g. \"3/8\" or \"1\")",
            self.0
        )
    }
}

impl std::error::Error for ParseFractionError {}

impl FromStr for Fraction {
    type Err = ParseFractionError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseFractionError(s.to_string());
        let t = s.trim();
        let (n, d) = match t.split_once('/') {
            Some((n, d)) => (n.trim(), d.trim()),
            None => (t, "1"),
        };
        let n: i64 = n.parse().map_err(|_| err())?;
        let d: i64 = d.parse().map_err(|_| err())?;
        // Musical fractions are small; the bound keeps all later arithmetic far from
        // i64 overflow, whatever a client sends.
        if !(1..=MAX_PARSED).contains(&d) || !(-MAX_PARSED..=MAX_PARSED).contains(&n) {
            return Err(err());
        }
        Ok(Fraction::new(n, d))
    }
}

impl Serialize for Fraction {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Fraction {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = Cow::<str>::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for Fraction {
    fn schema_name() -> Cow<'static, str> {
        "Fraction".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^-?[0-9]+(/[0-9]+)?$",
            "description": "An exact fraction of a whole note, e.g. \"1/4\" for a quarter note or \"3/8\"."
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_is_exact() {
        let triplet_eighth = Fraction::new(1, 12);
        let sum: Fraction = std::iter::repeat_n(triplet_eighth, 3).sum();
        assert_eq!(sum, Fraction::new(1, 4));
    }

    #[test]
    fn parses_and_prints() {
        assert_eq!("3/8".parse::<Fraction>().unwrap(), Fraction::new(3, 8));
        assert_eq!("2".parse::<Fraction>().unwrap(), Fraction::from_int(2));
        assert!("1/0".parse::<Fraction>().is_err());
        assert!("x".parse::<Fraction>().is_err());
        assert!("1/3000000019".parse::<Fraction>().is_err());
        assert!("9223372036854775807/2".parse::<Fraction>().is_err());
        assert!("-9223372036854775808".parse::<Fraction>().is_err());
        assert!("-9223372036854775808/3".parse::<Fraction>().is_err());
        assert!("1/-9223372036854775808".parse::<Fraction>().is_err());
        assert_eq!(Fraction::new(6, 8).to_string(), "3/4");
        assert_eq!(
            serde_json::to_string(&Fraction::new(1, 4)).unwrap(),
            "\"1/4\""
        );
    }
}
