//! The song playing in Windows' media controls, over the volume and on the lock screen, and to the keyboard's
//! media keys. They are spoken to on a thread of their own, as Windows' runtime is.

use std::sync::mpsc::{self, Sender};

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::Playback::MediaPlayer;
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs, SystemMediaTransportControls,
    SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::StorageFile;
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::core::{HSTRING, Ref, Result};

use super::{Now, Press};

pub struct Sys {
    tell: Sender<Option<Now>>,
}

impl Sys {
    pub fn new(presses: Sender<Press>) -> Option<Self> {
        let (tell, told) = mpsc::channel::<Option<Now>>();
        let (ready, up) = mpsc::channel();
        let run = move || {
            let controls = match controls(presses) {
                Ok(c) => c,
                Err(e) => {
                    crate::diag(&format!("the media controls could not be had: {e}"));
                    let _ = ready.send(false);
                    return;
                }
            };
            let _ = ready.send(true);
            for now in told {
                if let Err(e) = show(&controls.1, now.as_ref()) {
                    crate::diag(&format!("the media controls could not be told: {e}"));
                }
            }
        };
        std::thread::Builder::new().name("media".into()).spawn(run).ok()?;
        up.recv().unwrap_or(false).then_some(Self { tell })
    }

    pub fn show(&mut self, now: Option<&Now>, _jumped: bool) {
        let _ = self.tell.send(now.cloned());
    }
}

/// The controls, with the player they come from, which has to be kept for them to stay.
fn controls(presses: Sender<Press>) -> Result<(MediaPlayer, SystemMediaTransportControls)> {
    let player = MediaPlayer::new()?;
    // The player itself plays nothing: its controls answer to this app alone.
    player.CommandManager()?.SetIsEnabled(false)?;
    let c = player.SystemMediaTransportControls()?;
    c.SetIsEnabled(true)?;
    c.SetIsPlayEnabled(true)?;
    c.SetIsPauseEnabled(true)?;
    c.SetIsNextEnabled(true)?;
    c.SetIsPreviousEnabled(true)?;
    let to = presses.clone();
    let pressed = move |_: Ref<SystemMediaTransportControls>,
                        args: Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
        let press = match args.ok()?.Button()? {
            SystemMediaTransportControlsButton::Play => Press::Play,
            SystemMediaTransportControlsButton::Pause | SystemMediaTransportControlsButton::Stop => Press::Pause,
            SystemMediaTransportControlsButton::Next => Press::Next,
            SystemMediaTransportControlsButton::Previous => Press::Prev,
            _ => return Ok(()),
        };
        let _ = presses.send(press);
        Ok(())
    };
    c.ButtonPressed(&TypedEventHandler::new(pressed))?;
    let moved = move |_: Ref<SystemMediaTransportControls>, args: Ref<PlaybackPositionChangeRequestedEventArgs>| {
        let _ = to.send(Press::Seek(args.ok()?.RequestedPlaybackPosition()?.Duration as f64 / 1e7));
        Ok(())
    };
    c.PlaybackPositionChangeRequested(&TypedEventHandler::new(moved))?;
    Ok((player, c))
}

fn show(c: &SystemMediaTransportControls, now: Option<&Now>) -> Result<()> {
    let shown = c.DisplayUpdater()?;
    let Some(n) = now else {
        shown.ClearAll()?;
        shown.Update()?;
        return c.SetPlaybackStatus(MediaPlaybackStatus::Stopped);
    };
    shown.SetType(MediaPlaybackType::Music)?;
    let music = shown.MusicProperties()?;
    music.SetTitle(&HSTRING::from(n.title.as_str()))?;
    music.SetArtist(&HSTRING::from(n.artist.as_str()))?;
    if let Some(path) = &n.art {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
        shown.SetThumbnail(&RandomAccessStreamReference::CreateFromFile(&file)?)?;
    }
    shown.Update()?;
    let ticks = |seconds: f64| TimeSpan { Duration: (seconds * 1e7) as i64 };
    let line = SystemMediaTransportControlsTimelineProperties::new()?;
    line.SetStartTime(ticks(0.0))?;
    line.SetMinSeekTime(ticks(0.0))?;
    line.SetEndTime(ticks(n.length))?;
    line.SetMaxSeekTime(ticks(n.length))?;
    line.SetPosition(ticks(n.at))?;
    c.UpdateTimelineProperties(&line)?;
    c.SetPlaybackStatus(if n.playing { MediaPlaybackStatus::Playing } else { MediaPlaybackStatus::Paused })
}
