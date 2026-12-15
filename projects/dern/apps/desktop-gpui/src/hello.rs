//! The spike's only view.

use gpui::{Context, SharedString, Window, div, prelude::*, rgb};

/// Names the greeting's element so tests can find where it was laid out.
/// Selectors are recorded only in debug builds of tests.
const GREETING_SELECTOR: &str = "greeting";

/// A view that shows one line of text.
pub struct Hello {
    text: SharedString,
}

impl Hello {
    /// Creates the view with its greeting.
    pub fn new() -> Self {
        Self {
            text: "Dern on GPUI".into(),
        }
    }
}

impl Render for Hello {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .justify_center()
            .items_center()
            .bg(rgb(0x1e_1e_2e))
            .text_xl()
            .text_color(rgb(0xcd_d6_f4))
            .child(
                div()
                    .debug_selector(|| GREETING_SELECTOR.into())
                    .child(self.text.clone()),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext, WindowOptions, prelude::*, px};

    use super::{GREETING_SELECTOR, Hello};

    #[gpui::test]
    async fn view_holds_the_greeting(cx: &mut TestAppContext) {
        let window = cx
            .update(|cx| cx.open_window(WindowOptions::default(), |_, cx| cx.new(|_| Hello::new())))
            .await
            .unwrap();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let hello = window.root(&mut cx).unwrap();
        cx.run_until_parked();
        let text = hello.read_with(&cx, |hello, _| hello.text.clone());
        assert_eq!(text.as_ref(), "Dern on GPUI");
    }

    // Release builds do not record debug selectors, so this needs a debug
    // build (`nix build .#dern-gpui` runs its tests in debug).
    #[gpui::test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "debug selectors are recorded only in debug builds"
    )]
    async fn window_paints_the_greeting(cx: &mut TestAppContext) {
        let window = cx
            .update(|cx| cx.open_window(WindowOptions::default(), |_, cx| cx.new(|_| Hello::new())))
            .await
            .unwrap();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();

        // The greeting's element was laid out and painted in the last drawn
        // frame, inside the window and with a size of its own.
        let greeting = cx
            .debug_bounds(GREETING_SELECTOR)
            .expect("the greeting was not painted in the last frame");
        let viewport = cx.update(|window, _| window.viewport_size());
        assert!(greeting.size.width > px(0.0) && greeting.size.height > px(0.0));
        assert!(greeting.origin.x >= px(0.0) && greeting.origin.y >= px(0.0));
        assert!(greeting.bottom_right().x <= viewport.width);
        assert!(greeting.bottom_right().y <= viewport.height);
    }
}
