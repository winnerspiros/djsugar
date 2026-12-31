//! What a preset is like and what it suits, for a browser to narrow the list by: how it sounds as heard by
//! `examples/preset_tags.rs`, its character and the styles it belongs to as given here by name.

use super::PRESETS;
use super::heard::HEARD;

/// A word a preset is found by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    // As heard.
    Dark,
    Bright,
    Short,
    Long,
    /// It takes its time to come in.
    Slow,
    Wide,
    Moving,
    Sub,
    // Its character.
    Warm,
    Soft,
    Clean,
    Dirty,
    Real,
    Vintage,
    Strange,
    // What it suits.
    House,
    Techno,
    Trance,
    Trap,
    DrumAndBass,
    Synthwave,
    LoFi,
    Funk,
    Ambient,
    Film,
}

impl Tag {
    pub const ALL: [Tag; 25] = [
        Tag::Warm,
        Tag::Bright,
        Tag::Dark,
        Tag::Soft,
        Tag::Clean,
        Tag::Dirty,
        Tag::Short,
        Tag::Long,
        Tag::Slow,
        Tag::Wide,
        Tag::Moving,
        Tag::Sub,
        Tag::Real,
        Tag::Vintage,
        Tag::Strange,
        Tag::House,
        Tag::Techno,
        Tag::Trance,
        Tag::Trap,
        Tag::DrumAndBass,
        Tag::Synthwave,
        Tag::LoFi,
        Tag::Funk,
        Tag::Ambient,
        Tag::Film,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tag::Dark => "Dark",
            Tag::Bright => "Bright",
            Tag::Short => "Short",
            Tag::Long => "Long",
            Tag::Slow => "Slow",
            Tag::Wide => "Wide",
            Tag::Moving => "Moving",
            Tag::Sub => "Sub",
            Tag::Warm => "Warm",
            Tag::Soft => "Soft",
            Tag::Clean => "Clean",
            Tag::Dirty => "Dirty",
            Tag::Real => "Real",
            Tag::Vintage => "Vintage",
            Tag::Strange => "Strange",
            Tag::House => "House",
            Tag::Techno => "Techno",
            Tag::Trance => "Trance",
            Tag::Trap => "Trap",
            Tag::DrumAndBass => "Drum and bass",
            Tag::Synthwave => "Synthwave",
            Tag::LoFi => "Lo-fi",
            Tag::Funk => "Funk",
            Tag::Ambient => "Ambient",
            Tag::Film => "Film",
        }
    }

    const fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// The tags of a preset, or those asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tags(u32);

impl Tags {
    pub fn has(self, t: Tag) -> bool {
        self.0 & t.bit() != 0
    }

    /// Whether it has every one of `asked`.
    pub fn all(self, asked: Tags) -> bool {
        self.0 & asked.0 == asked.0
    }

