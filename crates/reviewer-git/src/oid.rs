use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::Error;

/// A full git object id (40 hex digits for SHA-1, 64 for SHA-256), lowercase.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Oid(String);

impl Oid {
    /// Validate and normalize a hex object id.
    pub fn new(hex: &str) -> Result<Self, Error> {
        let valid =
            (hex.len() == 40 || hex.len() == 64) && hex.bytes().all(|b| b.is_ascii_hexdigit());
        if valid {
            Ok(Oid(hex.to_ascii_lowercase()))
        } else {
            Err(Error::Invalid {
                what: "object id",
                value: hex.to_owned(),
            })
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The first seven digits, for display.
    pub fn short(&self) -> &str {
        &self.0[..7]
    }

    pub(crate) fn is_null(&self) -> bool {
        self.0.bytes().all(|b| b == b'0')
    }

    pub(crate) fn to_gix(&self) -> Result<gix::ObjectId, Error> {
        gix::ObjectId::from_hex(self.0.as_bytes()).map_err(|err| Error::Invalid {
            what: "object id",
            value: format!("{}: {err}", self.0),
        })
    }
}

impl fmt::Display for Oid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for Oid {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Error> {
        Oid::new(s)
    }
}

impl TryFrom<String> for Oid {
    type Error = Error;
    fn try_from(s: String) -> Result<Self, Error> {
        Oid::new(&s)
    }
}

impl From<Oid> for String {
    fn from(oid: Oid) -> String {
        oid.0
    }
}

impl AsRef<str> for Oid {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_sha1_and_sha256_hex() {
        let sha1 = "A".repeat(40);
        assert_eq!(Oid::new(&sha1).unwrap().as_str(), "a".repeat(40));
        assert!(Oid::new(&"0".repeat(64)).unwrap().is_null());
    }

    #[test]
    fn rejects_anything_else() {
        assert!(Oid::new("abc").is_err());
        assert!(Oid::new(&"g".repeat(40)).is_err());
        assert!(Oid::new("--upload-pack=x").is_err());
    }
}
