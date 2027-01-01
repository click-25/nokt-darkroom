//! Source-space coverage from local inference. History entries share immutable pixels.
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "EncodedMask", into = "EncodedMask")]
pub struct SemanticMask {
    width: u32,
    height: u32,
    alpha: Arc<[u8]>,
}

impl SemanticMask {
    #[must_use]
    pub fn new(width: u32, height: u32, alpha: Vec<u8>) -> Option<Self> {
        let len = Self::length(width, height)?;
        (alpha.len() == len).then(|| Self {
            width,
            height,
            alpha: alpha.into(),
        })
    }

    fn length(width: u32, height: u32) -> Option<usize> {
        ((1..=1024).contains(&width) && (1..=1024).contains(&height))
            .then(|| (width * height) as usize)
    }

    #[must_use]
    pub const fn size(&self) -> [u32; 2] {
        [self.width, self.height]
    }

    #[must_use]
    pub fn alpha(&self) -> &[u8] {
        &self.alpha
    }
}

// Hex keeps pretty-printed JSON bounded to two ASCII bytes per pixel, with no codec dependency.
#[derive(Serialize, Deserialize)]
struct EncodedMask {
    width: u32,
    height: u32,
    alpha_hex: String,
}

impl From<SemanticMask> for EncodedMask {
    fn from(mask: SemanticMask) -> Self {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut alpha_hex = String::with_capacity(mask.alpha.len() * 2);
        for &v in mask.alpha.iter() {
            alpha_hex.push(char::from(DIGITS[usize::from(v >> 4)]));
            alpha_hex.push(char::from(DIGITS[usize::from(v & 15)]));
        }
        Self {
            width: mask.width,
            height: mask.height,
            alpha_hex,
        }
    }
}

impl TryFrom<EncodedMask> for SemanticMask {
    type Error = &'static str;

    fn try_from(encoded: EncodedMask) -> Result<Self, Self::Error> {
        let EncodedMask {
            width,
            height,
            alpha_hex,
        } = encoded;
        let len = Self::length(width, height).ok_or("invalid semantic mask dimensions")?;
        if alpha_hex.len() != len * 2 || !alpha_hex.is_ascii() {
            return Err("invalid semantic mask size");
        }
        let mut alpha = Vec::with_capacity(len);
        for i in (0..alpha_hex.len()).step_by(2) {
            alpha.push(
                u8::from_str_radix(&alpha_hex[i..i + 2], 16)
                    .map_err(|_| "invalid semantic mask pixel")?,
            );
        }
        Self::new(width, height, alpha).ok_or("invalid semantic mask")
    }
}
