//! The everyday lamps as a rig: each lamp's name, where it stands, how bright it may go and whether it is in
//! the show, kept by the lamp's own name so a lamp opened again finds its settings.

/// Where a lamp stands in the room; sweeps and chases run left, middle, back, right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    All,
    Left,
    Right,
    Back,
}

impl Role {
    pub const ALL: [Self; 4] = [Self::All, Self::Left, Self::Right, Self::Back];

    pub fn name(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Left => "LEFT",
            Self::Right => "RIGHT",
            Self::Back => "BACK",
        }
    }

    /// The place across the room, left first.
    pub fn order(self) -> u8 {
        match self {
            Self::Left => 0,
            Self::All => 1,
            Self::Back => 2,
            Self::Right => 3,
        }
    }

    fn parse(s: &str) -> Self {
        Self::ALL.into_iter().find(|r| r.name() == s).unwrap_or_default()
    }

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|&r| r == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

/// The brightness caps offered, stepped through on a tap.
pub const CAPS: [f32; 4] = [1.0, 0.75, 0.5, 0.25];

/// One lamp as the user set it up.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    /// The lamp's own name, which the setting is kept by.
    pub key: String,
    pub name: String,
    pub role: Role,
    /// The most the lamp is lit, 0 to 1.
    pub cap: f32,
    /// Lit with the show; out, the lamp stays dark.
    pub on: bool,
}

impl Setting {
    pub fn new(key: &str) -> Self {
        Self { key: key.into(), name: key.into(), role: Role::All, cap: 1.0, on: true }
    }

    /// The next cap down, round to full again.
    pub fn next_cap(&mut self) {
        let i = CAPS.iter().position(|&c| (c - self.cap).abs() < 0.01).unwrap_or(CAPS.len() - 1);
        self.cap = CAPS[(i + 1) % CAPS.len()];
    }

    fn row(&self) -> (String, Vec<String>) {
        let on = if self.on { "on" } else { "off" };
        (self.key.clone(), vec![self.name.clone(), self.role.name().into(), format!("{:.2}", self.cap), on.into()])
    }

    fn from_row(key: &str, v: &[String]) -> Self {
        let mut s = Self::new(key);
        if let [name, role, cap, on, ..] = v {
            if !name.trim().is_empty() {
                s.name.clone_from(name);
            }
            s.role = Role::parse(role);
            s.cap = cap.parse::<f32>().unwrap_or(1.0).clamp(0.05, 1.0);
            s.on = on != "off";
        }
        s
    }
}

/// The settings as kept rows.
pub fn rows(all: &[Setting]) -> Vec<(String, Vec<String>)> {
    all.iter().map(Setting::row).collect()
}

/// The settings back from kept rows.
pub fn from_rows(rows: &[(String, Vec<String>)]) -> Vec<Setting> {
    rows.iter().map(|(k, v)| Setting::from_row(k, v)).collect()
}

/// The setting kept for a lamp of this name, or a fresh one.
pub fn kept_for(key: &str) -> Setting {
    from_rows(&crate::store::load_lamp_sets()).into_iter().find(|s| s.key == key).unwrap_or_else(|| Setting::new(key))
}

/// Keeps `ours` over what was kept, leaving the settings of lamps not open now as they were.
pub fn keep(ours: &[Setting]) {
    let mut all = from_rows(&crate::store::load_lamp_sets());
    all.retain(|s| !ours.iter().any(|o| o.key == s.key));
    all.extend(ours.iter().cloned());
    crate::store::save_lamp_sets(&rows(&all));
}

/// Forgets the setting of a lamp taken out.
pub fn forget(key: &str) {
    let mut all = from_rows(&crate::store::load_lamp_sets());
    all.retain(|s| s.key != key);
    crate::store::save_lamp_sets(&rows(&all));
}

/// Each lamp's place in a sweep among those in the show, left first, with how many are in it; `None` for out.
pub fn places(all: &[Setting]) -> Vec<Option<(usize, usize)>> {
    let mut lit: Vec<usize> = (0..all.len()).filter(|&i| all[i].on).collect();
    lit.sort_by_key(|&i| (all[i].role.order(), i));
    let n = lit.len();
    (0..all.len()).map(|i| lit.iter().position(|&j| j == i).map(|k| (k, n))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_back_as_kept() {
        let mut a = Setting::new("Mi Bulb 1");
        a.name = "Desk lamp".into();
        a.role = Role::Back;
        a.next_cap();
        a.on = false;
        let b = Setting::new("Hue Go");
        let back = from_rows(&rows(&[a.clone(), b.clone()]));
        assert_eq!(back, vec![a, b]);
        assert_eq!(back[0].cap, 0.75);
    }

    #[test]
    fn lamps_are_placed_left_to_right_and_out_ones_skipped() {
        let mut v: Vec<Setting> = ["a", "b", "c"].iter().map(|k| Setting::new(k)).collect();
        v[0].role = Role::Right;
        v[1].on = false;
        v[2].role = Role::Left;
        assert_eq!(places(&v), vec![Some((1, 2)), None, Some((0, 2))]);
        assert_eq!(places(&v[..1]), vec![Some((0, 1))], "one lamp is a whole rig");
    }
}
