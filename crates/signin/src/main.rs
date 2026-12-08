//! A service's own sign-in page in a window, as the phone shows it over the app. Once the service's sign-in
//! cookie is set, all its cookies are written to the file the app waits for and the window closes; closed
//! early, the file is written empty.
//!
//! Usage: djsugar-signin URL HOST COOKIE WIDE OUT

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

/// A page that signs in without loading another gives no other sign than its cookies.
const CHECK: Duration = Duration::from_secs(1);

/// A phone's browser, for the services whose desktop site will not sign in in a small window.
const PHONE: &str =
    "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Mobile Safari/537.36";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [url, host, cookie, wide, out] = args.as_slice() else {
        eprintln!("usage: djsugar-signin URL HOST COOKIE WIDE OUT");
        std::process::exit(2);
    };
    let (host, cookie, out) = (format!("https://{host}"), cookie.clone(), PathBuf::from(out));

    let event_loop = EventLoopBuilder::new().build();
    let (w, h) = if wide == "1" { (1000.0, 760.0) } else { (460.0, 760.0) };
    let window = WindowBuilder::new()
        .with_title("Sign in - DJ Sugar")
        .with_inner_size(tao::dpi::LogicalSize::new(w, h))
        .build(&event_loop)
        .expect("a window");
    // A fresh session every time: one left from before would sign in at once as the same account.
    let mut builder = WebViewBuilder::new().with_url(url).with_incognito(true);
    if wide != "1" {
        builder = builder.with_user_agent(PHONE);
    }
    #[cfg(not(target_os = "linux"))]
    let view = builder.build(&window).expect("a web view");
    #[cfg(target_os = "linux")]
    let view = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("a box")).expect("a web view")
    };

    let mut answered = false;
    event_loop.run(move |event, _, flow| {
        let _ = &window;
        *flow = ControlFlow::WaitUntil(Instant::now() + CHECK);
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                answer(&out, "");
                *flow = ControlFlow::Exit;
            }
            Event::NewEvents(_) if !answered => {
                let Ok(all) = view.cookies_for_url(&host) else { return };
                if !all.iter().any(|c| c.name() == cookie && !c.value().is_empty()) {
                    return;
                }
                let text: Vec<String> = all.iter().map(|c| format!("{}={}", c.name(), c.value())).collect();
                answer(&out, &text.join("; "));
                answered = true;
                *flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

/// Writes the answer whole under another name first, so the app never reads half of one.
fn answer(out: &Path, cookies: &str) {
    let part = out.with_extension("part");
    if std::fs::write(&part, cookies).is_ok() {
        let _ = std::fs::rename(&part, out);
    }
}
