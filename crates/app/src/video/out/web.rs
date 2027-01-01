//! A screen any TV, tablet or laptop on the same network shows by opening a page: this device serves the page and
//! a stream of JPEG frames to every viewer, each sent the newest frame and none queued, so slow ones never lag.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const PAGE: &str = "<!doctype html><html><head><meta name=viewport content='width=device-width,initial-scale=1'>\
<title>Screen</title><style>html,body{margin:0;height:100%;background:#000;overflow:hidden}\
img{width:100%;height:100%;object-fit:contain;display:block}</style></head>\
<body><img src='live.mjpg' alt=''><script>document.body.onclick=()=>document.documentElement.requestFullscreen&&\
document.documentElement.requestFullscreen()</script></body></html>";

#[derive(Debug, Default)]
struct Shared {
    frame: Mutex<(u64, Arc<Vec<u8>>)>,
    fresh: Condvar,
    stop: AtomicBool,
    viewers: AtomicUsize,
}

/// A running page server; dropping it stops it.
#[derive(Debug)]
pub struct Server {
    shared: Arc<Shared>,
    pub port: u16,
}

impl Server {
    /// Listens on `port` on every network the device is on; 0 takes any free port.
    pub fn start(port: u16) -> std::io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        std::thread::Builder::new().name("screen-web".into()).spawn(move || {
            while !s.stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let s = s.clone();
                        let _ =
                            std::thread::Builder::new().name("screen-viewer".into()).spawn(move || serve(stream, &s));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        })?;
        Ok(Self { shared, port })
    }

    /// Hands every viewer this JPEG as the newest frame.
    pub fn publish(&self, jpeg: &[u8]) {
        let mut f = self.shared.frame.lock().unwrap_or_else(|e| e.into_inner());
        match Arc::get_mut(&mut f.1) {
            Some(v) => {
                v.clear();
                v.extend_from_slice(jpeg);
            }
            None => f.1 = Arc::new(jpeg.to_vec()),
        }
        f.0 += 1;
        self.shared.fresh.notify_all();
    }

    /// How many are watching now: no viewers, no frames need encoding.
    pub fn viewers(&self) -> usize {
        self.shared.viewers.load(Ordering::Relaxed)
    }

    /// The page's address on this device's network, for typing in or the QR code.
    pub fn address(&self) -> String {
        let ip = local_ip().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        format!("http://{ip}:{}/", self.port)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.fresh.notify_all();
    }
}

/// The address this device is reached at on its network: the one a route out would leave from. No packet is sent.
pub fn local_ip() -> Option<IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("10.255.255.255:9").ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_unspecified())
}

fn serve(stream: TcpStream, s: &Shared) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_nodelay(true);
    let mut line = String::new();
    let mut read = BufReader::new(&stream);
    if read.read_line(&mut line).is_err() {
        return;
    }
    let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
    loop {
        let mut h = String::new();
        if read.read_line(&mut h).map_or(true, |n| n == 0) || h.trim().is_empty() {
            break;
        }
    }
    let mut out = &stream;
    match path.as_str() {
        "/" | "/index.html" => {
            let _ = write!(
                out,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE}",
                PAGE.len()
            );
        }
        "/still.jpg" => {
            let f = s.frame.lock().unwrap_or_else(|e| e.into_inner()).1.clone();
            let _ = write!(out, "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", f.len());
            let _ = out.write_all(&f);
        }
        "/live.mjpg" => {
            s.viewers.fetch_add(1, Ordering::Relaxed);
            stream_to(out, s);
            s.viewers.fetch_sub(1, Ordering::Relaxed);
        }
        _ => {
            let _ = out.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        }
    }
    // Closed gently: the answer is ended, then what the viewer still sends is read off, so it is not reset and the
    // answer lost before the viewer has read it.
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let mut rest = [0u8; 256];
    while read.read(&mut rest).is_ok_and(|n| n > 0) {}
}

fn stream_to(mut out: &TcpStream, s: &Shared) {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=frame\r\nCache-Control: no-cache\r\n\
                Connection: close\r\n\r\n";
    if out.write_all(head.as_bytes()).is_err() {
        return;
    }
    let mut seen = 0;
    while !s.stop.load(Ordering::Relaxed) {
        let f = {
            let g = s.frame.lock().unwrap_or_else(|e| e.into_inner());
            let (g, _) = s
                .fresh
                .wait_timeout_while(g, Duration::from_secs(2), |f| f.0 == seen)
                .unwrap_or_else(|e| e.into_inner());
            if g.0 == seen {
                continue;
            }
            seen = g.0;
            g.1.clone()
        };
        let part = format!("--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", f.len());
        if out
            .write_all(part.as_bytes())
            .and_then(|()| out.write_all(&f))
            .and_then(|()| out.write_all(b"\r\n"))
            .is_err()
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(port: u16, path: &str) -> TcpStream {
        let mut c = TcpStream::connect(("127.0.0.1", port)).expect("connects");
        write!(c, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").expect("asks");
        c.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
        c
    }

    #[test]
    fn the_page_is_served_with_the_live_picture_in_it() {
        let s = Server::start(0).expect("starts");
        let mut body = String::new();
        get(s.port, "/").read_to_string(&mut body).expect("reads");
        assert!(body.starts_with("HTTP/1.1 200") && body.contains("live.mjpg"));
    }

    #[test]
    fn a_viewer_is_sent_each_newest_frame_as_a_jpeg_part() {
        let s = Server::start(0).expect("starts");
        let mut c = get(s.port, "/live.mjpg");
        for _ in 0..50 {
            if s.viewers() == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(s.viewers(), 1);
        s.publish(&[0xFF, 0xD8, 1, 2, 3, 0xFF, 0xD9]);
        let mut got = vec![0u8; 512];
        let mut n = 0;
        while n < got.len() {
            let k = c.read(&mut got[n..]).expect("reads");
            n += k;
            if k == 0 || got[..n].windows(2).any(|w| w == [0xFF, 0xD9]) {
                break;
            }
        }
        let text = String::from_utf8_lossy(&got[..n]);
        assert!(text.contains("multipart/x-mixed-replace") && text.contains("Content-Length: 7"));
    }

    #[test]
    fn an_unknown_path_is_not_found() {
        let s = Server::start(0).expect("starts");
        let mut body = String::new();
        get(s.port, "/nothing").read_to_string(&mut body).expect("reads");
        assert!(body.starts_with("HTTP/1.1 404"));
    }
}
