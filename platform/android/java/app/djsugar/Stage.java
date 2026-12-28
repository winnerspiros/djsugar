package app.djsugar;

import android.app.NativeActivity;
import android.content.Context;
import android.os.Bundle;
import android.text.Editable;
import android.text.InputType;
import android.text.Selection;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

/**
 * The app's screen: NativeActivity with an unseen field for the phone's keyboard to type into, so what it does
 * (whole words, accents, Greek, swiping, its own held delete, moving the caret) arrives as it meant it. The app
 * reads the words and caret with {@link #typed} and tells changes of its own with {@link #typeInto}. Places
 * crossing to the app are counted in characters (code points), as Rust counts them.
 */
public class Stage extends NativeActivity {
    private Field field;
    private final Object lock = new Object();
    private String text = "";
    /** The words the app was last given: it sending others means it changed them itself. */
    private String given = "";
    private int anchor, at;
    private boolean changed, entered;
    /** Whether the app has a field being typed in. Read and set on the UI thread. */
    private boolean wanted;

    /** Firebase Test Lab's game loop: the app plays and times a song, and the log is handed back after this long. */
    private static final String LOOP = "com.google.intent.action.TEST_LOOP";
    private static final long LOOP_MS = 240_000;
    /** The loop's scenarios: 1 plays a song; 2 also has the system make the activity anew 3 s in, as a phone may on
     * a change it does not hand over; 3 runs 540 s, for models whose parts were put on the phone beforehand; 4 runs
     * as long, with a long stretch of the Library's glass, then the song's video, then the decks. */
    private static final int RECREATE = 2, LONG = 3, GLASS = 4;
    /** The activity on screen now, which ends the loop: one made anew takes over from the first. */
    private static Stage current;
    /** The Wi-Fi network as the system hands it over, read by the app (torch.rs) to tie lamp sockets to it, and a
     * count of its changes, after which the app times its lamps again. */
    static volatile android.net.Network wifi;
    static volatile int nets;
    private static boolean watching;

    @Override
    protected void onCreate(Bundle saved) {
        // Marked before the app starts, which reads the mark once.
        android.content.Intent asked = getIntent();
        boolean loop = asked != null && LOOP.equals(asked.getAction());
        java.io.File dir = getExternalFilesDir(null);
        java.io.File mark = dir == null ? null : new java.io.File(dir, "loop");
        int scenario = asked == null ? 1 : asked.getIntExtra("scenario", 1);
        if (mark != null) {
            // The mark says the scenario, which the app reads.
            try (java.io.FileOutputStream out = loop ? new java.io.FileOutputStream(mark) : null) {
                if (out != null) out.write(Integer.toString(scenario).getBytes()); else mark.delete();
            } catch (java.io.IOException e) {
                android.util.Log.w("djsugar", "the test loop's mark could not be made", e);
            }
        }
        // The turn the app last asked for, before its window is shown: the first frame is already upright or on its side.
        int way = getSharedPreferences(WAY, MODE_PRIVATE).getInt(WAY, -1);
        if (way >= 0) super.setRequestedOrientation(way);
        super.onCreate(saved);
        current = this;
        if (loop && saved == null) {
            android.os.Handler h = new android.os.Handler(getMainLooper());
            h.postDelayed(() -> current.endLoop(asked, dir), scenario == LONG || scenario == GLASS ? 540_000 : LOOP_MS);
            if (scenario == RECREATE) h.postDelayed(() -> current.recreate(), 3_000);
        }
        fastest();
        watchWifi();
        field = new Field(this);
        addContentView(field, new ViewGroup.LayoutParams(1, 1));
    }

