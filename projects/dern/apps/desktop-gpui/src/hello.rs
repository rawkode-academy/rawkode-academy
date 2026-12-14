//! The spike's only view.

use gpui::{Context, SharedString, Window, div, prelude::*, rgb};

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
            .child(self.text.clone())
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext, WindowOptions, prelude::*};

    use super::Hello;

    #[gpui::test]
    async fn window_renders_the_greeting(cx: &mut TestAppContext) {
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
}
