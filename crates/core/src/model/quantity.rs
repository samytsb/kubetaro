//! Kubernetes quantities: `250m`, `1.5`, `16Gi`, `1e3`.
//!
//! Only what the free room adds up is read: thousandths of a core and MiB of memory,
//! rounded up as Kubernetes rounds them. Anything that is not a quantity, a negative one
//! or one that does not fit gives `None`, never a guess.

/// Bytes of one MiB.
const MIB: u128 = 1 << 20;

/// Most digits read (a larger number does not fit any of the two units).
const MAX_DIGITS: usize = 24;

/// A CPU quantity in thousandths of a core (`250m` is 250, `2` is 2000).
pub fn cpu_milli(text: &str) -> Option<u32> {
    Quantity::parse(text)?.rounded_up(1_000, 1)
}

/// A memory quantity in MiB (`16Gi` is 16384, `1G` is 954).
pub fn memory_mib(text: &str) -> Option<u32> {
    Quantity::parse(text)?.rounded_up(1, MIB)
}

/// A quantity of storage in bytes (`10Gi` is 10737418240).
pub fn bytes(text: &str) -> Option<u64> {
    let quantity = Quantity::parse(text)?;
    let above = quantity.digits.checked_mul(quantity.scale)?;
    u64::try_from(above.div_ceil(quantity.divisor)).ok()
}

/// `digits * scale / divisor`.
struct Quantity {
    digits: u128,
    scale: u128,
    divisor: u128,
}

impl Quantity {
    fn parse(text: &str) -> Option<Quantity> {
        let text = text.strip_prefix('+').unwrap_or(text);
        let end = text
            .find(|letter: char| !letter.is_ascii_digit() && letter != '.')
            .unwrap_or(text.len());
        let (number, suffix) = text.split_at(end);
        let (whole, part) = number.split_once('.').unwrap_or((number, ""));
        let count = whole.len() + part.len();
        if count == 0 || count > MAX_DIGITS || part.contains('.') {
            return None;
        }
        let digits = whole
            .bytes()
            .chain(part.bytes())
            .fold(0u128, |value, digit| value * 10 + u128::from(digit - b'0'));
        let (scale, divisor) = suffix_of(suffix)?;
        Some(Quantity {
            digits,
            scale,
            divisor: divisor.checked_mul(ten_to(part.len())?)?,
        })
    }

    /// The quantity times `scale` over `divisor`, rounded up.
    fn rounded_up(&self, scale: u128, divisor: u128) -> Option<u32> {
        let above = self.digits.checked_mul(self.scale)?.checked_mul(scale)?;
        let below = self.divisor.checked_mul(divisor)?;
        u32::try_from(above.div_ceil(below)).ok()
    }
}

/// What a suffix multiplies by, and divides by.
fn suffix_of(suffix: &str) -> Option<(u128, u128)> {
    let binary = |power: u32| Some((1u128 << (10 * power), 1));
    let decimal = |power: usize| Some((ten_to(power)?, 1));
    match suffix {
        "" => Some((1, 1)),
        "n" => Some((1, ten_to(9)?)),
        "u" => Some((1, ten_to(6)?)),
        "m" => Some((1, ten_to(3)?)),
        "k" => decimal(3),
        "M" => decimal(6),
        "G" => decimal(9),
        "T" => decimal(12),
        "P" => decimal(15),
        "E" => decimal(18),
        "Ki" => binary(1),
        "Mi" => binary(2),
        "Gi" => binary(3),
        "Ti" => binary(4),
        "Pi" => binary(5),
        "Ei" => binary(6),
        _ => {
            // `1e3`, `1E-3`: a decimal exponent.
            let power: i32 = suffix.strip_prefix(['e', 'E'])?.parse().ok()?;
            let ten = ten_to(usize::try_from(power.unsigned_abs()).ok()?)?;
            Some(if power < 0 { (1, ten) } else { (ten, 1) })
        }
    }
}

fn ten_to(power: usize) -> Option<u128> {
    10u128.checked_pow(u32::try_from(power).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cpu_is_read_in_thousandths_of_a_core() {
        for (text, milli) in [
            ("250m", 250),
            ("2", 2_000),
            ("0.1", 100),
            ("1.5", 1_500),
            (".5", 500),
            ("3.", 3_000),
            ("+1", 1_000),
            ("100u", 1),
            ("1500000n", 2),
            ("1k", 1_000_000),
            ("1e1", 10_000),
            ("5E-1", 500),
            ("0", 0),
        ] {
            assert_eq!(cpu_milli(text), Some(milli), "{text}");
        }
    }

    #[test]
    fn a_memory_is_read_in_mebibytes() {
        for (text, mib) in [
            ("16Gi", 16_384),
            ("512Mi", 512),
            ("7875848Ki", 7_692),
            ("1.5Gi", 1_536),
            ("134217728", 128),
            ("1G", 954),
            ("128M", 123),
            ("1T", 953_675),
            ("2Ti", 2_097_152),
            ("1Pi", 1_073_741_824),
            ("1e9", 954),
            ("128974848000m", 123),
            ("1Ki", 1),
        ] {
            assert_eq!(memory_mib(text), Some(mib), "{text}");
        }
    }

    #[test]
    fn anything_else_is_not_known() {
        for text in [
            "", ".", "m", "-1", "1 Gi", "1.2.3", "1gi", "1KI", "1Kib", "one", "1e", "1e99", "9Ei",
            "é",
        ] {
            assert_eq!(memory_mib(text), None, "{text}");
        }
        assert_eq!(cpu_milli("99999999999999999999999999"), None);
    }
}
