package app.djsugar;

import android.app.Activity;
import android.app.Presentation;
import android.content.Context;
import android.hardware.display.DisplayManager;
import android.os.Bundle;
import android.os.Handler;
import android.view.Display;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.WindowManager;

/**
 * The displays besides the phone's own (HDMI, USB-C, a screen cast to) and a full-screen picture on each a venue
 * screen is sent to. The app asks {@link #list} and {@link #changes} and draws on the surface {@link #surface}
 * hands it, made anew when {@link #made} moves on.
 */
public final class Screens implements DisplayManager.DisplayListener {
    private static Screens on;
    private static volatile int changes;
    private static final Surface[] surfaces = new Surface[8];
    private static final int[] made = new int[8];
    private final Activity activity;
    private final DisplayManager displays;
    private final Show[] shows = new Show[8];

    private Screens(Activity a) {
        activity = a;
        displays = (DisplayManager) a.getSystemService(Context.DISPLAY_SERVICE);
    }

    /** Starts watching for displays coming and going; called again, it does nothing. */
    public static void watch(Activity a) {
        a.runOnUiThread(() -> {
            if (on != null) return;
            on = new Screens(a);
            on.displays.registerDisplayListener(on, new Handler(a.getMainLooper()));
            changes++;
        });
    }

    public static int changes() {
        return changes;
    }

    private Display[] found() {
        return displays.getDisplays(DisplayManager.DISPLAY_CATEGORY_PRESENTATION);
    }

    /** Each display found as its name, a tab, its width, an x and its height, a line each. */
    public static String list() {
        Screens s = on;
        if (s == null) return "";
        StringBuilder b = new StringBuilder();
        for (Display d : s.found()) {
            Display.Mode m = d.getMode();
            b.append(d.getName()).append('\t').append(m.getPhysicalWidth()).append('x')
                    .append(m.getPhysicalHeight()).append('\n');
        }
        return b.toString();
    }

    /** Shows the picture full screen on display `index` of those found, or takes it away. */
    public static void show(int index, int asked) {
        boolean shown = asked != 0;
        Screens s = on;
        if (s == null || index < 0 || index >= s.shows.length) return;
        s.activity.runOnUiThread(() -> {
            Show was = s.shows[index];
            Display[] all = s.found();
            Display d = index < all.length ? all[index] : null;
            if (shown && d != null && (was == null || was.getDisplay().getDisplayId() != d.getDisplayId())) {
                if (was != null) was.dismiss();
                Show made = new Show(s.activity, d, index);
                s.shows[index] = made;
                try {
                    made.show();
                } catch (WindowManager.InvalidDisplayException e) {
                    s.shows[index] = null;
                }
            } else if (!shown && was != null) {
                was.dismiss();
                s.shows[index] = null;
            }
        });
    }

    /** The surface to draw display `index` on, or null while there is none. */
    public static synchronized Surface surface(int index) {
        return index >= 0 && index < surfaces.length ? surfaces[index] : null;
    }

    /** Counts the surfaces given for display `index`: a new count is a new surface. */
    public static synchronized int made(int index) {
        return index >= 0 && index < made.length ? made[index] : 0;
    }

    @Override
    public void onDisplayAdded(int id) {
        changes++;
    }

    @Override
    public void onDisplayRemoved(int id) {
        changes++;
        for (int i = 0; i < shows.length; i++) {
            if (shows[i] != null && shows[i].getDisplay().getDisplayId() == id) {
                shows[i].dismiss();
                shows[i] = null;
            }
        }
    }

    @Override
    public void onDisplayChanged(int id) {
        changes++;
    }

    /** The full-screen window on one display, its whole surface handed to the app. */
    private static final class Show extends Presentation implements SurfaceHolder.Callback {
        private final int index;

        Show(Context c, Display d, int index) {
            super(c, d);
            this.index = index;
        }

        @Override
        protected void onCreate(Bundle saved) {
            super.onCreate(saved);
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            SurfaceView v = new SurfaceView(getContext());
            v.getHolder().addCallback(this);
            setContentView(v);
        }

        @Override
        public void surfaceCreated(SurfaceHolder h) {}

        @Override
        public void surfaceChanged(SurfaceHolder h, int format, int w, int ht) {
            synchronized (Screens.class) {
                surfaces[index] = h.getSurface();
                made[index]++;
            }
        }

        @Override
        public void surfaceDestroyed(SurfaceHolder h) {
            synchronized (Screens.class) {
                surfaces[index] = null;
                made[index]++;
            }
        }
    }
}
