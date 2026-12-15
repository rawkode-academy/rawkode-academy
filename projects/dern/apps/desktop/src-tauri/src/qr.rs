//! Draws the backend's QR matrix as the SVG the `WebView` shows.
//!
//! The backend returns a pairing ticket's QR code as a matrix of modules so
//! each UI draws it natively. The `WebView` draws SVG, so this module turns
//! the matrix into markup built only from numbers: nothing from the ticket
//! reaches the markup as text.

use std::fmt::Write as _;

use dern_desktop_core::state::{PairingSessionDto, QrMatrixDto};
use serde::Serialize;

/// Modules of light border around the code, as the QR specification asks.
const QUIET_ZONE: usize = 4;

/// A pairing session as the `WebView` reads it: the backend's DTO plus the
/// QR code as SVG markup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingSessionView {
    /// The backend's pairing session.
    #[serde(flatten)]
    pub session: PairingSessionDto,
    /// The ticket's QR code as SVG markup.
    pub qr_svg: Option<String>,
}

impl From<PairingSessionDto> for PairingSessionView {
    fn from(session: PairingSessionDto) -> Self {
        let qr_svg = session.qr.as_ref().map(render_svg);
        Self { session, qr_svg }
    }
}

/// The SVG markup for `matrix`: dark modules on white, with a quiet zone,
/// scaled by the viewer.
#[must_use]
pub fn render_svg(matrix: &QrMatrixDto) -> String {
    let side = matrix.width + 2 * QUIET_ZONE;
    let mut path = String::new();
    for row in 0..matrix.width {
        for column in 0..matrix.width {
            if matrix.is_dark(column, row) {
                let _ = write!(
                    path,
                    "M{x} {y}h1v1h-1z",
                    x = column + QUIET_ZONE,
                    y = row + QUIET_ZONE
                );
            }
        }
    }
    format!(
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {side} {side}" "#,
            r#"width="200" height="200" shape-rendering="crispEdges">"#,
            r##"<rect width="{side}" height="{side}" fill="#ffffff"/>"##,
            r##"<path fill="#0f172a" d="{path}"/></svg>"##
        ),
        side = side,
        path = path
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_each_dark_module_inside_the_quiet_zone() {
        let matrix = QrMatrixDto {
            width: 2,
            modules: vec![true, false, false, true],
        };
        let svg = render_svg(&matrix);
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains(r#"viewBox="0 0 10 10""#));
        assert!(svg.contains("M4 4h1v1h-1zM5 5h1v1h-1z"));
        assert!(!svg.contains("M5 4"));
    }

    #[test]
    fn the_view_keeps_the_session_and_adds_the_markup() {
        let session = PairingSessionDto {
            session_id: "sponsor:1".into(),
            mode: "sponsor".into(),
            state: "AwaitingHello".into(),
            ticket: Some("dernpair:ticket".into()),
            qr: Some(QrMatrixDto {
                width: 1,
                modules: vec![true],
            }),
            sas_code: None,
            peer_device_name: None,
            peer_device_kind: None,
            peer_device_id: None,
            error: None,
        };
        let view = PairingSessionView::from(session.clone());
        assert_eq!(view.session, session);
        let json = serde_json::to_value(&view).expect("serialize");
        assert_eq!(json["sessionId"], "sponsor:1");
        assert!(
            json["qrSvg"]
                .as_str()
                .is_some_and(|svg| svg.contains("M4 4"))
        );
    }
}
