//! Unlocks YouTube links with a scrambled signature or throttling `n` value: the player
//! script runs as it is in the app's own JavaScript engine, and its own URL builder (the
//! function that marks a link `alr=yes`) rewrites both.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use djsugar_js::{Engine, Value};

use crate::http::{agent, read};
use crate::{Error, Result};

const TIMEOUT: Duration = Duration::from_secs(30);
const AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";

/// What the player script expects of a browser, and no more.
const PRELUDE: &str = r#"
var globalThis = this;
if (typeof globalThis.XMLHttpRequest === "undefined") { globalThis.XMLHttpRequest = { prototype: {} }; }
globalThis.location = { hash: "", host: "www.youtube.com", hostname: "www.youtube.com",
  href: "https://www.youtube.com/watch?v=dQw4w9WgXcQ", origin: "https://www.youtube.com", password: "",
  pathname: "/watch", port: "", protocol: "https:", search: "?v=dQw4w9WgXcQ", username: "" };
if (typeof globalThis.document === "undefined") { globalThis.document = Object.create(null); }
if (typeof globalThis.navigator === "undefined") { globalThis.navigator = Object.create(null); }
if (typeof globalThis.self === "undefined") { globalThis.self = globalThis; }
if (typeof globalThis.window === "undefined") { globalThis.window = globalThis; }
"#;

/// A loaded player: its version and the signature timestamp the API wants with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Player {
    pub id: String,
    pub sts: u32,
}

enum Ask {
    Load(String, bool, Sender<Result<Player>>),
    Solve(bool, Option<String>, String, Sender<Result<(String, String)>>),
}

/// The engine lives on one thread, loaded once per player version.
fn worker() -> &'static Mutex<Sender<Ask>> {
    static W: OnceLock<Mutex<Sender<Ask>>> = OnceLock::new();
    W.get_or_init(|| {
        let (tx, rx) = channel::<Ask>();
        std::thread::Builder::new()
            .name("cipher".into())
            .stack_size(64 << 20)
            .spawn(move || {
                // One player per variant: the plain one, and the `tcl` one whose eight digit stamp the TV clients
                // want; each link is unlocked by the player its stamp was sent with.
                let mut players: [Option<(Player, Engine)>; 2] = [None, None];
                let mut told = [String::new(), String::new()];
                for ask in rx {
                    match ask {
                        Ask::Load(id, tcl, back) => {
                            let loaded = &mut players[usize::from(tcl)];
                            if let Some((p, _)) = loaded.as_ref().filter(|(p, _)| p.id == id) {
                                let _ = back.send(Ok(p.clone()));
                                continue;
                            }
                            let out = fetch(&id, tcl).and_then(|code| prepare(&id, &code));
                            let _ = back.send(out.map(|(p, js)| {
                                *loaded = Some((p.clone(), js));
                                p
                            }));
                        }
                        Ask::Solve(tcl, sig, n, back) => {
                            let (loaded, told) = (&players[usize::from(tcl)], &mut told[usize::from(tcl)]);
                            let out = match loaded.as_ref() {
                                Some((_, js)) => unlock(js, sig.as_deref(), &n),
                                None => Err(Error::Refused("No player loaded".into())),
                            };
                            if let Some((p, _)) = loaded.as_ref().filter(|(p, _)| *told != p.id) {
                                told.clone_from(&p.id);
                                let how = match &out {
                                    Ok((_, m)) if !m.is_empty() && *m != n => "unlocks links".to_owned(),
                                    Ok(_) => "left the n value as it was".to_owned(),
                                    Err(e) => format!("unlocked nothing: {e}"),
                                };
                                let kind = if tcl { "tcl" } else { "plain" };
                                crate::note(&format!("youtube: player {} ({kind}, stamp {}) {how}", p.id, p.sts));
                            }
                            let _ = back.send(out);
                        }
                    }
                }
            })
            .ok();
        Mutex::new(tx)
    })
}

fn ask<T>(make: impl FnOnce(Sender<Result<T>>) -> Ask) -> Result<T> {
    let (tx, rx) = channel();
    worker().lock().unwrap_or_else(PoisonError::into_inner).send(make(tx)).map_err(|_| gone())?;
    rx.recv().map_err(|_| gone())?
}

fn gone() -> Error {
    Error::Refused("The player script engine stopped".into())
}

/// How long the player last loaded is taken to be the current one without asking again.
const FRESH: Duration = Duration::from_secs(20 * 60);

/// Loads the current plain player: its version comes from the iframe API, asked at most once in twenty minutes.
pub fn load() -> Result<Player> {
    load_as(false)
}

