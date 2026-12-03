//! The player as Linux desktops know one: MPRIS, spoken over the session's D-Bus directly. Only what MPRIS asks
//! of a player is spoken: its properties got and told as they change, and the buttons called.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use super::{Now, Press};

const NAME: &str = "org.mpris.MediaPlayer2.djsugar";
const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPS: &str = "org.freedesktop.DBus.Properties";
const BUS: &str = "org.freedesktop.DBus";

/// What the desktop asks after.
#[derive(Default)]
struct Shared {
    now: Option<Now>,
    since: Option<Instant>,
}

impl Shared {
    /// Where the song is by now, in seconds.
    fn at(&self) -> f64 {
        let Some(n) = &self.now else { return 0.0 };
        n.at + if n.playing { self.since.map_or(0.0, |t| t.elapsed().as_secs_f64()) } else { 0.0 }
    }
}

pub struct Sys {
    out: Arc<Mutex<Out>>,
    shared: Arc<Mutex<Shared>>,
}

impl Sys {
    /// On the session's bus under the player's name, answering it on a thread of its own; None with no bus.
    pub fn new(presses: Sender<Press>) -> Option<Self> {
        let sock = connect()?;
        let read = sock.try_clone().ok()?;
        let out = Arc::new(Mutex::new(Out { sock, serial: 0 }));
        let shared = Arc::new(Mutex::new(Shared::default()));
        {
            let mut o = lock(&out);
            o.call(BUS, "/org/freedesktop/DBus", BUS, "Hello", "", Vec::new());
            let mut w = W::default();
            w.str(NAME);
            w.u32(4);
            o.call(BUS, "/org/freedesktop/DBus", BUS, "RequestName", "su", w.b);
        }
        let (o, s) = (out.clone(), shared.clone());
        std::thread::Builder::new().name("mpris".into()).spawn(move || serve(read, &o, &s, &presses)).ok()?;
        Some(Self { out, shared })
    }

