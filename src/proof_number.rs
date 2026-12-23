//! Whole numbers without a size limit, for the terms of a proof.
pub(crate) use crate::kernel::number::Natural;
use std::{cmp::Ordering, fmt};

/// A sign and a size. Zero is never negative.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Integer {
    negative: bool,
    size: Natural,
}

/// A power past this many bits stays as it is written.
const POWER_BITS: u64 = 1 << 16;

impl Integer {
    fn signed(negative: bool, size: Natural) -> Self {
        Self {
            negative: negative && !size.is_zero(),
            size,
        }
    }

    pub fn is_zero(&self) -> bool {
        self.size.is_zero()
    }

    pub fn is_negative(&self) -> bool {
        self.negative
    }

    pub fn size(&self) -> &Natural {
        &self.size
    }

    pub fn neg(&self) -> Self {
        Self::signed(!self.negative, self.size.clone())
    }

    pub fn add(&self, other: &Self) -> Self {
        if self.negative == other.negative {
            return Self::signed(self.negative, self.size.add(&other.size));
        }
        if self.size >= other.size {
            Self::signed(self.negative, self.size.sub(&other.size))
        } else {
            Self::signed(other.negative, other.size.sub(&self.size))
        }
    }

    pub fn sub(&self, other: &Self) -> Self {
        self.add(&other.neg())
    }

    pub fn mul(&self, other: &Self) -> Self {
        Self::signed(self.negative != other.negative, self.size.mul(&other.size))
    }

    /// The quotient toward zero, and the remainder with the sign of `self`.
    pub fn div_rem(&self, other: &Self) -> Option<(Self, Self)> {
        let (quotient, rest) = self.size.div_rem(&other.size)?;
        Some((
            Self::signed(self.negative != other.negative, quotient),
            Self::signed(self.negative, rest),
        ))
    }

    pub fn pow(&self, exponent: &Self) -> Option<Self> {
        let exponent = exponent.to_i64().and_then(|n| u64::try_from(n).ok())?;
        if exponent.checked_mul(self.size.bits())? > POWER_BITS {
            return None;
        }
        let mut result = Self::from(1);
        for bit in (0..64 - exponent.leading_zeros()).rev() {
            result = result.mul(&result);
            if exponent >> bit & 1 == 1 {
                result = result.mul(self);
            }
        }
        Some(result)
    }

    pub fn to_i128(&self) -> Option<i128> {
        let size = i128::try_from(self.size.to_u128()?).ok()?;
        Some(if self.negative { -size } else { size })
    }

    pub fn to_i64(&self) -> Option<i64> {
        self.to_i128().and_then(|n| i64::try_from(n).ok())
    }
}

impl From<i64> for Integer {
    fn from(value: i64) -> Self {
        Self::signed(value < 0, value.unsigned_abs().into())
    }
}

impl From<Natural> for Integer {
    fn from(size: Natural) -> Self {
        Self::signed(false, size)
    }
}

impl Ord for Integer {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.negative, other.negative) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => self.size.cmp(&other.size),
            (true, true) => other.size.cmp(&self.size),
        }
    }
}

impl PartialOrd for Integer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Integer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.negative {
            f.write_str("-")?;
        }
        write!(f, "{}", self.size)
    }
}

/// Reads a literal as programs write it: decimal, `0x` or `0b`.
pub(crate) fn numeral(text: &str) -> Option<Natural> {
    let text = text.replace('_', "");
    let lower = text.to_ascii_lowercase();
    match lower.get(..2) {
        Some("0x") => Natural::in_base(&lower[2..], 16),
        Some("0b") => Natural::in_base(&lower[2..], 2),
        _ => Natural::parse(&text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agrees_with_machine_arithmetic() {
        let values = [-17_i64, -5, -3, -1, 0, 1, 2, 3, 7, 40, i64::MIN, i64::MAX];
        let wide = |n: i128| {
            let size = Natural::parse(&n.unsigned_abs().to_string()).unwrap();
            Integer::signed(n < 0, size)
        };
        for a in values {
            for b in values {
                let (x, y) = (Integer::from(a), Integer::from(b));
                let (a, b) = (i128::from(a), i128::from(b));
                assert_eq!(x.add(&y), wide(a + b));
                assert_eq!(x.sub(&y), wide(a - b));
                assert_eq!(x.mul(&y), wide(a * b));
                assert_eq!(x.cmp(&y), a.cmp(&b));
                assert_eq!(x.mul(&y).to_i128(), Some(a * b));
                assert_eq!(x.div_rem(&y), (b != 0).then(|| (wide(a / b), wide(a % b))));
                if a.abs() < 50 && (0..=7).contains(&b) {
                    assert_eq!(x.pow(&y), Some(wide(a.pow(b as u32))));
                }
            }
        }
        assert_eq!(Integer::from(2).pow(&Integer::from(-1)), None);
        assert_eq!(
            Integer::from(2)
                .pow(&Integer::from(100))
                .unwrap()
                .to_string(),
            "1267650600228229401496703205376"
        );
        assert_eq!(numeral("0xff"), Some(255.into()));
        assert_eq!(numeral("0b1_01"), Some(5.into()));
    }
}