/// Loads the current player of the `tcl` variant when `tcl`, whose stamp has eight digits, else the plain one.
pub fn load_as(tcl: bool) -> Result<Player> {
    static KNOWN: Mutex<[Option<(std::time::Instant, Player)>; 2]> = Mutex::new([None, None]);
    static LOADING: [Mutex<()>; 2] = [Mutex::new(()), Mutex::new(())];
    let i = usize::from(tcl);
    let fresh = || {
        KNOWN.lock().unwrap_or_else(PoisonError::into_inner)[i]
            .as_ref()
            .filter(|(at, _)| at.elapsed() < FRESH)
            .map(|(_, p)| p.clone())
    };
    if let Some(p) = fresh() {
        return Ok(p);
    }
    // Clients asking at once wait for one load instead of each preparing the same player again.
    let _one = LOADING[i].lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(p) = fresh() {
        return Ok(p);
    }
    let id = current_id()?;
    let at = std::time::Instant::now();
    let player = ask(|tx| Ask::Load(id, tcl, tx))?;
    if at.elapsed() >= Duration::from_millis(50) {
        crate::note(&format!("youtube: player {} ready in {} ms", player.id, at.elapsed().as_millis()));
    }
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)[i] = Some((std::time::Instant::now(), player.clone()));
    Ok(player)
}

/// The current player's version, asked of the iframe API at most once in twenty minutes for both variants.
fn current_id() -> Result<String> {
    static ID: Mutex<Option<(std::time::Instant, String)>> = Mutex::new(None);
    if let Some((_, id)) =
        ID.lock().unwrap_or_else(PoisonError::into_inner).as_ref().filter(|(at, _)| at.elapsed() < FRESH)
    {
        return Ok(id.clone());
    }
    let page = from_hosts("iframe_api", &HOSTS[..2])?;
    let id = player_id(&page).ok_or(Error::Parse("no player version"))?;
    *ID.lock().unwrap_or_else(PoisonError::into_inner) = Some((std::time::Instant::now(), id.clone()));
    Ok(id)
}

/// Unlocks one link's signature (when it has one) and `n` value with the loaded plain player.
pub fn solve(sig: Option<&str>, n: &str) -> Result<(String, String)> {
    solve_as(false, sig, n)
}

/// As [`solve`], with the player of the variant the link's stamp was sent from.
pub fn solve_as(tcl: bool, sig: Option<&str>, n: &str) -> Result<(String, String)> {
    ask(|tx| Ask::Solve(tcl, sig.map(str::to_string), n.to_string(), tx))
}

fn get(url: &str) -> std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    agent().get(url).header("User-Agent", AGENT).config().timeout_global(Some(TIMEOUT)).build().call()
}

/// Where player scripts are kept by version, so one already had is not fetched again.
static DIR: OnceLock<std::path::PathBuf> = OnceLock::new();

pub fn keep_in(dir: &std::path::Path) {
    let _ = DIR.set(dir.join("players"));
}

fn fetch(id: &str, tcl: bool) -> Result<String> {
    let kept = DIR.get().map(|d| d.join(format!("{id}{}.js", if tcl { "-tcl" } else { "" })));
    if let Some(code) = kept.as_ref().and_then(|f| std::fs::read_to_string(f).ok()) {
        return Ok(code);
    }
    let code = fetch_anew(id, tcl)?;
    if let Some(f) = kept {
        let _ = f.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(f, &code);
    }
    Ok(code)
}

fn fetch_anew(id: &str, tcl: bool) -> Result<String> {
    let name = if tcl { "tv-player-ias-tcl" } else { "tv-player-ias" };
    from_hosts(&format!("s/player/{id}/{name}.vflset/{name}.js"), &HOSTS)
}

/// Hosts serving the same player files: some networks block www but not the API host the app also uses.
/// The mobile site has the player scripts but no iframe API.
const HOSTS: [&str; 3] = ["www.youtube.com", "youtube.googleapis.com", "m.youtube.com"];

