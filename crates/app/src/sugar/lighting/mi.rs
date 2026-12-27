//! Adding a Mi bulb: the account sign-in with its server region, the captcha or code the account may ask for,
//! the account's lights by room to tap, or the bulb's address and token typed by hand.

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::{ACCENT, AMBER, BODY, LABEL, Lx, SOFT, TOUCH, chip, chip_width, chips, hit};
use crate::lights::{MiField, MiStep, Typing};
use crate::state::{State, Target};
use crate::theme;
use djsugar_light::home::micloud::Region;

/// The boxes in the order their taps name them.
pub(super) const FIELDS: [MiField; 5] =
    [MiField::User, MiField::Password, MiField::Answer, MiField::Ip, MiField::Token];

/// The flow drawn from `y` between `left` and `right`; gives where it ends.
pub(super) fn panel(p: &mut Painter, s: &mut State, left: f32, right: f32, mut y: f32) -> f32 {
    let w = right - left;
    let title = match &s.lights.mi.step {
        MiStep::Account => "ADD MI BULB: SIGN IN WITH YOUR MI ACCOUNT",
        MiStep::Captcha(..) => "TYPE THE LETTERS IN THE PICTURE",
        MiStep::Code(_) => "TYPE THE CODE THE ACCOUNT SENT",
        MiStep::Bulbs => "TAP YOUR BULB: IT FLASHES WHEN ADDED",
        MiStep::Manual => "ADD MI BULB BY ITS ADDRESS AND TOKEN",
        MiStep::Busy(_) | MiStep::Closed => "ADD MI BULB",
    };
    p.text_in(left, y + 10.0, w, LABEL, title);
    y += 18.0;
    let cancel = ("CANCEL", false, ACCENT, Lx::MiClose);
    let buttons: Vec<(&str, bool, u32, Lx)> = match &s.lights.mi.step {
        MiStep::Account => {
            let region = s.lights.mi.region;
            let names: Vec<String> = Region::ALL.iter().map(|r| r.name().to_uppercase()).collect();
            let items: Vec<_> = names
                .iter()
                .enumerate()
                .map(|(i, n)| (n.as_str(), i == region, ACCENT, Lx::MiRegion(i as u8)))
                .collect();
            let (_, last) = chips(p, s, left, y, right, &items);
            y = last + TOUCH + 6.0;
            y = boxed(p, s, left, w, y, MiField::User, "Mi account e-mail, phone or ID");
            y = boxed(p, s, left, w, y, MiField::Password, "Password (kept only for this sign-in)");
            vec![("SIGN IN", true, ACCENT, Lx::MiGo), ("USE IP AND TOKEN", false, ACCENT, Lx::MiManual), cancel]
        }
        MiStep::Busy(words) => {
            p.text_in(left, y + 14.0, w, BODY, &format!("{words}..."));
            y += 22.0;
            vec![cancel]
        }
        MiStep::Captcha(key, pw, ph, rgba) => {
            let h = 64.0;
            let pw_on = (*pw as f32 * h / (*ph).max(1) as f32).min(w);
            if !p.picture(*key, left, y, pw_on, h, 6.0, sugar_ui::rgb(0xffffff)) {
                p.pictures.set(*key, *pw, *ph, rgba);
                p.picture(*key, left, y, pw_on, h, 6.0, sugar_ui::rgb(0xffffff));
            }
            y += h + 6.0;
            y = boxed(p, s, left, w, y, MiField::Answer, "Letters, as shown");
            vec![("SEND", true, ACCENT, Lx::MiGo), cancel]
        }
        MiStep::Code(by) => {
            p.text_in(left, y + 14.0, w, SOFT, &format!("Your Mi account sent a code by {by}"));
            y += 22.0;
            y = boxed(p, s, left, w, y, MiField::Answer, "Code");
            vec![("SEND", true, ACCENT, Lx::MiGo), cancel]
        }
        MiStep::Bulbs => {
            y = bulbs(p, s, left, w, y);
            vec![("USE IP AND TOKEN", false, ACCENT, Lx::MiManual), cancel]
        }
        MiStep::Manual => {
            y = boxed(p, s, left, w, y, MiField::Ip, "Bulb address, like 192.168.1.40");
            y = boxed(p, s, left, w, y, MiField::Token, "Token: 32 letters and digits");
            vec![("ADD", true, ACCENT, Lx::MiGo), ("SIGN IN INSTEAD", false, ACCENT, Lx::Mi), cancel]
        }
        MiStep::Closed => return y,
    };
    let (_, last) = chips(p, s, left, y, right, &buttons);
    last + TOUCH + 8.0
}

/// The account's lights, one row each with its room, a Bluetooth one marked as out of reach.
fn bulbs(p: &mut Painter, s: &mut State, left: f32, w: f32, mut y: f32) -> f32 {
    for i in 0..s.lights.mi.bulbs.len().min(8) {
        let d = s.lights.mi.bulbs[i].clone();
        let row = Rect::new(left, y, w, TOUCH);
        p.rect(row.x, row.y, row.w, row.h, 8.0, theme::PANEL);
        let (label, colour) = if d.on_wifi() { ("ADD", ACCENT) } else { ("BLUETOOTH", AMBER) };
        let aw = chip_width(p, label);
        let room = if d.room.is_empty() { String::new() } else { format!("  {}", d.room) };
        p.text_in(row.x + 12.0, row.y + 20.0, row.w - aw - 24.0, BODY, &format!("{}{room}", d.name));
        let state = if d.online { "" } else { "  offline" };
        p.text_in(row.x + 12.0, row.y + 38.0, row.w - aw - 24.0, SOFT, &format!("{}  {}{state}", d.model, d.ip));
        chip(p, s, Rect::new(row.x + row.w - aw, row.y, aw, TOUCH), label, false, colour, Lx::MiBulb(i as u16));
        y += TOUCH + 4.0;
    }
    y + 2.0
}

/// A box of the flow; passwords and tokens show as stars.
fn boxed(p: &mut Painter, s: &mut State, x: f32, w: f32, y: f32, f: MiField, empty: &str) -> f32 {
    let r = Rect::new(x, y, w, TOUCH);
    let typing = s.lights.typing == Some(Typing::Mi(f));
    let border = if typing { ACCENT } else { theme::BORDER };
    p.outlined(r.x, r.y, r.w, r.h, 10.0, theme::WELL, 1.0, border);
    let text = if typing { s.lights.text.clone() } else { s.lights.mi.get(f).to_string() };
    let shown = if matches!(f, MiField::Password | MiField::Token) { "*".repeat(text.chars().count()) } else { text };
    let base = r.y + r.h * 0.5 + 4.0;
    if shown.is_empty() && !typing {
        p.text_in(r.x + 12.0, base, r.w - 24.0, SOFT, empty);
    } else {
        let end = p.text_in(r.x + 12.0, base, r.w - 24.0, BODY, &shown);
        if typing {
            p.rect(end + 1.0, r.y + 12.0, 1.5, r.h - 24.0, 0.0, ACCENT);
        }
    }
    let n = FIELDS.iter().position(|&g| g == f).unwrap_or(0);
    hit(s, r, Target::Light(Lx::MiBox(n as u8)));
    y + TOUCH + 6.0
}
