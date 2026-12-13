package app.djsugar;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Activity;
import android.app.Application;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Icon;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.net.LocalSocket;
import android.net.LocalSocketAddress;
import android.os.Bundle;
import android.os.IBinder;
import android.os.SystemClock;
import java.io.FileWriter;
import java.io.IOException;
import java.nio.charset.StandardCharsets;

/// The song playing in the notification shade and on the lock screen, with its buttons, and to the media keys of
/// headphones and cars. The app tells it what plays; what is pressed is said as a word down the socket
/// beside the file the app named, or written on a line of that file if nobody hears.
public class Playing extends Service {
    private static final String CHANNEL = "playing";
    private MediaSession session;
    private String out;
    private String artPath;
    private Bitmap art;
    private String title;
    private String artist;
    private long length;
    /// The phone's sound is this app's to play on, as far as it was asked for and not taken since.
    private boolean ours;
    /// Another app took the sound while a song played: the song goes on when it is given back.
    private boolean waiting;
    private AudioFocusRequest wish;
    private Application.ActivityLifecycleCallbacks front;

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public void onCreate() {
        super.onCreate();
        NotificationChannel channel =
            new NotificationChannel(CHANNEL, "Playing", NotificationManager.IMPORTANCE_LOW);
        channel.setShowBadge(false);
        getSystemService(NotificationManager.class).createNotificationChannel(channel);
        session = new MediaSession(this, "DJ Sugar");
        session.setCallback(new MediaSession.Callback() {
            @Override
            public void onPlay() {
                press("play");
            }

            @Override
            public void onPause() {
                press("pause");
            }

            @Override
            public void onSkipToNext() {
                press("next");
            }

            @Override
            public void onSkipToPrevious() {
                press("prev");
            }

            @Override
            public void onSeekTo(long ms) {
                press("seek " + ms);
            }
        });
        session.setActive(true);
        wish = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                .build())
            .setOnAudioFocusChangeListener(this::turn)
            .build();
        front = new Shown();
        getApplication().registerActivityLifecycleCallbacks(front);
    }

    /// The phone's sound taken by another app or given back. A song playing is paused while a call, a video
    /// or another player has it, and goes on when that is over; a quieter moment for a notification is the
    /// phone's own to make.
    private void turn(int change) {
        if (change == AudioManager.AUDIOFOCUS_GAIN) {
            ours = true;
            resume();
        } else if (change == AudioManager.AUDIOFOCUS_LOSS || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) {
            // Taken for good, nothing says when it is free: the app brought back to the front does.
            ours = change != AudioManager.AUDIOFOCUS_LOSS;
            PlaybackState now = session.getController().getPlaybackState();
            if (now != null && now.getState() == PlaybackState.STATE_PLAYING) {
                waiting = true;
                say("yield");
            }
        }
    }

    private void resume() {
        if (waiting) {
            waiting = false;
            say("back");
        }
    }

    /// The app on the screen again: a song another app stopped goes on.
    private final class Shown implements Application.ActivityLifecycleCallbacks {
        @Override
        public void onActivityResumed(Activity a) {
            resume();
        }

        @Override
        public void onActivityCreated(Activity a, Bundle b) {}

        @Override
        public void onActivityStarted(Activity a) {}

        @Override
        public void onActivityPaused(Activity a) {}

        @Override
        public void onActivityStopped(Activity a) {}

        @Override
        public void onActivitySaveInstanceState(Activity a, Bundle b) {}

        @Override
        public void onActivityDestroyed(Activity a) {}
    }

    /// A press of the listener's own: a song they pause stays paused, whoever has the sound.
    private void press(String word) {
        waiting = false;
        say(word);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        if (intent == null) {
            return START_NOT_STICKY;
        }
        String action = intent.getAction();
        if ("gone".equals(action)) {
            stopForeground(STOP_FOREGROUND_REMOVE);
            stopSelf();
        } else if (action != null) {
            press(action);
        } else {
            show(intent);
        }
        return START_NOT_STICKY;
    }

    /// The app swiped away is the app closed: nothing of it plays on or stays behind.
    @Override
    public void onTaskRemoved(Intent root) {
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
        android.os.Process.killProcess(android.os.Process.myPid());
    }

    @Override
    public void onDestroy() {
        getApplication().unregisterActivityLifecycleCallbacks(front);
        getSystemService(AudioManager.class).abandonAudioFocusRequest(wish);
        session.release();
        super.onDestroy();
    }

    /// What the app says plays, in the session and the notification.
    private void show(Intent in) {
        out = in.getStringExtra("out");
        title = in.getStringExtra("title");
        artist = in.getStringExtra("artist");
        length = in.getLongExtra("length", 0);
        String path = in.getStringExtra("art");
        if (path == null) {
            art = null;
        } else if (!path.equals(artPath)) {
            art = BitmapFactory.decodeFile(path);
        }
        artPath = path;
        draw(in.getBooleanExtra("playing", false), in.getLongExtra("at", 0));
    }

    /// The session and the notification as playing or paused at `at` milliseconds.
    private void draw(boolean on, long at) {
        if (on && !ours) {
            ours = getSystemService(AudioManager.class).requestAudioFocus(wish)
                == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
        }
        MediaMetadata.Builder about = new MediaMetadata.Builder()
            .putString(MediaMetadata.METADATA_KEY_TITLE, title)
            .putString(MediaMetadata.METADATA_KEY_ARTIST, artist)
            .putLong(MediaMetadata.METADATA_KEY_DURATION, length);
        if (art != null) {
            about.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, art);
        }
        session.setMetadata(about.build());
        long can = PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE | PlaybackState.ACTION_PLAY_PAUSE
            | PlaybackState.ACTION_SKIP_TO_NEXT | PlaybackState.ACTION_SKIP_TO_PREVIOUS | PlaybackState.ACTION_SEEK_TO;
        int state = on ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED;
        session.setPlaybackState(
            new PlaybackState.Builder().setActions(can).setState(state, at, on ? 1f : 0f).build());
        Intent app = getPackageManager().getLaunchIntentForPackage(getPackageName());
        Notification.Builder n = new Notification.Builder(this, CHANNEL)
            .setSmallIcon(mark())
            .setContentTitle(title)
            .setContentText(artist)
            .setLargeIcon(art)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setShowWhen(false)
            .addAction(button(android.R.drawable.ic_media_previous, "Previous", "prev"))
            .addAction(on ? button(android.R.drawable.ic_media_pause, "Pause", "pause")
                          : button(android.R.drawable.ic_media_play, "Play", "play"))
            .addAction(button(android.R.drawable.ic_media_next, "Next", "next"))
            .setStyle(new Notification.MediaStyle()
                .setMediaSession(session.getSessionToken())
                .setShowActionsInCompactView(0, 1, 2));
        if (app != null) {
            n.setContentIntent(PendingIntent.getActivity(this, 0, app, PendingIntent.FLAG_IMMUTABLE));
        }
        startForeground(1, n.build(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
    }

    /// The logo's donut drawn in one colour for the status bar; the app's icon if the build left it out. Looked
    /// up by name, as the build makes no R class.
    private int mark() {
        int id = getResources().getIdentifier("ic_note", "drawable", getPackageName());
        return id != 0 ? id : getApplicationInfo().icon;
    }

    private Notification.Action button(int icon, String name, String word) {
        Intent press = new Intent(this, Playing.class).setAction(word);
        PendingIntent p = PendingIntent.getService(this, word.hashCode(), press, PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Action.Builder(Icon.createWithResource("android", icon), name, p).build();
    }

    /// Tells the app of a press. A pause or a play shows on the button at once, before the app answers: it
    /// says what plays again as soon as it has done it.
    private void say(String word) {
        if (out == null) {
            return;
        }
        boolean play = "play".equals(word);
        if (play || "pause".equals(word)) {
            PlaybackState was = session.getController().getPlaybackState();
            long at = was == null ? 0 : was.getPosition();
            if (was != null && was.getState() == PlaybackState.STATE_PLAYING) {
                at += SystemClock.elapsedRealtime() - was.getLastPositionUpdateTime();
            }
            draw(play, at);
        }
        String heard = out.replaceAll("\\.[^./]*$", "") + ".heard";
        try (LocalSocket to = new LocalSocket()) {
            to.connect(new LocalSocketAddress(heard, LocalSocketAddress.Namespace.FILESYSTEM));
            to.getOutputStream().write((word + "\n").getBytes(StandardCharsets.UTF_8));
            return;
        } catch (IOException e) {
            // Nobody hears there: the file is read a little later.
        }
        try (FileWriter w = new FileWriter(out, true)) {
            w.write(word + "\n");
        } catch (IOException e) {
            // The app reads none of it then; nothing is lost but the press.
        }
    }
}