/// `path` from the first host that gives it, the last failure otherwise.
fn from_hosts(path: &str, hosts: &[&str]) -> Result<String> {
    let mut last = Error::Parse("no host");
    for h in hosts {
        match read(get(&format!("https://{h}/{path}"))) {
            Ok((200, body)) if !body.is_empty() => return Ok(body),
            Ok((s, _)) => last = Error::Status(s),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// The eight hex digit player version in the iframe API's script.
pub fn player_id(page: &str) -> Option<String> {
    let at = page.find("player\\/").map(|i| i + 8).or_else(|| page.find("player/").map(|i| i + 7))?;
    let id = page.get(at..at + 8)?;
    id.bytes().all(|b| b.is_ascii_hexdigit()).then(|| id.to_string())
}

/// The signature timestamp written in the player.
/// Five digits in a plain player, eight (the five and `001`) in a `tcl` one; `signatureTimestamp:` or `sts:`.
pub fn sts(code: &str) -> Option<u32> {
    ["signatureTimestamp", "sts"].iter().find_map(|key| {
        code.match_indices(key).find_map(|(at, _)| {
            let rest = code[at + key.len()..].trim_start().strip_prefix(':')?.trim_start();
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            (5..=8).contains(&digits.len()).then(|| digits.parse().ok()).flatten()
        })
    })
}

/// The URL builder: the function one of whose own statements is `x.set("alr","yes")`.
/// Returns its name as the player's scope knows it.
pub fn builder(code: &str) -> Option<&str> {
    let mut from = 0;
    while let Some(i) = code[from..].find(".set(\"alr\",\"yes\")").map(|i| i + from) {
        from = i + 1;
        // A statement of its own: `;x.set(...);` or `{x.set(...);`.
        let head = code[..i].trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$');
        if !matches!(head.chars().last(), Some(';' | '{')) || !code[i..].starts_with(".set(\"alr\",\"yes\");") {
            continue;
        }
        let start = code[..i].rfind("function ")?;
        let name = &code[start + 9..];
        let name = &name[..name.find('(')?];
        if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$') {
            // The function must still be open where the statement sits.
            let body = &code[start..i];
            let depth = body.bytes().fold(0i32, |d, b| d + i32::from(b == b'{') - i32::from(b == b'}'));
            if depth == 1 {
                return Some(name);
            }
        }
    }
    None
}

/// The URL builder of a player whose strings are kept in a pool (the `tcl` players since December): the
/// function that makes a `new` URL with `true` and calls `.set("alr","yes")` by places in the pool, xor'd
/// with a key, and the leading numbers a call of it hands that key in with. After yt-dlp-ejs 0.9.0.
pub fn pool_builder(code: &str) -> Option<(String, Vec<i64>)> {
    let [set, alr, yes] = string_pool(code)?;
    let mut i = 0;
    while let Some(at) = code[i..].find("](").map(|x| x + i) {
        i = at + 1;
        // The property: `pool[n^key]` or `n`, read back to its opening bracket.
        let Some(open) = opening(code, at) else { continue };
        let Some((k1, x1)) = position(&code[open + 1..at]) else { continue };
        let args = &code[at + 2..];
        let Some(close) = args.find(')').filter(|&c| c < 200) else { continue };
        let mut parts = args[..close].splitn(3, ',');
        let (Some(a), Some(c)) = (parts.next(), parts.next()) else { continue };
        let (Some((k2, x2)), Some((k3, x3))) = (position(a), position(c)) else { continue };
        if (k1 ^ k2) != (set ^ alr) || (k2 ^ k3) != (alr ^ yes) {
            continue;
        }
        let Some((start, name)) = enclosing(code, at) else { continue };
        let body = &code[start..at];
        if !body.contains("new ") || !(body.contains(",!0)") || body.contains(",true)")) {
            continue;
        }
        if !(x1 || x2 || x3) {
            return Some((name, Vec::new()));
        }
        if let Some(lead) = key_args(code, &name, k1 ^ set) {
            return Some((name, lead));
        }
    }
    None
}

/// Where the `[` is that the `]` at `at` closes.
fn opening(code: &str, at: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (j, b) in code.as_bytes()[..=at].iter().enumerate().rev().take(120) {
        match b {
            b']' => depth += 1,
            b'[' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            _ => {}
        }
    }
    None
}

/// The places of `set`, `alr` and `yes` in the player's pool of strings, `"..".split(";")` near its top.
fn string_pool(code: &str) -> Option<[i64; 3]> {
    let mut from = 0;
    while let Some(at) = code[from..].find(".split(").map(|x| x + from) {
        from = at + 1;
        let Some(q) = code[..at].chars().last().filter(|c| *c == '"' || *c == '\'') else { continue };
        let end = at - 1;
        // Back to the opening quote, past escaped ones.
        let mut s = end;
        let open = loop {
            let Some(o) = code[..s].rfind(q) else { break None };
            if !code[..o].ends_with('\\') {
                break Some(o);
            }
            s = o;
        };
        let Some(open) = open else { continue };
        let text = &code[open + 1..end];
        let rest = &code[at + 7..];
        let Some(rest) = rest.strip_prefix(['"', '\'']) else { continue };
        let Some(delim) = rest.find(['"', '\'']).map(|e| &rest[..e]) else { continue };
        if delim.is_empty() || text.len() < 2000 {
            continue;
        }
        let items: Vec<&str> = text.split(delim).collect();
        let place = |w: &str| items.iter().position(|x| *x == w).and_then(|p| i64::try_from(p).ok());
        if let (Some(a), Some(b), Some(c)) = (place("set"), place("alr"), place("yes")) {
            return Some([a, b, c]);
        }
    }
    None
}

/// A number written as `n`, `x^n`, `n^x` or `pool[...]` of those; with whether a key xor'd it.
fn position(t: &str) -> Option<(i64, bool)> {
    let t = t.trim();
    if let Some(inner) = t.strip_suffix(']') {
        let open = inner.find('[')?;
        let head = &inner[..open];
        if head.is_empty() || !head.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$') {
            return None;
        }
        return position(&inner[open + 1..]);
    }
    let num = |s: &str| s.trim().parse::<i64>().ok();
    if let Some(n) = num(t) {
        return Some((n, false));
    }
    let (a, b) = t.split_once('^')?;
    let ident =
        |s: &str| !s.is_empty() && s.trim().bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$');
    match (num(a), num(b)) {
        (Some(n), None) if ident(b) => Some((n, true)),
        (None, Some(n)) if ident(a) => Some((n, true)),
        _ => None,
    }
}

/// The function still open at `at`: where its text starts, and its name.
fn enclosing(code: &str, at: usize) -> Option<(usize, String)> {
    let mut end = at;
    while let Some(start) = code[..end].rfind("function") {
        end = start;
        let body = &code[start..at];
        let depth = body.bytes().fold(0i32, |d, b| d + i32::from(b == b'{') - i32::from(b == b'}'));
        if depth < 1 {
            continue;
        }
        let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
        let after = code[start + 8..].trim_start();
        let named: String = after.bytes().take_while(|&b| word(b)).map(char::from).collect();
        if !named.is_empty() {
            return Some((start, named));
        }
        // `name=function(`
        let before = code[..start].trim_end().strip_suffix('=')?.trim_end();
        let n = before.bytes().rev().take_while(|&b| word(b)).count();
        let name = &before[before.len() - n..];
        return (!name.is_empty()).then(|| (start, name.to_owned()));
    }
    None
}

/// The leading numbers a call of `name` hands its key in with: two whose xor, sum or difference is `key`, or
/// the key itself.
fn key_args(code: &str, name: &str, key: i64) -> Option<Vec<i64>> {
    let call = format!("{name}(");
    let mut from = 0;
    while let Some(at) = code[from..].find(&call).map(|x| x + from) {
        from = at + 1;
        let prev = code[..at].bytes().last();
        if prev.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b == b'.') {
            continue;
        }
        let args = &code[at + call.len()..];
        let args = &args[..args.find(')').unwrap_or(0).min(80)];
        let mut nums = args.split(',').map(|a| a.trim().parse::<i64>().ok());
        match (nums.next().flatten(), nums.next().flatten()) {
            (Some(a), Some(b)) if a ^ b == key || a + b == key || a - b == key => return Some(vec![a, b]),
            (Some(a), _) if a == key => return Some(vec![a]),
            _ => {}
        }
    }
    None
}