    pub fn show(&mut self, now: Option<&Now>, jumped: bool) {
        let props = {
            let mut s = lock(&self.shared);
            s.now = now.cloned();
            s.since = Some(Instant::now());
            player(&s)
        };
        let told: Vec<_> = props.into_iter().filter(|(k, _)| matches!(*k, "PlaybackStatus" | "Metadata")).collect();
        let mut w = W::default();
        w.str(PLAYER);
        w.value(&V::Dict(told));
        w.value(&V::As(Vec::new()));
        let mut o = lock(&self.out);
        o.signal(PROPS, "PropertiesChanged", "sa{sv}as", w.b);
        if jumped && let Some(n) = now {
            let mut w = W::default();
            w.i64(micros(n.at));
            o.signal(PLAYER, "Seeked", "x", w.b);
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn micros(seconds: f64) -> i64 {
    (seconds * 1e6) as i64
}

/// The session bus, signed in to as the user this runs as.
fn connect() -> Option<UnixStream> {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS")
        .ok()
        .or_else(|| std::env::var("XDG_RUNTIME_DIR").ok().map(|d| format!("unix:path={d}/bus")))?;
    let mut sock = address.split(';').find_map(|a| {
        let a = a.strip_prefix("unix:")?;
        a.split(',').find_map(|kv| match kv.split_once('=')? {
            ("path", p) => UnixStream::connect(p).ok(),
            ("abstract", name) => {
                use std::os::linux::net::SocketAddrExt;
                let at = std::os::unix::net::SocketAddr::from_abstract_name(name).ok()?;
                UnixStream::connect_addr(&at).ok()
            }
            _ => None,
        })
    })?;
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::metadata("/proc/self").ok()?.uid().to_string();
    let hex: String = uid.bytes().map(|b| format!("{b:02x}")).collect();
    sock.write_all(format!("\0AUTH EXTERNAL {hex}\r\n").as_bytes()).ok()?;
    let mut said = Vec::new();
    let mut byte = [0u8];
    while said.last() != Some(&b'\n') && said.len() < 512 {
        sock.read_exact(&mut byte).ok()?;
        said.push(byte[0]);
    }
    said.starts_with(b"OK").then_some(())?;
    sock.write_all(b"BEGIN\r\n").ok()?;
    Some(sock)
}

/// The way out to the bus, numbering what goes.
struct Out {
    sock: UnixStream,
    serial: u32,
}

impl Out {
    fn send(&mut self, m: &Msg<'_>) {
        self.serial = self.serial.wrapping_add(1).max(1);
        let _ = self.sock.write_all(&m.encode(self.serial));
    }

    fn call(&mut self, to: &str, path: &str, iface: &str, member: &str, sig: &str, body: Vec<u8>) {
        let m = Msg {
            kind: 1,
            dest: Some(to),
            path: Some(path),
            iface: Some(iface),
            member: Some(member),
            sig,
            body,
            ..Msg::default()
        };
        self.send(&m);
    }

    fn signal(&mut self, iface: &str, member: &str, sig: &str, body: Vec<u8>) {
        let m =
            Msg { kind: 4, path: Some(PATH), iface: Some(iface), member: Some(member), sig, body, ..Msg::default() };
        self.send(&m);
    }
}

/// Answers what comes over the bus until it closes.
fn serve(mut sock: UnixStream, out: &Mutex<Out>, shared: &Mutex<Shared>, presses: &Sender<Press>) {
    let mut head = [0u8; 16];
    while sock.read_exact(&mut head).is_ok() {
        let big = head[0] == b'B';
        let word = |at: usize| {
            let b = [head[at], head[at + 1], head[at + 2], head[at + 3]];
            if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) }
        };
        let total = 16 + (word(12) as usize).next_multiple_of(8) + word(4) as usize;
        if total > 1 << 24 {
            return;
        }
        let mut whole = head.to_vec();
        whole.resize(total, 0);
        if sock.read_exact(&mut whole[16..]).is_err() {
            return;
        }
        if let Some(call) = Call::read(&whole, big)
            && let Some(reply) = answer(&call, shared, presses)
        {
            lock(out).send(&reply);
        }
    }
}

/// A method called on the player.
struct Call {
    flags: u8,
    serial: u32,
    path: String,
    iface: String,
    member: String,
    sender: String,
    args: Vec<Arg>,
}

/// What a call carries: only strings and whole numbers are asked for of a player.
#[derive(Debug, PartialEq)]
enum Arg {
    S(String),
    X(i64),
}

impl Call {
    fn read(b: &[u8], big: bool) -> Option<Self> {
        let mut r = R { b, at: 0, big };
        r.at = 1;
        let kind = r.u8()?;
        let flags = r.u8()?;
        r.at = 8;
        let serial = r.u32()?;
        let fields = r.u32()? as usize;
        if kind != 1 {
            return None;
        }
        let end = 16 + fields;
        let mut c = Self {
            flags,
            serial,
            path: String::new(),
            iface: String::new(),
            member: String::new(),
            sender: String::new(),
            args: Vec::new(),
        };
        let mut sig = String::new();
        while r.at < end {
            r.pad(8);
            let code = r.u8()?;
            let text = match r.sig()?.as_str() {
                "s" | "o" => r.str()?,
                "g" => r.sig()?,
                "u" => r.u32()?.to_string(),
                _ => return None,
            };
            match code {
                1 => c.path = text,
                2 => c.iface = text,
                3 => c.member = text,
                7 => c.sender = text,
                8 => sig = text,
                _ => {}
            }
        }
        r.at = end.next_multiple_of(8);
        for t in sig.chars() {
            match t {
                's' | 'o' => c.args.push(Arg::S(r.str()?)),
                'x' => c.args.push(Arg::X(r.i64()?)),
                // What follows cannot be read past, nor is wanted.
                _ => break,
            }
        }
        Some(c)
    }

    fn text(&self, n: usize) -> &str {
        match self.args.get(n) {
            Some(Arg::S(s)) => s,
            _ => "",
        }
    }

