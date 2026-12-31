//! Back and Escape: one layer closed at a time, the top-most first.

use super::*;

impl State {
    /// Back and Escape: closes the top-most open layer and only it; false when the page lies bare. Layers by
    /// height: questions, popups and menus, fields typed in, dialogs and settings, then what the page holds.
    pub fn dismiss(&mut self) -> bool {
        self.close_popup() || self.leave_field() || self.close_dialog() || self.page_back()
    }

    fn close_popup(&mut self) -> bool {
        if std::mem::take(&mut self.quit_ask) || std::mem::take(&mut self.capture.help) {
            return true;
        }
        if self.listen.eq.open {
            self.eq_close();
            return true;
        }
        if self.listen.menu.take().is_some()
            || self.listen.vis_pick.take().is_some()
            || self.listen.words_pick.take().is_some()
            || self.pref_menu.take().is_some()
            || self.page_menu.take().is_some()
            || self.ctl_pick.take().is_some()
            || self.ctl_sure.take().is_some()
            || std::mem::take(&mut self.clear_ask)
            || std::mem::take(&mut self.beat_menu)
        {
            return true;
        }
        if self.picker.is_none() && self.wins.close_top() {
            return true;
        }
        let open = self.track_menu.is_some()
            || self.column_menu
            || self.order_menu
            || self.channel_menu
            || self.mix_menu.is_some()
            || self.chip_menu.is_some()
            || self.tag_menu.is_some()
            || self.fx_menu.is_some()
            || self.fx_xy.is_some()
            || self.fx_edit.is_some()
            || self.list_menu.is_some()
            || self.cue_menu.is_some()
            || self.grid_menu.is_some()
            || self.picker.is_some()
            || self.submenu.is_some() && self.prefs.is_none();
        if open {
            self.track_menu = None;
            self.column_menu = false;
            self.order_menu = false;
            self.channel_menu = false;
            self.mix_menu = None;
            self.chip_menu = None;
            self.tag_menu = None;
            self.fx_menu = None;
            self.fx_xy = None;
            self.fx_edit = None;
            self.list_menu = None;
            self.cue_menu = None;
            self.grid_menu = None;
            self.picker = None;
            self.submenu = None;
        }
        open
    }

    /// The field typed in is left, its words kept where it keeps them.
    fn leave_field(&mut self) -> bool {
        if self.binding.take().is_some() || self.capture.clash.take().is_some() {
            return true;
        }
        if let Some(e) = self.editor.as_mut().filter(|e| e.typing.is_some()) {
            e.typed_end(false);
        } else if self.naming.is_some() {
            self.end_naming(false);
        } else if self.film_finding() {
            self.film_find(false);
        } else if self.hub_typing() {
            self.hub.focus = false;
        } else if self.light_typing() {
            self.lights.typed_end(false);
        } else if self.create_typing() {
            self.create.typed_end(false);
        } else if self.listen_typing() {
            self.listen.typing = false;
        } else if self.view == View::Prepare && self.prepare.find.typing.is_some() {
            self.prepare.find.typing = None;
        } else if self.bind_finding() {
            self.capture.finding = false;
        } else if self.search_focus || self.browser.is_some() {
            self.clear_search();
        } else {
            return false;
        }
        true
    }

    fn close_dialog(&mut self) -> bool {
        if self.editor.is_some() {
            self.close_editor();
            return true;
        }
        let open = self.interop.take().is_some() || self.tour.take().is_some() || self.prefs.is_some() || self.app_menu;
        self.prefs = None;
        self.app_menu = false;
        self.submenu = None;
        open
    }

    /// What the page shown holds open, top-most first; the page's own stack where it keeps one.
    fn page_back(&mut self) -> bool {
        match self.view {
            View::Prepare => self.prepare_key(Key::Escape, Mods::default()),
            View::Create => self.create_key(Key::Escape, Mods::default()),
            View::Light => self.light_back(),
            View::Games => self.games_back(),
            View::Lib => self.listen_step_back(),
            _ => false,
        }
    }

    fn light_back(&mut self) -> bool {
        let l = &mut self.lights;
        if l.menu.is_some() || l.adding_at.is_some() {
            (l.menu, l.adding_at) = (None, None);
        } else if l.sel.is_some() && l.grip.is_none() {
            l.select(None);
        } else if !matches!(l.mi.step, crate::lights::MiStep::Closed) {
            l.close_mi();
        } else if l.browsing && l.chosen.is_some() {
            l.chosen = None;
        } else if !std::mem::take(&mut l.adding) && !std::mem::take(&mut l.browsing) {
            return false;
        }
        true
    }