/// Runs the player with the unlock function handed out of its scope.
fn prepare(id: &str, code: &str) -> Result<(Player, Engine)> {
    let (name, lead, how) = match builder(code) {
        Some(n) => (n.to_owned(), Vec::new(), "plain"),
        None => {
            let (n, a) = pool_builder(code).ok_or(Error::Parse("no URL builder in the player"))?;
            (n, a, "tcl, by its pool of strings")
        }
    };
    crate::note(&format!("youtube: player {id} is {how}, its URL builder {name}{lead:?}"));
    let lead: String = lead.iter().map(|n| format!("{n}, ")).collect();
    let sts = sts(code).ok_or(Error::Parse("no signature timestamp in the player"))?;
    let end = code.rfind("})").ok_or(Error::Parse("player is not one function"))?;
    let hand_out = format!(
        r#";globalThis.__unlock = function (sig, n) {{
  var u = {name}({lead}"https://youtube.com/watch?v=dQw4w9WgXcQ", "s", sig ? encodeURIComponent(sig) : undefined);
  u.set("n", n);
  var p = Object.getPrototypeOf(u);
  var ks = Object.keys(p).concat(Object.getOwnPropertyNames(p));
  for (var i = 0; i < ks.length; i++) {{
    if (["constructor", "set", "get", "clone"].indexOf(ks[i]) < 0) {{ u[ks[i]](); break; }}
  }}
  var s = u.get("s");
  return [s ? decodeURIComponent(s) : "", u.get("n") || ""];
}};"#
    );
    let script = format!("{PRELUDE}{}{hand_out}{}", &code[..end], &code[end..]);
    let js = Engine::new();
    js.eval(&script).map_err(|e| Error::Refused(format!("player script: {e}")))?;
    Ok((Player { id: id.to_string(), sts }, js))
}