    fn number(&self, n: usize) -> Option<i64> {
        self.args.iter().filter_map(|a| if let Arg::X(x) = a { Some(*x) } else { None }).nth(n)
    }
}

/// The answer to `c`, if it wants one.
fn answer<'a>(c: &'a Call, shared: &Mutex<Shared>, presses: &Sender<Press>) -> Option<Msg<'a>> {
    let reply = |sig: &'a str, body: Vec<u8>| Msg {
        kind: 2,
        reply: Some(c.serial),
        dest: Some(&c.sender),
        sig,
        body,
        ..Msg::default()
    };
    let mut w = W::default();
    let msg = if c.path != PATH {
        Msg { kind: 3, error: Some("org.freedesktop.DBus.Error.UnknownObject"), ..reply("", Vec::new()) }
    } else {
        match (c.iface.as_str(), c.member.as_str()) {
            ("org.freedesktop.DBus.Peer", "Ping") | (PROPS, "Set") | (ROOT, "Raise" | "Quit") => reply("", Vec::new()),
            ("org.freedesktop.DBus.Introspectable", "Introspect") => {
                w.str(INTROSPECT);
                reply("s", w.b)
            }
            (PROPS, "Get") => {
                let props = properties(c.text(0), &lock(shared));
                match props.into_iter().find(|(k, _)| *k == c.text(1)) {
                    Some((_, v)) => {
                        w.variant(&v);
                        reply("v", w.b)
                    }
                    None => {
                        Msg { kind: 3, error: Some("org.freedesktop.DBus.Error.InvalidArgs"), ..reply("", Vec::new()) }
                    }
                }
            }
            (PROPS, "GetAll") => {
                w.value(&V::Dict(properties(c.text(0), &lock(shared))));
                reply("a{sv}", w.b)
            }
            (PLAYER | "", member) => {
                let press = match member {
                    "PlayPause" => Press::Toggle,
                    "Play" => Press::Play,
                    "Pause" | "Stop" => Press::Pause,
                    "Next" => Press::Next,
                    "Previous" => Press::Prev,
                    "Seek" => Press::Seek(lock(shared).at() + c.number(0)? as f64 / 1e6),
                    "SetPosition" => Press::Seek(c.number(0)? as f64 / 1e6),
                    "OpenUri" => return Some(reply("", Vec::new())),
                    _ => {
                        return Some(Msg {
                            kind: 3,
                            error: Some("org.freedesktop.DBus.Error.UnknownMethod"),
                            ..reply("", Vec::new())
                        });
                    }
                };
                let _ = presses.send(press);
                reply("", Vec::new())
            }
            _ => Msg { kind: 3, error: Some("org.freedesktop.DBus.Error.UnknownMethod"), ..reply("", Vec::new()) },
        }
    };
    // A caller can say it wants no answer.
    (c.flags & 1 == 0).then_some(msg)
}

/// The properties of one of the player's two faces.
fn properties(iface: &str, s: &Shared) -> Vec<(&'static str, V)> {
    match iface {
        ROOT => vec![
            ("CanQuit", V::B(false)),
            ("CanRaise", V::B(false)),
            ("HasTrackList", V::B(false)),
            ("Identity", V::S("DJ Sugar".into())),
            ("DesktopEntry", V::S("djsugar".into())),
            ("SupportedUriSchemes", V::As(Vec::new())),
            ("SupportedMimeTypes", V::As(Vec::new())),
        ],
        PLAYER => player(s),
        _ => Vec::new(),
    }
}

fn player(s: &Shared) -> Vec<(&'static str, V)> {
    let some = s.now.is_some();
    let status = match &s.now {
        Some(n) if n.playing => "Playing",
        Some(_) => "Paused",
        None => "Stopped",
    };
    vec![
        ("PlaybackStatus", V::S(status.into())),
        ("Metadata", V::Dict(s.now.as_ref().map(metadata).unwrap_or_default())),
        ("Position", V::X(micros(s.at()))),
        ("Rate", V::D(1.0)),
        ("MinimumRate", V::D(1.0)),
        ("MaximumRate", V::D(1.0)),
        ("Volume", V::D(1.0)),
        ("CanGoNext", V::B(some)),
        ("CanGoPrevious", V::B(some)),
        ("CanPlay", V::B(some)),
        ("CanPause", V::B(some)),
        ("CanSeek", V::B(some)),
        ("CanControl", V::B(true)),
    ]
}

fn metadata(n: &Now) -> Vec<(&'static str, V)> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&n.title, &n.artist).hash(&mut h);
    let mut m = vec![
        ("mpris:trackid", V::O(format!("/app/djsugar/song/s{:x}", h.finish()))),
        ("mpris:length", V::X(micros(n.length))),
        ("xesam:title", V::S(n.title.clone())),
        ("xesam:artist", V::As(vec![n.artist.clone()])),
    ];
    if let Some(p) = &n.art {
        m.push((
            "mpris:artUrl",
            V::S(format!("file://{}", p.to_string_lossy().replace('%', "%25").replace(' ', "%20"))),
        ));
    }
    m
}