    /** Wi-Fi asked for by its transport: a scan of every network may miss it, or meet a VPN that also says Wi-Fi. */
    private void watchWifi() {
        if (watching) return;
        android.net.ConnectivityManager cm = getSystemService(android.net.ConnectivityManager.class);
        if (cm == null) return;
        android.net.NetworkRequest want = new android.net.NetworkRequest.Builder()
                .addTransportType(android.net.NetworkCapabilities.TRANSPORT_WIFI)
                .removeCapability(android.net.NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .build();
        try {
            cm.registerNetworkCallback(want, new android.net.ConnectivityManager.NetworkCallback() {
                @Override
                public void onAvailable(android.net.Network n) {
                    wifi = n;
                    nets++;
                }

                @Override
                public void onLost(android.net.Network n) {
                    if (n.equals(wifi)) wifi = null;
                    nets++;
                }
            });
            watching = true;
        } catch (RuntimeException e) {
            android.util.Log.w("djsugar", "Wi-Fi is not watched", e);
        }
    }

    /** Where the turn the app asks for is kept for the next start. */
    private static final String WAY = "orientation";

    /** Asked by the app as the player or the decks are shown; kept so the next start opens the same way. */
    @Override
    public void setRequestedOrientation(int way) {
        super.setRequestedOrientation(way);
        getSharedPreferences(WAY, MODE_PRIVATE).edit().putInt(WAY, way).apply();
    }

    /** Ends a test loop: the log is written where the loop asked for its results, and the app closes. */
    private void endLoop(android.content.Intent asked, java.io.File dir) {
        android.net.Uri out = asked.getData();
        if (out != null && dir != null) {
            try (java.io.InputStream in = new java.io.FileInputStream(new java.io.File(dir, "djsugar.log"));
                 android.os.ParcelFileDescriptor fd = getContentResolver().openFileDescriptor(out, "w");
                 java.io.OutputStream to = new java.io.FileOutputStream(fd.getFileDescriptor())) {
                byte[] buf = new byte[1 << 16];
                for (int n; (n = in.read(buf)) > 0; ) to.write(buf, 0, n);
            } catch (Exception e) {
                android.util.Log.w("djsugar", "the test loop's log could not be handed back", e);
            }
        }
        new java.io.File(dir, "loop").delete();
        finishAndRemoveTask();
    }

    /** The system runs short of memory: once the app is out of sight, or whenever it is very short, the app lets
     * go of what it makes again on demand. */
    @Override
    public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        if (level >= TRIM_MEMORY_UI_HIDDEN || level == TRIM_MEMORY_RUNNING_CRITICAL) trimmed(level);
    }

    @Override
    public void onLowMemory() {
        super.onLowMemory();
        trimmed(TRIM_MEMORY_COMPLETE);
    }

    /** Lets go in the app (lib.rs), which the activity loaded already; loaded again here for its methods. */
    private static void trimmed(int level) {
        try {
            System.loadLibrary("djsugar");
            trim(level);
        } catch (UnsatisfiedLinkError e) {
            android.util.Log.w("djsugar", "memory could not be let go", e);
        }
    }

    private static native void trim(int level);

    /** A new resolution, another screen or a desk's monitor: the quickest refresh is asked of what is there now. */
    @Override
    public void onConfigurationChanged(android.content.res.Configuration c) {
        super.onConfigurationChanged(c);
        fastest();
    }

    /** What bars (hidden too), cutout and rounded corners take in from the left, top, right, bottom: 16 bits each. */
    public long safe() {
        android.view.View decor = getWindow().getDecorView();
        android.view.WindowInsets w = decor.getRootWindowInsets();
        if (w == null) return 0;
        int types = android.view.WindowInsets.Type.systemBars() | android.view.WindowInsets.Type.displayCutout();
        android.graphics.Insets i = w.getInsetsIgnoringVisibility(types);
        int[] e = {i.left, i.top, i.right, i.bottom};
        // A rounded corner's curve stays outside a box about three tenths of its radius in from both its sides.
        int[][] sides = {{0, 1}, {2, 1}, {2, 3}, {0, 3}};
        for (int p = 0; p < 4; p++) {
            android.view.RoundedCorner c = w.getRoundedCorner(p);
            if (c == null) continue;
            int r = c.getRadius() * 3 / 10;
            for (int s : sides[p]) e[s] = Math.max(e[s], r);
        }
        long out = 0;
        for (int s = 3; s >= 0; s--) out = out << 16 | (Math.min(e[s], 0xffff) & 0xffff);
        return out;
    }

