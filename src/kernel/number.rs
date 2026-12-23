//! Natural numbers without a size limit, for literals in proofs.
use std::{cmp::Ordering, fmt};

/// Base 2^32 digits, least significant first, with no leading zero digit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Natural(Vec<u32>);

impl Natural {
    fn trimmed(mut digits: Vec<u32>) -> Self {
        while digits.last() == Some(&0) {
            digits.pop();
        }
        Self(digits)
    }

    pub fn is_zero(&self) -> bool {
        self.0.is_empty()
    }

    /// Reads decimal digits; anything else is `None`.
    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        Self::in_base(text, 10)
    }

    pub fn in_base(text: &str, base: u32) -> Option<Self> {
        text.chars().try_fold(Self::default(), |value, c| {
            Some(value.scale(base, c.to_digit(base)?))
        })
    }

    pub fn bits(&self) -> u64 {
        let top = self.0.last().map_or(0, |digit| 32 - digit.leading_zeros());
        (self.0.len() as u64).saturating_sub(1) * 32 + u64::from(top)
    }

    /// The value, when it fits.
    pub fn to_u128(&self) -> Option<u128> {
        (self.0.len() <= 4).then(|| {
            let digits = self.0.iter().rev();
            digits.fold(0, |value, digit| value << 32 | u128::from(*digit))
        })
    }

    pub fn to_u64(&self) -> Option<u64> {
        self.to_u128().and_then(|n| u64::try_from(n).ok())
    }

    /// `self * factor + extra`.
    fn scale(&self, factor: u32, extra: u32) -> Self {
        let mut carry = u64::from(extra);
        let mut digits = Vec::with_capacity(self.0.len() + 1);
        for digit in &self.0 {
            let next = u64::from(*digit) * u64::from(factor) + carry;
            digits.push(next as u32);
            carry = next >> 32;
        }
        digits.push(carry as u32);
        Self::trimmed(digits)
    }

    pub fn add(&self, other: &Self) -> Self {
        let mut carry = 0;
        let mut digits = vec![];
        for index in 0..self.0.len().max(other.0.len()) {
            let digit = |n: &Self| u64::from(n.0.get(index).copied().unwrap_or(0));
            let next = digit(self) + digit(other) + carry;
            digits.push(next as u32);
            carry = next >> 32;
        }
        digits.push(carry as u32);
        Self::trimmed(digits)
    }

    /// The difference, or zero when `other` is larger.
    pub fn sub(&self, other: &Self) -> Self {
        if (*self).cmp(other) != Ordering::Greater {
            return Self::default();
        }
        let mut borrow = 0;
        let mut digits = vec![];
        for (index, digit) in self.0.iter().enumerate() {
            let taken = i64::from(other.0.get(index).copied().unwrap_or(0)) + borrow;
            let next = i64::from(*digit) - taken;
            borrow = i64::from(next < 0);
            digits.push((next + (borrow << 32)) as u32);
        }
        Self::trimmed(digits)
    }

    pub fn mul(&self, other: &Self) -> Self {
        let mut digits = vec![0u32; self.0.len() + other.0.len()];
        for (i, a) in self.0.iter().enumerate() {
            let mut carry = 0;
            for (j, b) in other.0.iter().enumerate() {
                let next = u64::from(*a) * u64::from(*b) + u64::from(digits[i + j]) + carry;
                digits[i + j] = next as u32;
                carry = next >> 32;
            }
            digits[i + other.0.len()] = carry as u32;
        }
        Self::trimmed(digits)
    }

    /// Quotient and remainder, or `None` for a zero divisor.
    pub fn div_rem(&self, divisor: &Self) -> Option<(Self, Self)> {
        if divisor.is_zero() {
            return None;
        }
        let mut quotient = vec![0u32; self.0.len()];
        let mut rest = Self::default();
        for index in (0..self.0.len() * 32).rev() {
            let bit = self.0[index / 32] >> (index % 32) & 1;
            rest = rest.scale(2, bit);
            if rest.cmp(divisor) != Ordering::Less {
                rest = rest.sub(divisor);
                quotient[index / 32] |= 1 << (index % 32);
            }
        }
        Some((Self::trimmed(quotient), rest))
    }

    pub fn succ(&self) -> Self {
        self.scale(1, 1)
    }

    /// The number before this one; zero has none.
    pub fn pred(&self) -> Option<Self> {
        (!self.is_zero()).then(|| self.sub(&Self::from(1)))
    }
}

impl From<u64> for Natural {
    fn from(value: u64) -> Self {
        Self::trimmed(vec![value as u32, (value >> 32) as u32])
    }
}

impl Ord for Natural {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0
            .len()
            .cmp(&other.0.len())
            .then_with(|| self.0.iter().rev().cmp(other.0.iter().rev()))
    }
}
impl PartialOrd for Natural {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Natural {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut digits = vec![];
        let mut rest = self.0.clone();
        while !rest.is_empty() {
            let mut carry = 0;
            for digit in rest.iter_mut().rev() {
                let next = carry << 32 | u64::from(*digit);
                *digit = (next / 10) as u32;
                carry = next % 10;
            }
            digits.push(char::from(b'0' + carry as u8));
            while rest.last() == Some(&0) {
                rest.pop();
            }
        }
        if digits.is_empty() {
            return f.write_str("0");
        }
        f.write_str(&digits.iter().rev().collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::Natural as N;

    fn n(text: &str) -> N {
        N::parse(text).unwrap()
    }

    #[test]
    fn agrees_with_machine_arithmetic() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        for round in 0..4000 {
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed >> (round % 63)
            };
            let (a, b) = (next(), next());
            let (x, y) = (N::from(a), N::from(b));
            let wide = |v: u128| n(&v.to_string());
            assert_eq!(x.add(&y), wide(u128::from(a) + u128::from(b)));
            assert_eq!(x.mul(&y), wide(u128::from(a) * u128::from(b)));
            assert_eq!(x.sub(&y), N::from(a.saturating_sub(b)));
            assert_eq!(x.cmp(&y), a.cmp(&b));
            assert_eq!(x.to_string(), a.to_string());
            let divided = a.checked_div(b).zip(a.checked_rem(b));
            assert_eq!(
                x.div_rem(&y),
                divided.map(|(q, r)| (N::from(q), N::from(r)))
            );
        }
    }

    #[test]
    fn division_undoes_multiplication_beyond_a_machine_word() {
        let a = n("340282366920938463463374607431768211507");
        let b = n("18446744073709551629");
        let product = a.mul(&b).add(&n("12345"));
        assert_eq!(product.div_rem(&b), Some((a.clone(), n("12345"))));
        assert_eq!(product.sub(&a.mul(&b)), n("12345"));
        assert_eq!(a.to_string(), "340282366920938463463374607431768211507");
        assert_eq!(a.succ().pred(), Some(a));
        assert_eq!(N::default().pred(), None);
        assert_eq!(b.div_rem(&N::default()), None);
        assert_eq!(N::parse("12x"), None);
    }
}
