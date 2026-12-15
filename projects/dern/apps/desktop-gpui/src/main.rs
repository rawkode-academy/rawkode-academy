//! WP-0 build spike: opens one GPUI window to prove that the exact `gpui` and
//! `gpui_platform` pins build and run on Linux. It holds no Dern code.
//!
//! `--smoke` prints `window opened` once the first frame has been drawn and
//! quits, for headless checks under `weston --backend=headless` or `xvfb-run`.

use gpui::{App, Bounds, WindowBounds, WindowOptions, prelude::*, px, size};

mod hello;

use hello::Hello;

fn main() {
    let smoke = std::env::args()
        .skip(1)
        .any(|argument| argument == "--smoke");
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(480.0), px(320.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some("academy.rawkode.Dern".into()),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            if smoke {
                window.on_next_frame(|_, cx| {
                    println!("window opened");
                    cx.quit();
                });
            }
            cx.new(|_| Hello::new())
        });
        cx.spawn(async move |_| {
            if let Err(error) = opened.await {
                eprintln!("could not open the window: {error:#}");
                std::process::exit(1);
            }
        })
        .detach();
        cx.activate(true);
    });
}
