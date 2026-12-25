//! A service's sign-in page in a window: once its sign-in cookie is set, its cookies go to the file the app
//! waits for and the window closes; closed early, the file is written empty. Run as: URL HOST COOKIE WIDE OUT.
//! Run as `--mint AGENT SCRIPT` it is the app's unseen token page instead (see `mint`).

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
    if let [flag, agent, script] = args.as_slice()
        && flag == "--mint"
    {
        mint(agent, script);
    }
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

/// What the reader of the app's lines hands the window's loop.
enum Line {
    Eval(String),
    Gone,
}

/// The app's unseen token page: a youtube.com page that runs SCRIPT at its start, so the attestation script sees
/// the site's origin. Each line read is a script to run; each message the page sends goes out as one line.
fn mint(agent: &str, script: &str) -> ! {
    use std::io::{BufRead, Write};
    use tao::event_loop::EventLoopProxy;

    let event_loop = EventLoopBuilder::<Line>::with_user_event().build();
    let proxy: EventLoopProxy<Line> = event_loop.create_proxy();
    let loaded = event_loop.create_proxy();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(js) = line else { break };
            if proxy.send_event(Line::Eval(js)).is_err() {
                return;
            }
        }
        let _ = proxy.send_event(Line::Gone);
    });
    let window = WindowBuilder::new()
        .with_title("DJ Sugar")
        .with_visible(false)
        .with_inner_size(tao::dpi::LogicalSize::new(320.0, 240.0))
        .build(&event_loop)
        .expect("a window");
    let say = |t: String| {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{}", t.replace(['\n', '\r'], " "));
        let _ = out.flush();
    };
    let builder = WebViewBuilder::new()
        .with_url("https://www.youtube.com/robots.txt")
        .with_incognito(true)
        .with_user_agent(agent)
        .with_initialization_script_for_main_only(script, true)
        .with_ipc_handler(move |r| say(r.into_body()))
        // Said again once loaded, in case the message channel came after the script at the start.
        .with_on_page_load_handler(move |e, _| {
            if matches!(e, wry::PageLoadEvent::Finished) {
                let _ = loaded.send_event(Line::Eval("say('ready');".into()));
            }
        });
    #[cfg(not(target_os = "linux"))]
    let view = builder.build(&window).expect("a web view");
    #[cfg(target_os = "linux")]
    let view = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("a box")).expect("a web view")
    };
    event_loop.run(move |event, _, flow| {
        let _ = &window;
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Line::Eval(js)) => {
                let _ = view.evaluate_script(&js);
            }
            Event::UserEvent(Line::Gone) => *flow = ControlFlow::Exit,
            _ => {}
        }
    })
}