    /// A game's pane, then its party page, then the game, back to the list; a song being sung stays.
    fn games_back(&mut self) -> bool {
        let k = &mut self.games.karaoke;
        if self.games.open.is_none() || k.sing.is_some() && !k.panel {
            return false;
        }
        if std::mem::take(&mut k.panel) {
            return true;
        }
        if k.page != crate::games::karaoke::Page::Home {
            k.page = crate::games::karaoke::Page::Home;
            k.scroll = Default::default();
        } else {
            self.games.open = None;
        }
        true
    }

    /// The player: Related, what plays next, the words in full, full screen, the song's page, then the artist's
    /// or album's page.
    fn listen_step_back(&mut self) -> bool {
        if std::mem::take(&mut self.listen.online.alike.open) || std::mem::take(&mut self.listen.queue) {
            return true;
        }
        let song_shown = self.listen.side() || self.listen.open || self.listen_film;
        if song_shown && std::mem::take(&mut self.listen_words) {
            return true;
        }
        if self.listen.film_whole && std::mem::take(&mut self.listen_film) {
            crate::log::note("full screen of the music video left by Back");
            return true;
        }
        if std::mem::take(self.song_page()) {
            return true;
        }
        if self.listen.online.page().is_none() {
            return false;
        }
        self.listen_back();
        true
    }

    /// Back with nothing open: on a phone the way out, on a desktop the search under the decks emptied.
    pub(super) fn bare_back(&mut self) {
        if cfg!(target_os = "android") {
            self.ask_quit();
        } else {
            self.clear_search();
        }
    }

    pub(super) fn clear_search(&mut self) {
        self.search_focus = false;
        self.browser = None;
        self.search(String::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Lib;
        s.listen.open = true;
        s
    }

    fn esc(s: &mut State) {
        s.key(Key::Escape, Mods::default());
    }

    #[test]
    fn escape_closes_the_queue_and_only_the_queue() {
        let mut s = player();
        s.listen.queue = true;
        esc(&mut s);
        assert!(!s.listen.queue && s.listen.open, "the song's page stays");
    }

    #[test]
    fn escape_closes_related_then_the_words_then_the_page() {
        let mut s = player();
        s.listen_words = true;
        s.listen.online.alike.open = true;
        esc(&mut s);
        assert!(!s.listen.online.alike.open && s.listen_words && s.listen.open);
        esc(&mut s);
        assert!(!s.listen_words && s.listen.open);
        esc(&mut s);
        assert!(!s.listen.open);
    }

    #[test]
    fn back_follows_the_same_order_as_escape() {
        let mut s = player();
        s.listen_words = true;
        s.listen.queue = true;
        s.listen.words_pick = Some((0.0, 0.0));
        assert!(s.dismiss() && s.listen.words_pick.is_none() && s.listen.queue);
        assert!(s.dismiss() && !s.listen.queue && s.listen_words);
        assert!(s.dismiss() && !s.listen_words && s.listen.open);
        assert!(s.dismiss() && !s.listen.open);
        assert!(!s.dismiss(), "nothing left: Back is the app's");
    }

    #[test]
    fn escape_in_a_field_leaves_it_before_closing_anything_under_it() {
        let mut s = player();
        s.listen.queue = true;
        s.listen_tab = LISTEN_SEARCH;
        s.listen.typing = true;
        esc(&mut s);
        assert!(!s.typing() && s.listen.queue);
    }

    #[test]
    fn escape_on_a_bare_page_changes_nothing_shown() {
        for view in [View::Dj, View::Lib, View::Prepare, View::Light, View::Create, View::Games] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = view;
            esc(&mut s);
            assert!(s.view == view && !s.quit && !s.dismiss(), "{view:?}");
        }
    }

    #[test]
    fn escape_closes_a_menu_over_the_settings_before_the_settings() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.prefs = Some(0);
        s.ctl_pick = Some("pad".into());
        esc(&mut s);
        assert!(s.ctl_pick.is_none() && s.prefs.is_some());
        esc(&mut s);
        assert!(s.prefs.is_none());
    }

    #[test]
    fn escape_steps_back_through_the_lighting_library() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Light;
        s.lights.browsing = true;
        s.lights.chosen = Some((0, 0));
        esc(&mut s);
        assert!(s.lights.chosen.is_none() && s.lights.browsing);
        esc(&mut s);
        assert!(!s.lights.browsing);
    }

    #[test]
    fn escape_leaves_the_party_page_then_the_game() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Games;
        s.games.open = Some(0);
        s.games.karaoke.page = crate::games::karaoke::Page::Party;
        esc(&mut s);
        assert!(s.games.karaoke.page == crate::games::karaoke::Page::Home && s.games.open.is_some());
        esc(&mut s);
        assert!(s.games.open.is_none());
    }
}