    /// Those of either.
    #[must_use]
    pub fn and(self, others: Tags) -> Tags {
        Tags(self.0 | others.0)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[must_use]
    pub fn turned(self, t: Tag) -> Tags {
        Tags(self.0 ^ t.bit())
    }

    pub fn iter(self) -> impl Iterator<Item = Tag> {
        Tag::ALL.into_iter().filter(move |t| self.has(*t))
    }
}

/// The tags of preset `n` of [`PRESETS`].
pub fn of(n: usize) -> Tags {
    static ALL: std::sync::LazyLock<Vec<Tags>> =
        std::sync::LazyLock::new(|| PRESETS.iter().map(|p| named(p.name)).collect());
    ALL.get(n).copied().unwrap_or_default()
}

fn named(name: &str) -> Tags {
    let heard = HEARD.iter().filter(|h| h.0 == name).flat_map(|h| h.1).fold(0, |all, t| all | t.bit());
    let given = GIVEN.iter().filter(|g| g.1.contains(&name)).fold(0, |all, g| all | g.0.bit());
    Tags(heard | given)
}

/// Presets by name for each tag no measure tells.
#[rustfmt::skip]
const GIVEN: &[(Tag, &[&str])] = &[
    (Tag::Warm, &[
        "Dub organ bass", "Split jazz", "Silk koto", "Warm pad", "Velvet saws", "Night pad", "Night keys",
        "Mellow tines", "Suitcase", "Ballad tines", "Soft grand", "Felt piano", "Soft flutes", "Jazz drawbars",
        "Paler shade", "Rubber", "Sub and saw", "Beating bass", "Finger bass", "Upright bass", "Soft solo",
        "Silk strings", "Low strings", "Dream keys", "E-piano", "Nylon guitar", "Muted guitar", "Reed piano",
        "Pedal bass", "Dark choir", "Slow choir", "Three saws", "Tide", "Wood clav", "Rubber tines", "Soft section",
        "Slow bloom", "Nylon six", "Log marimba", "808 warm", "808 tape", "Strummed nylon", "Jazz box",
        "Muted bass", "Lute", "Marimba", "Theatre swell", "Tine garden", "Silk thread",
    ]),
    (Tag::Soft, &[
        "Glass flutes", "Ghost whistle", "Drawn harp", "Reed", "Spinning keys", "Warm pad", "Velvet saws",
        "Night pad", "Mellow tines", "Ballad tines", "Soft grand", "Felt piano", "Soft flutes", "Chapel flute",
        "Soft solo", "Silk strings", "Dream keys", "Breath of glass", "Breathy flute", "Slow choir", "Dark choir",
        "Whistle", "Muffled mallet", "Marimba", "Vibes", "Glass keys", "Thumb piano", "Music box", "Nylon guitar",
        "Tide", "Pure sub", "Sub floor", "Frost pad", "Slow bloom", "Choir of glass", "Drift sea", "Silk thread",
        "Soft section", "Breath flute", "Bottle keys", "Six pipes", "Kalimba six", "Muted marimba", "Rolled vibes",
        "Strummed nylon", "Jazz box", "Ukulele", "Harmonics", "Muted clean",
    ]),
    (Tag::Clean, &[
        "Glass flutes", "Drawn harp", "Music tine", "Three bars", "Folded sine", "Pure sub", "Sub floor", "Whistle",
        "Glass keys", "Glass pad", "Grand piano", "Bright grand", "Soft grand", "Glass tines", "Stage tines",
        "Vibes", "Glockenspiel", "Marimba", "Wine glass", "Crystal", "Cold bell", "Harp", "Concert harp",
        "Glass pluck", "Marble drop", "Pluck", "Kick sub", "808 deep", "Chapel flute", "Soft flutes", "Music box",
        "Nylon guitar", "Steel guitar", "Clean electric", "808 sub", "808 classic", "Cut crystal", "Tubular",
        "Kalimba six", "Nylon six", "Muted clean", "Studio kit", "Boom kick", "Bottle keys", "Mallet",
    ]),
    (Tag::Dirty, &[
        "Squabble blues", "808 dirty", "808 fuzz", "808 fold", "Crushed", "Iron", "Growler", "Tear out",
        "Metal floor", "Acid saw", "Acid square", "Acid line", "Dirty reeds", "Barking tines", "Rock stack",
        "Gospel shout", "Broken radio", "Sync scream", "Kick hard", "Ring runner", "Bit dancer", "Reese dark",
        "Talking bass", "Honky-tonk", "808 dirt", "808 blown", "808 folded", "808 crushed", "808 dusty",
        "Crunch guitar", "Lead guitar", "Muted chug", "Fuzz bass", "Growl machine", "Rip whistle", "Screamer",
        "Hoover duct", "Kick hardstyle", "Kick gabber", "Kick lo-fi", "Dry finger", "Push the sub",
        "Warehouse organ", "Swarm",
    ]),
    (Tag::Real, &[
        "Split church", "Split jazz", "Squabble blues", "Silk koto", "Drawn harp", "Reggae shuffle", "Reed",
        "Grand piano", "Bright grand", "Soft grand", "Felt piano", "Upright piano", "Honky-tonk", "Toy piano",
        "Pedal piano", "Stage tines", "Mellow tines", "Ballad tines", "Barking tines", "Glass tines", "Reed piano",
        "Reed tremolo", "Dirty reeds", "Suitcase", "Funk clavinet", "Muted clavinet", "Jazz drawbars",
        "Gospel shout", "Rock stack", "Cathedral", "Chapel flute", "Soft flutes", "Combo sixties", "Seaside reeds",
        "Club organ", "Paler shade", "Onions", "Theatre swell", "Finger bass", "Upright bass", "Slap",
        "Church bell", "Glockenspiel", "Gong", "Marimba", "Muffled mallet", "Vibes", "Wine glass", "Concert harp",
        "Koto", "Muted guitar", "Nylon guitar", "Steel guitar", "Thumb piano", "Twelve strings", "Bowed short",
        "Brass section", "Breathy flute", "Lone violin", "Low strings", "String section", "Conga", "Cowbell",
        "Clave", "Shaker", "Rim shot", "Snare tight", "Kick live", "Crash", "Ride", "Studio kit", "Strummed steel",
        "Strummed nylon", "Clean electric", "Funk electric", "Jazz box", "Crunch guitar", "Lead guitar",
        "Muted chug", "Muted clean", "Harmonics", "Sitar", "Tanpura", "Banjo", "Mandolin", "Ukulele", "Lute",
        "Pizzicato section", "Slap bass", "Muted bass", "Fuzz bass", "Muted marimba", "Rolled vibes",
        "Electric thumb piano", "Kick acoustic", "Kick wooden", "Quill harpsichord", "Reed player", "Muted horns",
        "Breath flute", "Bowed wire",
    ]),
    (Tag::Vintage, &[
        "Prog solo", "Reggae shuffle", "Squabble blues", "Three bars", "Whistle stop", "Spinning keys", "Hollow",
        "Pushed keys", "E-piano", "Clav", "Organ", "Combo sixties", "Rock stack", "Onions", "Paler shade",
        "Jazz drawbars", "Seaside reeds", "Theatre swell", "Stage tines", "Suitcase", "Reed piano", "Reed tremolo",
        "Funk clavinet", "Honky-tonk", "Upright piano", "Tine piano", "Drawbar organ", "Acid line", "Acid saw",
        "Acid square", "Brass three", "Square lead", "Glide lead", "Three saws", "Pulse pick", "Solid six",
        "Slap steel", "Brass of six", "Tubular", "808 classic", "808 tape", "808 dusty", "Kick 808", "Kick 909",
        "Snare 808", "Snare 909", "Clap 909", "Cowbell", "Chip", "Square chip", "Jazz box", "Lute",
        "Quill harpsichord", "Funk electric",
    ]),
    (Tag::Strange, &[
        "Ghost whistle", "Toy organ", "Folded sine", "Broken radio", "Robot talk", "Comb cloud", "Dark matter",
        "Gamelan", "Ringing metal", "Metal floor", "Talking bass", "Vowel lead", "Bit dancer", "Ring runner",
        "Macro storm", "Marble drop", "Toy synth", "Falling stars", "Laser", "Zap", "Blip", "Tear out",
        "Broken chime", "Lost station", "Swarm", "Data pluck", "Mouth organ", "Two-tone alarm", "Engine start",
        "Dented bell", "Magnet bow", "Folded steel", "Laser fall", "Zap down", "Kick chirp", "Temple gong",
    ]),
    (Tag::House, &[
        "Garage stab", "Dub organ bass", "House organ bass", "House organ", "Club organ", "Donk", "Stab", "Organ",
        "Bubble", "Kick house", "Kick 909", "Clap 909", "Snare 909", "Hat open", "Hat closed", "Muted stab",
        "Pluck bass", "Sub and saw", "Grand piano", "Bright grand", "Kick bass", "Rubber pluck", "Future pluck",
        "Warehouse organ", "Kick deep house", "Kick punch", "Kick bassline", "Supersaw", "Brass hit", "Wire hat",
        "Shaker", "Solid six",
    ]),
    (Tag::Techno, &[
        "Acid line", "Acid saw", "Acid square", "Metal floor", "Kick 909", "Kick hard", "Kick sub", "Hat closed",
        "Hat open", "Ride", "Tick", "Stab", "Dark matter", "Crushed", "Iron", "Ringing metal", "Comb string",
        "Muted stab", "Blip", "Clap tight", "Kick techno", "Kick rumble", "Punch kick", "Data pluck", "Hoover duct",
        "Folded steel", "Warehouse organ", "Wire hat", "Zap down", "Clap 909", "Rim shot", "Siren",
    ]),
    (Tag::Trance, &[
        "Supersaw", "Hyper saw", "Main stage", "Trance gate pluck", "Sync pluck", "Aurora", "Turning sky",
        "Future pluck", "Pluck", "Riser", "Impact", "Glass pluck", "Three saws", "Velvet saws", "Kick bass",
        "Kick hard", "Wall of six", "Hollow pluck", "Kick hardstyle", "Short saw", "Octave stack", "Swell",
    ]),
    (Tag::Trap, &[
        "808 dirty", "808 long", "808 punch", "808 deep", "808 fold", "808 fuzz", "808 knock", "808 long slide",
        "Trap kit", "Kick 808", "Snare trap", "Snare 808", "Hat noise", "Hat closed", "Snap", "Cold bell",
        "Dark choir", "Glide lead", "Bell", "Music box", "Kick trap", "808 sub", "808 long tail", "808 short",
        "808 warm", "808 tape", "808 dirt", "808 blown", "808 folded", "808 crushed", "808 wide", "808 drill slide",
        "808 slide again", "808 bowed", "808 dusty", "808 pluck", "Boom kick", "Tin snare", "Pizz", "Boom kit",
        "808 classic", "Broken chime",
    ]),
    (Tag::DrumAndBass, &[
        "Hollow", "Reese", "Reese dark", "Reese wide", "Growler", "Tear out", "Talking bass", "Wobble",
        "Wobble in threes", "Pure sub", "Sub floor", "Iron", "Kick live", "Snare tight", "Ride", "Hollow bass",
        "Metal floor", "Growl machine", "Push the sub", "Reese of six", "Wobble push", "Kick tight", "Punch kick",
        "Kick thud", "808 sub", "Tight kit", "Siren",
    ]),
    (Tag::Synthwave, &[
        "Three saws", "Square lead", "Glide lead", "Brass three", "Night drive", "Night pad", "Pulse pick", "Chip",
        "Square chip", "Supersaw", "Fifths", "Octave stack", "Wide pulse", "Warm pad", "Beating bass", "Snare 909",
        "Tom high", "Tom low", "Solid six", "Brass of six", "Velvet saws", "Soft solo", "Tubular", "Silk strings",
        "Short saw", "Tine garden", "Tine piano",
    ]),
    (Tag::LoFi, &[
        "Toy organ", "Music tine", "Pushed keys", "Felt piano", "Upright piano", "Mellow tines", "Night keys",
        "Reed piano", "Reed tremolo", "Toy piano", "E-piano", "Suitcase", "Muted guitar", "Nylon guitar", "Vibes",
        "Thumb piano", "Music box", "Broken radio", "Upright bass", "Finger bass", "Kick live", "Rim shot",
        "Shaker", "Soft grand", "Toy synth", "Kick lo-fi", "Kick wooden", "808 dusty", "808 tape", "Jazz box",
        "Nursery piano", "Lost station", "Kalimba six", "Rolled vibes", "Electric thumb piano", "Muted bass",
        "Ukulele", "Muffled mallet", "Kick thud", "Snap", "Boom kit",
    ]),
    (Tag::Funk, &[
        "Squabble blues", "Reggae shuffle", "Funk clavinet", "Muted clavinet", "Clav", "Struck clav", "Slap",
        "Finger bass", "Barking tines", "Dirty reeds", "Jazz drawbars", "Gospel shout", "Brass section",
        "Brass hit", "Stage tines", "Conga", "Cowbell", "Rubber", "Wood clav", "Slap steel", "Dry finger",
        "Slap bass", "Funk electric", "Muted clean", "Muted horns", "Tight kit", "Rubber pluck", "Wire keys",
        "Clave", "Shaker",
    ]),
    (Tag::Ambient, &[
        "Glass flutes", "Ghost whistle", "Drawn harp", "Music tine", "Aurora", "Breath of glass", "Comb cloud",
        "Dark matter", "Slow choir", "Tide", "Turning sky", "Velvet saws", "Glass pad", "Swell", "Dark choir",
        "Hollow pad", "Night pad", "Wine glass", "Wind", "Falling stars", "Crystal", "Cathedral", "Dream keys",
        "Gong", "Whistle", "Frost pad", "Slow bloom", "Choir of glass", "Drift sea", "Silk thread", "Bowed wire",
        "Tanpura", "Magnet bow", "Harmonics", "Gamelan", "Warm pad", "Felt piano", "Reed pad", "Temple gong",
        "Thumb piano",
    ]),
    (Tag::Film, &[
        "Split church", "Prog solo", "Impact", "Riser", "Falling", "Wind", "Low strings", "String section",
        "Lone violin", "Brass section", "Brass hit", "Bowed short", "Gong", "Church bell", "Cathedral",
        "Dark matter", "Dark choir", "Slow choir", "Concert harp", "Grand piano", "Felt piano", "Pizz", "Tubes",
        "Swell", "Breathy flute", "Koto", "Glockenspiel", "Siren", "Red alert", "Soft section", "Pizzicato section",
        "Temple gong", "Muted horns", "Bowed wire", "Engine start", "Swarm", "Kick rumble", "Harp", "Theatre swell",
        "Silk strings", "Harmonics",
    ]),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_found_by_what_they_are_like() {
        let at = |name: &str| of(PRESETS.iter().position(|p| p.name == name).unwrap());
        assert!(at("Pure sub").has(Tag::Sub) && at("Pure sub").has(Tag::Dark));
        assert!(at("Warm pad").has(Tag::Slow) && at("Warm pad").has(Tag::Long));
        assert!(at("Glockenspiel").has(Tag::Bright) && at("Hat closed").has(Tag::Short));
        assert!(!at("Grand piano").has(Tag::Dirty));
        let asked = Tags::default().turned(Tag::Warm).turned(Tag::Soft);
        assert!(at("Velvet saws").all(asked) && !at("Acid line").all(asked));
        assert_eq!(asked.turned(Tag::Soft).iter().collect::<Vec<_>>(), [Tag::Warm]);
        assert!(of(usize::MAX).is_empty());
        for (i, t) in Tag::ALL.iter().enumerate() {
            let n = (0..PRESETS.len()).filter(|n| of(*n).has(*t)).count();
            assert!(n >= 8 && n < PRESETS.len() / 2, "{} narrows {} presets to {n}", t.name(), PRESETS.len());
            assert!(!Tag::ALL[..i].contains(t));
        }
        // Presets newer than the table have their family and name to be found by until it is written again.
        let none: Vec<&str> = PRESETS.iter().enumerate().filter(|(n, _)| of(*n).is_empty()).map(|p| p.1.name).collect();
        assert!(none.len() * 5 < PRESETS.len(), "run the preset_tags example again: {none:?}");
    }
}
