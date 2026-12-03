//! The song playing as a Mac's or an iPhone's Now Playing shows it, in Control Centre and on the lock screen, and
//! to headphones' and keyboards' media keys through the remote commands.

use std::ptr::NonNull;
use std::sync::mpsc::Sender;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use objc2_media_player::{
    MPChangePlaybackPositionCommandEvent, MPMediaItemPropertyArtist, MPMediaItemPropertyPlaybackDuration,
    MPMediaItemPropertyTitle, MPNowPlayingInfoCenter, MPNowPlayingInfoPropertyElapsedPlaybackTime,
    MPNowPlayingInfoPropertyPlaybackRate, MPRemoteCommand, MPRemoteCommandCenter, MPRemoteCommandEvent,
    MPRemoteCommandHandlerStatus,
};

use super::{Now, Press};

pub struct Sys {
    /// What answers the commands, kept for as long as they are to be answered.
    _targets: Vec<Retained<AnyObject>>,
}

impl Sys {
    #[allow(unsafe_code, reason = "the system's own classes are called as Objective-C")]
    pub fn new(presses: Sender<Press>) -> Option<Self> {
        let center = unsafe { MPRemoteCommandCenter::sharedCommandCenter() };
        let mut targets = Vec::new();
        let mut answer = |command: Retained<MPRemoteCommand>, press: Press| {
            let presses = presses.clone();
            let block = RcBlock::new(move |_: NonNull<MPRemoteCommandEvent>| {
                let _ = presses.send(press);
                MPRemoteCommandHandlerStatus::Success
            });
            unsafe { command.setEnabled(true) };
            targets.push(unsafe { command.addTargetWithHandler(&block) });
        };
        unsafe {
            answer(center.togglePlayPauseCommand(), Press::Toggle);
            answer(center.playCommand(), Press::Play);
            answer(center.pauseCommand(), Press::Pause);
            answer(center.nextTrackCommand(), Press::Next);
            answer(center.previousTrackCommand(), Press::Prev);
        }
        let seek = unsafe { center.changePlaybackPositionCommand() };
        let block = RcBlock::new(move |e: NonNull<MPRemoteCommandEvent>| {
            // The command this answers sends only position changes.
            let e = unsafe { e.cast::<MPChangePlaybackPositionCommandEvent>().as_ref() };
            let _ = presses.send(Press::Seek(unsafe { e.positionTime() }));
            MPRemoteCommandHandlerStatus::Success
        });
        unsafe { seek.setEnabled(true) };
        targets.push(unsafe { seek.addTargetWithHandler(&block) });
        Some(Self { _targets: targets })
    }

    #[allow(unsafe_code, reason = "the system's own classes are called as Objective-C")]
    pub fn show(&mut self, now: Option<&Now>, _jumped: bool) {
        let center = unsafe { MPNowPlayingInfoCenter::defaultCenter() };
        let Some(n) = now else {
            unsafe { center.setNowPlayingInfo(None) };
            #[cfg(target_os = "macos")]
            unsafe {
                center.setPlaybackState(objc2_media_player::MPNowPlayingPlaybackState::Stopped);
            }
            return;
        };
        let title = NSString::from_str(&n.title);
        let artist = NSString::from_str(&n.artist);
        let length = NSNumber::new_f64(n.length);
        let at = NSNumber::new_f64(n.at);
        let rate = NSNumber::new_f64(if n.playing { 1.0 } else { 0.0 });
        let keys: [&NSString; 5] = unsafe {
            [
                MPMediaItemPropertyTitle,
                MPMediaItemPropertyArtist,
                MPMediaItemPropertyPlaybackDuration,
                MPNowPlayingInfoPropertyElapsedPlaybackTime,
                MPNowPlayingInfoPropertyPlaybackRate,
            ]
        };
        let values: [&AnyObject; 5] = [&title, &artist, &length, &at, &rate];
        let info = NSDictionary::from_slices(&keys, &values);
        unsafe { center.setNowPlayingInfo(Some(&info)) };
        #[cfg(target_os = "macos")]
        unsafe {
            use objc2_media_player::MPNowPlayingPlaybackState as State;
            center.setPlaybackState(if n.playing { State::Playing } else { State::Paused });
        }
    }
}
