package app.djsugar;

import android.app.Service;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.os.Binder;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Parcel;
import android.os.RemoteException;
import android.os.SystemClock;
import android.webkit.WebSettings;
import android.webkit.WebView;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/// The hidden web view that mints YouTube's tokens, in a process of its own: the web engine reads fonts from Google
/// Play services as it starts, and when those restart the system ends the process that did, so never the music's.
/// Called from any thread but the main one; a request cut off with this process fails and the next starts it again.
public final class Mint extends Service {
    /** Requests: load the page (user agent, base address, page), run a script, read the page's title. */
    public static final int LOAD = 1, EVAL = 2, TITLE = 3;
    private static final long WAIT_MS = 20000;
    private WebView view;

    @Override
    public IBinder onBind(Intent intent) {
        final Handler main = new Handler(Looper.getMainLooper());
        return new Binder() {
            @Override
            protected boolean onTransact(int code, Parcel in, Parcel reply, int flags) throws RemoteException {
                if (code < LOAD || code > TITLE) return super.onTransact(code, in, reply, flags);
                final String a = in.readString(), b = in.readString(), c = in.readString();
                final String[] out = {null};
                final CountDownLatch done = new CountDownLatch(1);
                main.post(() -> {
                    try {
                        out[0] = run(code, a, b, c);
                    } finally {
                        done.countDown();
                    }
                });
                try {
                    done.await(WAIT_MS, TimeUnit.MILLISECONDS);
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                }
                reply.writeString(out[0]);
                return true;
            }
        };
    }

    /** Runs on the main thread, which the web view belongs to. */
    private String run(int code, String a, String b, String c) {
        if (view == null) {
            view = new WebView(this);
            WebSettings settings = view.getSettings();
            settings.setJavaScriptEnabled(true);
            // The page needs nothing from the network; the service calls go through the app.
            settings.setBlockNetworkLoads(true);
        }
        if (code == LOAD) {
            view.getSettings().setUserAgentString(a);
            view.loadDataWithBaseURL(b, c, "text/html", "utf-8", null);
            return "";
        }
        if (code == EVAL) {
            view.evaluateJavascript(a, null);
            return "";
        }
        String title = view.getTitle();
        return title == null ? "" : title;
    }

    @Override
    public void onDestroy() {
        if (view != null) view.destroy();
        super.onDestroy();
    }

    // The app's side: one binding for the app's life, which the system renews when this process is started again.
    private static final Object lock = new Object();
    private static IBinder remote;
    private static boolean bound;
    private static final ServiceConnection link = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName name, IBinder service) {
            synchronized (lock) {
                remote = service;
                lock.notifyAll();
            }
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            synchronized (lock) {
                remote = null;
            }
        }
    };

    private static IBinder connect(Context context) throws InterruptedException {
        synchronized (lock) {
            if (!bound) {
                Context app = context.getApplicationContext();
                bound = app.bindService(new Intent(app, Mint.class), link, Context.BIND_AUTO_CREATE);
                if (!bound) throw new IllegalStateException("token process refused to start");
            }
            long until = SystemClock.uptimeMillis() + WAIT_MS;
            while (remote == null) {
                long left = until - SystemClock.uptimeMillis();
                if (left <= 0) throw new IllegalStateException("token process did not start");
                lock.wait(left);
            }
            return remote;
        }
    }

    /** Sends one request to the web view and returns its answer. */
    public static String call(Context context, int code, String a, String b, String c)
            throws InterruptedException, RemoteException {
        IBinder to = connect(context);
        Parcel in = Parcel.obtain(), reply = Parcel.obtain();
        try {
            in.writeString(a);
            in.writeString(b);
            in.writeString(c);
            to.transact(code, in, reply, 0);
            String out = reply.readString();
            if (out == null) throw new IllegalStateException("web view did not answer");
            return out;
        } finally {
            in.recycle();
            reply.recycle();
        }
    }
}