const INTROSPECT: &str = r#"<node>
 <interface name="org.mpris.MediaPlayer2"><method name="Raise"/><method name="Quit"/></interface>
 <interface name="org.mpris.MediaPlayer2.Player">
  <method name="Next"/><method name="Previous"/><method name="Pause"/><method name="PlayPause"/>
  <method name="Stop"/><method name="Play"/>
  <method name="Seek"><arg name="Offset" type="x" direction="in"/></method>
  <method name="SetPosition"><arg name="TrackId" type="o" direction="in"/><arg name="Position" type="x" direction="in"/></method>
  <signal name="Seeked"><arg name="Position" type="x"/></signal>
 </interface>
 <interface name="org.freedesktop.DBus.Properties">
  <method name="Get"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
  <method name="GetAll"><arg type="s" direction="in"/><arg type="a{sv}" direction="out"/></method>
  <signal name="PropertiesChanged"><arg type="s"/><arg type="a{sv}"/><arg type="as"/></signal>
 </interface>
</node>"#;

/// A value as D-Bus carries one, of the kinds a player's properties are.
#[derive(Debug)]
enum V {
    S(String),
    O(String),
    B(bool),
    D(f64),
    X(i64),
    As(Vec<String>),
    Dict(Vec<(&'static str, V)>),
}

impl V {
    fn sig(&self) -> &'static str {
        match self {
            Self::S(_) => "s",
            Self::O(_) => "o",
            Self::B(_) => "b",
            Self::D(_) => "d",
            Self::X(_) => "x",
            Self::As(_) => "as",
            Self::Dict(_) => "a{sv}",
        }
    }
}

/// A message going out.
#[derive(Default)]
struct Msg<'a> {
    kind: u8,
    path: Option<&'a str>,
    iface: Option<&'a str>,
    member: Option<&'a str>,
    error: Option<&'a str>,
    reply: Option<u32>,
    dest: Option<&'a str>,
    sig: &'a str,
    body: Vec<u8>,
}

impl Msg<'_> {
    fn encode(&self, serial: u32) -> Vec<u8> {
        let mut w = W::default();
        w.b.extend([b'l', self.kind, 0, 1]);
        w.u32(self.body.len() as u32);
        w.u32(serial);
        let texts = [
            (1, "o", self.path),
            (2, "s", self.iface),
            (3, "s", self.member),
            (4, "s", self.error),
            (6, "s", self.dest),
        ];
        w.array(8, |w| {
            for (code, sig, text) in texts {
                if let Some(t) = text {
                    w.field(code, sig);
                    w.str(t);
                }
            }
            if let Some(r) = self.reply {
                w.field(5, "u");
                w.u32(r);
            }
            if !self.sig.is_empty() {
                w.field(8, "g");
                w.sig(self.sig);
            }
        });
        w.pad(8);
        w.b.extend(&self.body);
        w.b
    }
}

/// Writes values as D-Bus lays them out, little end first, each on its own size's boundary.
#[derive(Default)]
struct W {
    b: Vec<u8>,
}

impl W {
    fn pad(&mut self, n: usize) {
        self.b.resize(self.b.len().next_multiple_of(n), 0);
    }

    fn u32(&mut self, v: u32) {
        self.pad(4);
        self.b.extend(v.to_le_bytes());
    }

    fn i64(&mut self, v: i64) {
        self.pad(8);
        self.b.extend(v.to_le_bytes());
    }

    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.b.extend(s.as_bytes());
        self.b.push(0);
    }

    fn sig(&mut self, s: &str) {
        self.b.push(s.len() as u8);
        self.b.extend(s.as_bytes());
        self.b.push(0);
    }

    fn field(&mut self, code: u8, sig: &str) {
        self.pad(8);
        self.b.push(code);
        self.sig(sig);
    }

    /// An array of what `f` writes, its items on `align`'s boundary.
    fn array(&mut self, align: usize, f: impl FnOnce(&mut Self)) {
        self.u32(0);
        let at = self.b.len() - 4;
        self.pad(align);
        let start = self.b.len();
        f(self);
        let n = (self.b.len() - start) as u32;
        self.b[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }

    fn value(&mut self, v: &V) {
        match v {
            V::S(s) | V::O(s) => self.str(s),
            V::B(b) => self.u32(u32::from(*b)),
            V::D(d) => {
                self.pad(8);
                self.b.extend(d.to_le_bytes());
            }
            V::X(x) => self.i64(*x),
            V::As(l) => self.array(4, |w| l.iter().for_each(|s| w.str(s))),
            V::Dict(d) => self.array(8, |w| {
                for (k, v) in d {
                    w.pad(8);
                    w.str(k);
                    w.variant(v);
                }
            }),
        }
    }

    fn variant(&mut self, v: &V) {
        self.sig(v.sig());
        self.value(v);
    }
}

