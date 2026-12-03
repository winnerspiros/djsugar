package app.djsugar;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Icon;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.IBinder;
import java.io.FileWriter;
import java.io.IOException;

/// The song playing in the notification shade and on the lock screen, with its buttons, and to the media keys of
/// headphones and cars. The app tells it what plays; what is pressed is written as a word on a line of the file
/// the app named, for it to read.
public class Playing extends Service {
    private static final String CHANNEL = "playing";
    private MediaSession session;
    private String out;
    private String artPath;
    private Bitmap art;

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
                say("play");
            }

            @Override
            public void onPause() {
                say("pause");
            }

            @Override
            public void onSkipToNext() {
                say("next");
            }

            @Override
            public void onSkipToPrevious() {
                say("prev");
            }

            @Override
            public void onSeekTo(long ms) {
                say("seek " + ms);
            }
        });
        session.setActive(true);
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
            say(action);
        } else {
            show(intent);
        }
        return START_NOT_STICKY;
    }

    @Override
    public void onDestroy() {
        session.release();
        super.onDestroy();
    }

    /// What the app says plays, in the session and the notification.
    private void show(Intent in) {
        out = in.getStringExtra("out");
        String title = in.getStringExtra("title");
        String artist = in.getStringExtra("artist");
        String path = in.getStringExtra("art");
        boolean on = in.getBooleanExtra("playing", false);
        if (path == null) {
            art = null;
        } else if (!path.equals(artPath)) {
            art = BitmapFactory.decodeFile(path);
        }
        artPath = path;
        MediaMetadata.Builder about = new MediaMetadata.Builder()
            .putString(MediaMetadata.METADATA_KEY_TITLE, title)
            .putString(MediaMetadata.METADATA_KEY_ARTIST, artist)
            .putLong(MediaMetadata.METADATA_KEY_DURATION, in.getLongExtra("length", 0));
        if (art != null) {
            about.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, art);
        }
        session.setMetadata(about.build());
        long can = PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE | PlaybackState.ACTION_PLAY_PAUSE
            | PlaybackState.ACTION_SKIP_TO_NEXT | PlaybackState.ACTION_SKIP_TO_PREVIOUS | PlaybackState.ACTION_SEEK_TO;
        int state = on ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED;
        session.setPlaybackState(
            new PlaybackState.Builder().setActions(can).setState(state, in.getLongExtra("at", 0), on ? 1f : 0f).build());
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

    private void say(String word) {
        if (out == null) {
            return;
        }
        try (FileWriter w = new FileWriter(out, true)) {
            w.write(word + "\n");
        } catch (IOException e) {
            // The app reads none of it then; nothing is lost but the press.
        }
    }
}