    /** Asks for the screen's quickest refresh at its own size; frames are drawn only while something moves. */
    private void fastest() {
        android.view.Display d = getDisplay();
        android.view.Display.Mode now = d.getMode(), best = now;
        for (android.view.Display.Mode m : d.getSupportedModes()) {
            boolean same = m.getPhysicalWidth() == now.getPhysicalWidth() && m.getPhysicalHeight() == now.getPhysicalHeight();
            if (same && m.getRefreshRate() > best.getRefreshRate()) best = m;
        }
        android.view.WindowManager.LayoutParams p = getWindow().getAttributes();
        p.preferredDisplayModeId = best.getModeId();
        getWindow().setAttributes(p);
    }

    /** Holds the screen on while a deck plays, through a wake lock: a window flag would lay the window out again. */
    private android.os.PowerManager.WakeLock awake;
    private boolean playing, held;
    private final android.os.Handler later = new android.os.Handler(android.os.Looper.getMainLooper());
    private final Runnable letGo = () -> hold(false);

    /** Called by the app as decks start and stop; the screen is let go 30 s after the last stops. */
    public void playing(boolean on) {
        runOnUiThread(() -> {
            playing = on;
            later.removeCallbacks(letGo);
            if (on) hold(true); else later.postDelayed(letGo, 30_000);
        });
    }

    @SuppressWarnings("deprecation")
    private void hold(boolean on) {
        if (awake == null) {
            android.os.PowerManager pm = (android.os.PowerManager) getSystemService(Context.POWER_SERVICE);
            int kind = android.os.PowerManager.SCREEN_BRIGHT_WAKE_LOCK | android.os.PowerManager.ON_AFTER_RELEASE;
            awake = pm.newWakeLock(kind, "djsugar:playing");
            awake.setReferenceCounted(false);
        }
        // Four hours at most, so a missed stop never holds it for good.
        if (on) awake.acquire(4 * 3600_000L); else if (awake.isHeld()) awake.release();
        if (on != held) android.util.Log.i("djsugar", on ? "screen kept on while playing" : "screen let go");
        held = on;
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (playing) hold(true);
    }

    @Override
    protected void onPause() {
        later.removeCallbacks(letGo);
        hold(false);
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        later.removeCallbacks(letGo);
        hold(false);
        super.onDestroy();
    }