/// Reads values laid out as D-Bus does, in the end order the sender chose.
struct R<'a> {
    b: &'a [u8],
    at: usize,
    big: bool,
}

impl R<'_> {
    fn pad(&mut self, n: usize) {
        self.at = self.at.next_multiple_of(n);
    }

    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut v: [u8; N] = self.b.get(self.at..self.at + N)?.try_into().ok()?;
        self.at += N;
        if self.big {
            v.reverse();
        }
        Some(v)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|[v]| v)
    }

    fn u32(&mut self) -> Option<u32> {
        self.pad(4);
        self.take().map(u32::from_le_bytes)
    }

    fn i64(&mut self) -> Option<i64> {
        self.pad(8);
        self.take().map(i64::from_le_bytes)
    }

    fn bytes(&mut self, n: usize) -> Option<String> {
        let s = String::from_utf8_lossy(self.b.get(self.at..self.at + n)?).into_owned();
        self.at += n + 1;
        Some(s)
    }

    fn str(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        self.bytes(n)
    }

    fn sig(&mut self) -> Option<String> {
        let n = usize::from(self.u8()?);
        self.bytes(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_written_reads_back() {
        let mut w = W::default();
        w.str(PATH);
        w.i64(-2_500_000);
        let m = Msg {
            kind: 1,
            path: Some(PATH),
            iface: Some(PLAYER),
            member: Some("SetPosition"),
            dest: Some(NAME),
            sig: "ox",
            body: w.b,
            ..Msg::default()
        };
        let bytes = m.encode(7);
        let c = Call::read(&bytes, false).expect("a call");
        assert_eq!((c.serial, c.path.as_str(), c.iface.as_str(), c.member.as_str()), (7, PATH, PLAYER, "SetPosition"));
        assert_eq!(c.args, vec![Arg::S(PATH.into()), Arg::X(-2_500_000)]);
    }

    #[test]
    #[ignore = "needs a session bus, and dbus-send"]
    fn a_desktop_sees_the_song_and_presses_its_buttons() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut sys = Sys::new(tx).expect("a session bus");
        let now = Now {
            title: "Around the World".into(),
            artist: "Daft Punk".into(),
            length: 429.0,
            at: 12.0,
            playing: true,
            art: None,
        };
        sys.show(Some(&now), false);
        let send = |args: &[&str]| {
            let out = std::process::Command::new("dbus-send")
                .args(["--session", "--print-reply", &format!("--dest={NAME}"), PATH])
                .args(args)
                .output()
                .expect("dbus-send");
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let all = send(&[&format!("{PROPS}.GetAll"), &format!("string:{PLAYER}")]);
        for want in ["Around the World", "Daft Punk", "Playing", "429000000"] {
            assert!(all.contains(want), "{want} not in {all}");
        }
        send(&[&format!("{PLAYER}.PlayPause")]);
        send(&[&format!("{PLAYER}.Next")]);
        send(&[&format!("{PLAYER}.SetPosition"), "objpath:/app/djsugar/song/s0", "int64:60000000"]);
        let got: Vec<_> = rx.try_iter().collect();
        assert_eq!(got, vec![Press::Toggle, Press::Next, Press::Seek(60.0)]);
    }

    #[test]
    fn the_buttons_become_presses() {
        let (tx, rx) = std::sync::mpsc::channel();
        let shared = Mutex::new(Shared { now: Some(Now { at: 30.0, ..Now::default() }), since: None });
        let call = |member: &str, args| Call {
            flags: 0,
            serial: 1,
            path: PATH.into(),
            iface: PLAYER.into(),
            member: member.into(),
            sender: ":1.2".into(),
            args,
        };
        for (member, args) in [("PlayPause", vec![]), ("Next", vec![]), ("Seek", vec![Arg::X(5_000_000)])] {
            assert_eq!(answer(&call(member, args), &shared, &tx).map(|m| m.kind), Some(2));
        }
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), vec![Press::Toggle, Press::Next, Press::Seek(35.0)]);
    }
}
