//! Object UIDs stored on 16 bytes.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// A Kubernetes `metadata.uid` (a UUID) stored as 16 bytes instead of a 36-byte string.
///
/// The serde form is the usual hyphenated lowercase string.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Uid(pub [u8; 16]);

/// The text is not a UUID.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid uid")]
pub struct InvalidUid;

impl Uid {
    /// The all-zero UID, used when a fixture does not set one.
    pub const NIL: Uid = Uid([0; 16]);

    /// Parses `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx` (hex digits, any case).
    pub fn parse(text: &str) -> Result<Uid, InvalidUid> {
        let hex_digits: Vec<u8> = text.bytes().filter(|byte| *byte != b'-').collect();
        if text.len() != 36 || hex_digits.len() != 32 {
            return Err(InvalidUid);
        }
        let mut bytes = [0u8; 16];
        for (index, pair) in hex_digits.chunks(2).enumerate() {
            let high = hex_value(pair[0])?;
            let low = hex_value(pair[1])?;
            bytes[index] = high * 16 + low;
        }
        Ok(Uid(bytes))
    }
}

fn hex_value(digit: u8) -> Result<u8, InvalidUid> {
    match digit {
        b'0'..=b'9' => Ok(digit - b'0'),
        b'a'..=b'f' => Ok(digit - b'a' + 10),
        b'A'..=b'F' => Ok(digit - b'A' + 10),
        _ => Err(InvalidUid),
    }
}

impl fmt::Display for Uid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, byte) in self.0.iter().enumerate() {
            if matches!(index, 4 | 6 | 8 | 10) {
                formatter.write_str("-")?;
            }
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Uid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Uid({self})")
    }
}

impl TryFrom<String> for Uid {
    type Error = InvalidUid;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Uid::parse(&text)
    }
}

impl From<Uid> for String {
    fn from(uid: Uid) -> Self {
        uid.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_display_round_trip() {
        let text = "0f8e6a1c-3b2d-4c5e-9f10-a1b2c3d4e5f6";
        let uid = Uid::parse(text).unwrap();
        assert_eq!(uid.to_string(), text);
        assert_eq!(Uid::parse(&text.to_uppercase()).unwrap(), uid);
    }

    #[test]
    fn rejects_non_uuid_text() {
        assert_eq!(Uid::parse("not-a-uid"), Err(InvalidUid));
        assert_eq!(
            Uid::parse("0f8e6a1c-3b2d-4c5e-9f10-a1b2c3d4e5fz"),
            Err(InvalidUid)
        );
    }
}