    private InputMethodManager keyboard() {
        return (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
    }

    private static int units(CharSequence s, int chars) {
        int n = Math.max(0, Math.min(chars, Character.codePointCount(s, 0, s.length())));
        return Character.offsetByCodePoints(s, 0, n);
    }

    private static int chars(CharSequence s, int units) {
        return Character.codePointCount(s, 0, Math.max(0, Math.min(units, s.length())));
    }

    /** Puts the app's words and caret in the field; with {@code open}, focuses it and shows the keyboard. */
    public void typeInto(final String words, final int from, final int to, final boolean open) {
        runOnUiThread(() -> {
            Editable e = field.edit;
            // Keys pressed that the app has not yet read are newer than what it sends: they stand, unless the
            // app has changed the words itself, as by clearing them.
            boolean ahead;
            synchronized (lock) {
                ahead = changed && words.equals(given);
                if (!ahead) given = words;
            }
            boolean same = ahead || e.toString().equals(words);
            if (!same) e.replace(0, e.length(), words);
            int a = ahead ? Selection.getSelectionStart(e) : units(e, from);
            int b = ahead ? Selection.getSelectionEnd(e) : units(e, to);
            if (!ahead) Selection.setSelection(e, a, b);
            InputMethodManager k = keyboard();
            wanted = true;
            // The field may have lost its focus to the screen under it: what is typed then goes nowhere.
            boolean lost = !field.isFocused();
            if (lost) field.requestFocus();
            // The word the keyboard is still forming is let go only where the keyboard is started afresh and
            // forgets it too. Let go under a keyboard that goes on forming it, its next letter is put beside
            // the word instead of over it, so letters come twice, and its delete, the word sent one shorter,
            // takes nothing away.
            boolean restart = open || !same || lost;
            if (restart) BaseInputConnection.removeComposingSpans(e);
            if (open) {
                k.restartInput(field);
                show(8);
            } else if (restart) {
                k.restartInput(field);
            } else {
                k.updateSelection(field, Math.min(a, b), Math.max(a, b),
                        BaseInputConnection.getComposingSpanStart(e), BaseInputConnection.getComposingSpanEnd(e));
            }
        });
    }

    /** Shows the keyboard, asked again every 60 ms while the field is not yet tied to it (a few tries). */
    private void show(int tries) {
        if (!wanted) return;
        field.requestFocus();
        android.view.WindowInsetsController c = getWindow().getInsetsController();
        if (c != null) c.show(android.view.WindowInsets.Type.ime());
        boolean shown = keyboard().showSoftInput(field, 0) && keyboard().isActive(field);
        if (!shown && tries > 1) later.postDelayed(() -> show(tries - 1), 60);
    }

    public void typeEnd() {
        runOnUiThread(() -> {
            wanted = false;
            keyboard().hideSoftInputFromWindow(field.getWindowToken(), 0);
            field.clearFocus();
        });
    }

    /** What the keyboard did since last asked: anchor, caret, search pressed (1 or 0) and the words, joined by U+0001; null when nothing. */
    public String typed() {
        synchronized (lock) {
            if (!changed) return null;
            changed = false;
            given = text;
            String out = anchor + "\u0001" + at + "\u0001" + (entered ? 1 : 0) + "\u0001" + text;
            entered = false;
            return out;
        }
    }

    /** One request to the token minting web view, which lives in a process of its own (see {@link Mint}). */
    /** The lasting Google sign-in, sealed with a Keystore key that never leaves it; empty when it cannot be. */
    public String seal(String text) {
        return Vault.seal(text);
    }

    public String unseal(String text) {
        return Vault.open(text);
    }

    public String mint(int code, String a, String b, String c) throws Exception {
        return Mint.call(this, code, a, b, c);
    }

    private void told() {
        Editable e = field.edit;
        synchronized (lock) {
            text = e.toString();
            anchor = chars(e, Selection.getSelectionStart(e));
            at = chars(e, Selection.getSelectionEnd(e));
            changed = true;
        }
    }

    /** When the phone's keyboard last put text in, in uptime ms: a key it typed is not typed again. */
    private long committed;

    private final class Field extends View {
        final Editable edit = Editable.Factory.getInstance().newEditable("");

        Field(Context c) {
            super(c);
            setFocusable(true);
            setFocusableInTouchMode(true);
        }

        /** Focus taken away while a field is typed in is taken back, and the keyboard tied to it again. */
        @Override
        protected void onFocusChanged(boolean has, int way, android.graphics.Rect last) {
            super.onFocusChanged(has, way, last);
            if (!has && wanted) post(() -> {
                if (wanted && !isFocused() && requestFocus()) keyboard().restartInput(this);
            });
        }

        /** Back in front with a field still typed in: the keyboard is tied to it again. */
        @Override
        public void onWindowFocusChanged(boolean has) {
            super.onWindowFocusChanged(has);
            if (has && wanted) post(() -> {
                if (!wanted) return;
                requestFocus();
                keyboard().restartInput(this);
            });
        }

        /** A plugged in keyboard's letter the phone's keyboard did not already put in. */
        @Override
        public boolean onKeyDown(int code, KeyEvent k) {
            int c = k.getUnicodeChar();
            if (c == 0 || k.isCtrlPressed()) return super.onKeyDown(code, k);
            if (committed < k.getEventTime()) {
                int a = Selection.getSelectionStart(edit), b = Selection.getSelectionEnd(edit);
                if (a < 0 || b < 0) a = b = edit.length();
                edit.replace(Math.min(a, b), Math.max(a, b), new String(Character.toChars(c)));
                told();
            }
            return true;
        }

        @Override
        public boolean onCheckIsTextEditor() {
            return true;
        }

        @Override
        public InputConnection onCreateInputConnection(EditorInfo out) {
            // A keyboard that guesses at words keeps a word of its own in hand, and puts it back over what the
            // app has cleared or changed: this one is asked for plain letters, each given as it is pressed.
            out.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
                    | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
            out.imeOptions = EditorInfo.IME_ACTION_SEARCH | EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN;
            out.initialSelStart = Selection.getSelectionStart(edit);
            out.initialSelEnd = Selection.getSelectionEnd(edit);
            return new Link(this);
        }
    }

    private final class Link extends BaseInputConnection {
        Link(View v) {
            super(v, true);
        }

        @Override
        public Editable getEditable() {
            return field.edit;
        }

        private boolean then(boolean done) {
            told();
            return done;
        }

        @Override
        public boolean commitText(CharSequence t, int to) {
            committed = android.os.SystemClock.uptimeMillis();
            return then(super.commitText(t, to));
        }

        @Override
        public boolean setComposingText(CharSequence t, int to) {
            return then(super.setComposingText(t, to));
        }

        @Override
        public boolean setComposingRegion(int a, int b) {
            return then(super.setComposingRegion(a, b));
        }

        @Override
        public boolean finishComposingText() {
            return then(super.finishComposingText());
        }

        @Override
        public boolean deleteSurroundingText(int before, int after) {
            return then(super.deleteSurroundingText(before, after));
        }

        @Override
        public boolean deleteSurroundingTextInCodePoints(int before, int after) {
            return then(super.deleteSurroundingTextInCodePoints(before, after));
        }

        @Override
        public boolean setSelection(int a, int b) {
            return then(super.setSelection(a, b));
        }

        @Override
        public boolean performEditorAction(int action) {
            synchronized (lock) {
                entered = true;
                changed = true;
            }
            return true;
        }

        /** Keys a keyboard sends rather than text: deleting, the arrows, enter, and the odd character. */
        @Override
        public boolean sendKeyEvent(KeyEvent k) {
            if (k.getAction() != KeyEvent.ACTION_DOWN) return true;
            Editable e = field.edit;
            int a = Selection.getSelectionStart(e), b = Selection.getSelectionEnd(e);
            // No caret placed yet: keys go at the end of what is there.
            if (a < 0 || b < 0) a = b = e.length();
            int lo = Math.max(0, Math.min(a, b)), hi = Math.max(a, b);
            switch (k.getKeyCode()) {
                case KeyEvent.KEYCODE_DEL:
                    if (lo == hi && lo > 0) lo = Character.offsetByCodePoints(e, lo, -1);
                    e.delete(lo, hi);
                    break;
                case KeyEvent.KEYCODE_FORWARD_DEL:
                    if (lo == hi && hi < e.length()) hi = Character.offsetByCodePoints(e, hi, 1);
                    e.delete(lo, hi);
                    break;
                case KeyEvent.KEYCODE_DPAD_LEFT:
                    Selection.setSelection(e, lo == hi && lo > 0 ? Character.offsetByCodePoints(e, lo, -1) : lo);
                    break;
                case KeyEvent.KEYCODE_DPAD_RIGHT:
                    Selection.setSelection(e, lo == hi && hi < e.length() ? Character.offsetByCodePoints(e, hi, 1) : hi);
                    break;
                case KeyEvent.KEYCODE_ENTER:
                    return performEditorAction(EditorInfo.IME_ACTION_SEARCH);
                default:
                    int c = k.getUnicodeChar();
                    if (c == 0) return true;
                    e.replace(lo, hi, new String(Character.toChars(c)));
            }
            return then(true);
        }
    }
}
