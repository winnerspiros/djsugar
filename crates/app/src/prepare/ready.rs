//! Whether a set is ready to leave the app: every file on hand and mapped, no song twice, the joins planned,
//! the weak ones named, and its length near the one wished.

use super::set::{self, Pick, Set, find};

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    /// The place in the set it is about, if one.
    pub at: Option<usize>,
    pub what: String,
    /// The export would be wrong with it, not just weaker.
    pub serious: bool,
}

/// What stands in the way of a good export; empty when the set is ready. `on_disk` says whether a file exists.
pub fn check(st: &Set, pool: &[Pick], on_disk: impl Fn(&str) -> bool) -> Vec<Issue> {
    let mut out = Vec::new();
    let mut say = |at: Option<usize>, serious: bool, what: String| out.push(Issue { at, what, serious });
    if st.songs.is_empty() {
        say(None, true, "The set has no songs yet".into());
        return out;
    }
    let idx: Vec<Option<usize>> = st.songs.iter().map(|s| find(s, pool)).collect();
    for (i, song) in st.songs.iter().enumerate() {
        let name = format!("{}. {}", i + 1, song.title);
        if song.path.is_empty() || !on_disk(&song.path) {
            say(Some(i), true, format!("{name}: the file is not on this device"));
        } else if idx[i].is_none() {
            say(Some(i), false, format!("{name}: not mapped yet, its length and joins are guesses"));
        }
        let twin = (0..i).find(|&j| (idx[j].is_some() && idx[j] == idx[i]) || st.songs[j].path == song.path);
        if let Some(j) = twin {
            say(Some(i), true, format!("{name}: already played at {}", j + 1));
        }
    }
    let open = st.songs[..st.songs.len() - 1].iter().filter(|s| s.join.is_none()).count();
    if open > 0 {
        let joins = if open == 1 { "1 join is" } else { "joins are" };
        let n = if open == 1 { String::new() } else { format!("{open} ") };
        say(None, false, format!("{n}{joins} not planned: PLAN JOINS sets them from the maps"));
    }
    for f in set::check(st, pool) {
        say(Some(f.at), false, format!("After {}: {}, {}", f.at + 1, f.what, f.fix));
    }
    if st.minutes > 0 {
        let have = set::totals(st, pool).seconds / 60.0;
        let want = f64::from(st.minutes);
        if (have - want).abs() > (want * 0.1).max(5.0) {
            say(None, false, format!("{have:.0} min against the {want:.0} min wished"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::chem::Traits;
    use crate::prepare::set::Song;

    #[test]
    fn a_missing_file_a_twin_and_open_joins_are_told() {
        let song = |i: usize| Song::new(&format!("/x/{i}.mp3"), "A", &format!("T{i}"));
        let pool: Vec<Pick> =
            (0..2).map(|i| Pick { song: song(i), traits: Traits::default(), map: None, seconds: 180.0 }).collect();
        let mut st = Set::new("x");
        assert!(check(&st, &pool, |_| true)[0].serious, "an empty set is not ready");
        st.songs = vec![song(0), song(1), song(0)];
        st.minutes = 60;
        let got = check(&st, &pool, |p| p != "/x/1.mp3");
        let says = |w: &str| got.iter().any(|g| g.what.contains(w));
        assert!(says("not on this device") && says("already played at 1"), "{got:?}");
        assert!(says("joins are not planned") && says("min wished"), "{got:?}");
        st.songs.truncate(2);
        st.minutes = 0;
        for s in &mut st.songs {
            s.join = Some(crate::prepare::Join::DECIDE);
        }
        assert!(check(&st, &pool, |_| true).is_empty(), "{:?}", check(&st, &pool, |_| true));
    }
}
