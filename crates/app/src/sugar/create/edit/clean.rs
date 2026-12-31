//! The editor's Clean tab: what can be wrong with a sound, one at a time, with what sets its cure, heard before it is
//! done and heard for what it would take out.

use super::super::{Cr, kit};
use super::repair::Tick;
use super::row::{Item, button, plain, stepper};
use super::spectrum::Hiss;
use super::{Act, Ed, Op, Par, Session};
use kit::Look;

/// What is wrong with a sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dirt {
    #[default]
    Noise,
    Clicks,
    Crackle,
    Clipping,
    Hum,
    Pops,
    Esses,
    Room,
    Hole,
    Silence,
}

impl Dirt {
    pub const ALL: [Dirt; 10] = [
        Dirt::Noise,
        Dirt::Clicks,
        Dirt::Crackle,
        Dirt::Clipping,
        Dirt::Hum,
        Dirt::Pops,
        Dirt::Esses,
        Dirt::Room,
        Dirt::Hole,
        Dirt::Silence,
    ];

    fn name(self) -> &'static str {
        ["Noise", "Clicks", "Crackle", "Clipping", "Hum", "Pops", "Esses", "Room", "Damage", "Silence"][self as usize]
    }

    /// Its cure and what the button that does it says; silence has several.
    fn cure(self) -> Option<(Act, &'static str)> {
        Some(match self {
            Dirt::Noise => (Act::Denoise, "Denoise"),
            Dirt::Clicks => (Act::Declick, "Declick"),
            Dirt::Crackle => (Act::Decrackle, "Decrackle"),
            Dirt::Clipping => (Act::Declip, "Round the tops"),
            Dirt::Hum => (Act::Dehum, "Take hum out"),
            Dirt::Pops => (Act::Depop, "Take pops out"),
            Dirt::Esses => (Act::Deess, "Soften esses"),
            Dirt::Room => (Act::Deroom, "Less room"),
            Dirt::Hole => (Act::Redraw, "Redraw"),
            Dirt::Silence => return None,
        })
    }
}

impl Session {
    /// The work `a` stands for when it cleans.
    pub(super) fn cleans(&self, a: Act) -> Option<Op> {
        let v = |p| self.val(p);
        let share = |p| v(p) / 100.0;
        Some(match a {
            Act::Denoise => {
                let hiss = match &self.noise {
                    Some(print) => Hiss::Learnt(print.clone()),
                    None if self.changing => Hiss::Changing,
                    None => Hiss::Quietest,
                };
                Op::Denoise(hiss, v(Par::Denoise), v(Par::Over))
            }
            Act::Declick => Op::Declick(share(Par::Clicks), Tick::Click),
            Act::Decrackle => Op::Declick(share(Par::Clicks), Tick::Crackle),
            Act::Declip => Op::Declip,
            Act::Dehum => Op::Dehum,
            Act::Depop => Op::Depop(v(Par::Pops)),
            Act::Deess => Op::Deess(share(Par::Esses)),
            Act::Deroom => Op::Deroom(share(Par::Room), v(Par::Rings)),
            Act::Redraw => Op::Redraw,
            Act::Gate => Op::Gate(v(Par::Gate)),
            Act::TrimEnds => Op::TrimEnds(v(Par::Gate)),
            Act::Close => Op::Close(v(Par::Gate), v(Par::Gap)),
            _ => return None,
        })
    }

    /// The tab's buttons: what is wrong, then what cures the one chosen.
    pub(super) fn clean_tools(&self) -> Vec<Item<'static>> {
        let ed = Cr::Edit;
        let step = |l: String, p: Par| stepper(l, ed(Ed::Step(p, -1)), ed(Ed::Step(p, 1)));
        let v = |p| self.val(p);
        let lit = |on: bool| if on { Look::On(kit::SUGAR) } else { Look::Plain };
        let chip = |d: Dirt| {
            let look = if d == self.dirt { Look::On(kit::SUGAR) } else { Look::Quiet };
            button(d.name(), look, ed(Ed::Dirt(d)))
        };
        let mut all: Vec<Item<'static>> = Dirt::ALL.into_iter().map(chip).collect();
        match self.dirt {
            Dirt::Noise => {
                let learnt = self.noise.is_some();
                all.extend([
                    button(if learnt { "Noise learnt" } else { "Learn noise" }, lit(learnt), ed(Ed::Learn)),
                    button("It changes", lit(self.changing && !learnt), ed(Ed::Changing)),
                    step(format!("Down {:.0} dB", v(Par::Denoise)), Par::Denoise),
                    step(format!("Reach {:+.0} dB", v(Par::Over)), Par::Over),
                ]);
            }
            Dirt::Clicks | Dirt::Crackle => all.push(step(format!("Sense {:.0}%", v(Par::Clicks)), Par::Clicks)),
            Dirt::Pops => all.push(step(format!("Over {:.0} dB", v(Par::Pops)), Par::Pops)),
            Dirt::Esses => all.push(step(format!("Soften {:.0}%", v(Par::Esses)), Par::Esses)),
            Dirt::Room => all.extend([
                step(format!("Less {:.0}%", v(Par::Room)), Par::Room),
                step(format!("Rings {:.1} s", v(Par::Rings)), Par::Rings),
            ]),
            Dirt::Silence => {
                all.push(step(format!("Under {:.0} dB", v(Par::Gate)), Par::Gate));
                all.push(step(format!("Gaps {:.1} s", v(Par::Gap)), Par::Gap));
                let cures = [("Mute it", Act::Gate), ("Trim ends", Act::TrimEnds), ("Close gaps", Act::Close)];
                all.extend(cures.map(|(l, a)| plain(l, ed(Ed::Do(a)))));
            }
            Dirt::Clipping | Dirt::Hum | Dirt::Hole => {}
        }
        if let Some((act, name)) = self.dirt.cure() {
            all.extend([
                plain("Hear", ed(Ed::Try(act))),
                plain("Hear what goes", ed(Ed::Rest(act))),
                button(name, Look::Main(kit::SUGAR), ed(Ed::Do(act))),
            ]);
        }
        all
    }
}