fn unlock(js: &Engine, sig: Option<&str>, n: &str) -> Result<(String, String)> {
    let refused = |e: djsugar_js::Error| Error::Refused(format!("unlock: {e}"));
    let f = js.get(&Value::Obj(js.global().clone()), "__unlock").map_err(refused)?;
    let sig = sig.map_or(Value::Undefined, Value::str);
    let out = js.call(&f, Value::Undefined, &[sig, Value::str(n)]).map_err(refused)?;
    let field = |i: &str| -> Result<String> {
        let v = js.get(&out, i).map_err(refused)?;
        Ok(if matches!(v, Value::Str(_)) { js.to_string(&v).map_err(refused)? } else { String::new() })
    };
    Ok((field("0")?, field("1")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_player_version_and_builder() {
        assert_eq!(
            player_id(r#"var u="https:\/\/www.youtube.com\/s\/player\/b485e332\/www-widgetapi""#).as_deref(),
            Some("b485e332")
        );
        let code = "x;function Ab(a){return a.get(\"alr\")||a.set(\"alr\",\"yes\")}\nfunction lS(a,b){b=b||\"\";a=new P(a);a.set(\"alr\",\"yes\");return a}var q={signatureTimestamp:20779}";
        assert_eq!(builder(code), Some("lS"));
        assert_eq!(sts(code), Some(20779));
    }

    /// The answers the reference solver gives for player b485e332.
    #[test]
    #[ignore = "network: downloads a 2.5 MB player script"]
    fn unlocks_like_the_reference() {
        let code = fetch("b485e332", false).unwrap();
        let t = std::time::Instant::now();
        let (p, js) = prepare("b485e332", &code).unwrap();
        eprintln!("prepared in {:?}", t.elapsed());
        assert_eq!(p.sts, 20779);
        let t = std::time::Instant::now();
        assert_eq!(unlock(&js, None, "abcdEFGHijklMN12").unwrap().1, "BOclaP_AI5tVz");
        assert_eq!(unlock(&js, None, "Zx9_-QwErTyUiOp0").unwrap().1, "GLrwDyCyqmVoA");
        let sig =
            "AAAAAAAAAAabcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_abcdefghijklmnopqrstuvwxyzAB";
        let want =
            "AAAAAAAAtabcdefghijklmnopqrsWuvwxyzABCDAFGHIJKLMNOPQRSTUVEXYZ0123456789-_abcdefghijklmnopqrstuvwxyzAB";
        assert_eq!(
            unlock(&js, Some(sig), "abcdEFGHijklMN12").unwrap(),
            (want.to_string(), "BOclaP_AI5tVz".to_string())
        );
        eprintln!("solved in {:?}", t.elapsed());
    }

    #[test]
    fn finds_a_tcl_players_builder_by_its_pool() {
        // As the tv tcl player of e03ac44d has it: the pool split on `{`, its builder handed a key by two numbers.
        let mut words: Vec<String> = (0..600).map(|i| format!("w{i}")).collect();
        words[224] = "set".into();
        words[2447 % 600] = "alr".into();
        words[1171 % 600] = "yes".into();
        let (set, alr, yes) = (224i64, (2447 % 600) as i64, (1171 % 600) as i64);
        let key = 8162i64;
        let code = format!(
            "(function(){{var d='{}'.split(\"{{\");var C=[];qk=function(a,b,c){{var g=b^a;var h=new Bb(c,!0);\
             h[d[g^{}]](d[g^{}],d[g^{}]);return h}};X=qk(5,8167,u)}})",
            words.join("{"),
            set ^ key,
            alr ^ key,
            yes ^ key
        );
        assert_eq!(pool_builder(&code), Some(("qk".to_owned(), vec![5, 8167])));
        assert_eq!(sts("x={sts:20802001,y:1}"), Some(20_802_001));
    }
}
