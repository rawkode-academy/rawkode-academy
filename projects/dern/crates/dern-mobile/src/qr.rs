//! QR codes as a matrix of modules, for the pairing ticket and Shamir shares,
//! so no client carries its own QR encoder.

use zeroize::Zeroizing;

use crate::{DernError, Result};

/// A QR code: `width` rows of `width` modules, row by row, `true` for dark.
/// Draw it with a quiet zone of at least four modules around it.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct QrMatrix {
    /// Modules per side.
    pub width: u32,
    /// `width * width` modules, row by row; `true` is dark.
    pub modules: Vec<bool>,
}

impl std::fmt::Debug for QrMatrix {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The modules encode the text, which may be a secret.
        f.debug_struct("QrMatrix")
            .field("width", &self.width)
            .finish_non_exhaustive()
    }
}

/// Encodes `text` (a pairing ticket or a Shamir share) as a QR code at the
/// smallest version that holds it, with medium error correction.
#[uniffi::export]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes arguments by value.
pub fn qr_matrix(text: String) -> Result<QrMatrix> {
    let text = Zeroizing::new(text);
    let code = qrcode::QrCode::new(text.as_bytes())
        .map_err(|e| DernError::new(format!("cannot encode this as a QR code: {e}")))?;
    let width = code.width();
    Ok(QrMatrix {
        width: u32::try_from(width).map_err(|_| DernError::new("QR code too large"))?,
        modules: code
            .to_colors()
            .into_iter()
            .map(|color| color == qrcode::Color::Dark)
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the 7x7 finder pattern sits at `(row, column)`.
    fn finder_at(m: &QrMatrix, row: usize, column: usize) -> bool {
        let width = m.width as usize;
        (0..7).all(|r| {
            (0..7).all(|c| {
                let ring = r == 0 || r == 6 || c == 0 || c == 6;
                let centre = (2..=4).contains(&r) && (2..=4).contains(&c);
                m.modules[(row + r) * width + column + c] == (ring || centre)
            })
        })
    }

    #[test]
    fn a_share_encodes_as_a_square_with_three_finders() {
        let share = format!("dern-share:{}", "A".repeat(300));
        let m = qr_matrix(share).unwrap();
        let width = m.width as usize;
        assert_eq!(m.modules.len(), width * width);
        // Version v is 17 + 4v modules wide.
        assert!(width >= 21 && (width - 17).is_multiple_of(4));
        assert!(finder_at(&m, 0, 0));
        assert!(finder_at(&m, 0, width - 7));
        assert!(finder_at(&m, width - 7, 0));
        // The dark module of every version.
        assert!(m.modules[(width - 8) * width + 8]);
    }

    #[test]
    fn the_matrix_is_the_qrcode_crates_and_too_much_text_is_refused() {
        let m = qr_matrix("dern-pair:ticket".into()).unwrap();
        let reference = qrcode::QrCode::new(b"dern-pair:ticket").unwrap();
        assert_eq!(m.width as usize, reference.width());
        assert!(
            m.modules
                .iter()
                .zip(reference.to_colors())
                .all(|(&dark, color)| dark == (color == qrcode::Color::Dark))
        );
        assert!(!format!("{m:?}").contains("modules"));
        assert!(qr_matrix("x".repeat(8_000)).is_err());
    }
}
