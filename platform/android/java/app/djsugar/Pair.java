package app.djsugar;

import android.Manifest;
import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.RemoteInput;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import java.io.File;
import java.io.FileOutputStream;

/// What the platform must do for silent updates' setup; the pairing and adb themselves are the app's Rust.
/// It opens Wireless debugging, takes the pairing code from a notification's reply, finds adbd's ports on the
/// phone, turns wireless debugging on again after a restart, and tries the phone's own hotspot for it.
final class Pair {
    static final String CODE = "app.djsugar.PAIR_CODE";
    static final String REVIVE = "app.djsugar.REVIVE";
    static final String HOTSPOT = "app.djsugar.HOTSPOT";
    static final int NOTE = 7301;
    static WifiManager.LocalOnlyHotspotReservation hotspot;

    static void write(String dir, String name, String text) {
        try (FileOutputStream out = new FileOutputStream(new File(dir, name))) {
            out.write(text.getBytes("UTF-8"));
        } catch (Exception e) {
            android.util.Log.w("djsugar", "update: could not keep " + name + ": " + e);
        }
    }

    /// The one-time setup: asks for notifications, posts the code's reply, opens Wireless debugging beside it.
    static void setup(Activity a, String dir) {
        if (a.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
                || a.checkSelfPermission(Manifest.permission.NEARBY_WIFI_DEVICES) != PackageManager.PERMISSION_GRANTED) {
            a.requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS, Manifest.permission.NEARBY_WIFI_DEVICES}, 7);
        }
        ask(a, dir, "Type the 6-digit code here",
                "In Wireless debugging, tap \"Pair device with pairing code\", then type its code here.");
        discover(a, dir);
        Intent open = new Intent(Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS)
                .putExtra(":settings:fragment_args_key", "toggle_adb_wireless")
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_LAUNCH_ADJACENT);
        try {
            a.startActivity(open);
        } catch (Exception e) {
            write(dir, "setup.said", "no developer options");
        }
    }

    static void ask(Context c, String dir, String title, String text) {
        NotificationManager nm = c.getSystemService(NotificationManager.class);
        nm.createNotificationChannel(new NotificationChannel("setup", "Silent updates setup", NotificationManager.IMPORTANCE_HIGH));
        Intent back = new Intent(c, Installed.class).setAction(CODE).putExtra("dir", dir);
        PendingIntent pending = PendingIntent.getBroadcast(c, NOTE, back, PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        RemoteInput input = new RemoteInput.Builder("code").setLabel("Pairing code").build();
        Notification.Action reply = new Notification.Action.Builder(null, "Enter code", pending).addRemoteInput(input).build();
        Notification n = new Notification.Builder(c, "setup")
                .setSmallIcon(android.R.drawable.stat_sys_download)
                .setContentTitle(title)
                .setContentText(text)
                .setStyle(new Notification.BigTextStyle().bigText(text))
                .addAction(reply)
                .setOnlyAlertOnce(true)
                .build();
        nm.notify(NOTE, n);
    }

    /// The code typed into the notification goes to the app's folder, where the pairing takes it.
    static void code(Context c, Intent intent) {
        Bundle got = RemoteInput.getResultsFromIntent(intent);
        String dir = intent.getStringExtra("dir");
        if (got == null || dir == null) {
            return;
        }
        CharSequence code = got.getCharSequence("code");
        write(dir, "pair.code", code == null ? "" : code.toString().replaceAll("[^0-9]", ""));
        c.getSystemService(NotificationManager.class).notify(NOTE, new Notification.Builder(c, "setup")
                .setSmallIcon(android.R.drawable.stat_sys_download)
                .setContentTitle("Pairing DJ Sugar…")
                .setTimeoutAfter(60000)
                .build());
    }

    /// adbd's pairing and connection ports on this phone, as it announces them, written for the app.
    static void discover(Context c, String dir) {
        NsdManager nsd = c.getSystemService(NsdManager.class);
        for (String[] kind : new String[][] {{"_adb-tls-pairing._tcp", "pair.port"}, {"_adb-tls-connect._tcp", "connect.port"}}) {
            NsdManager.DiscoveryListener l = new NsdManager.DiscoveryListener() {
                public void onServiceFound(NsdServiceInfo s) {
                    nsd.resolveService(s, new NsdManager.ResolveListener() {
                        public void onServiceResolved(NsdServiceInfo r) {
                            write(dir, kind[1], Integer.toString(r.getPort()));
                        }

                        public void onResolveFailed(NsdServiceInfo r, int e) {}
                    });
                }

                public void onServiceLost(NsdServiceInfo s) {}

                public void onDiscoveryStarted(String t) {}

                public void onDiscoveryStopped(String t) {}

                public void onStartDiscoveryFailed(String t, int e) {}

                public void onStopDiscoveryFailed(String t, int e) {}
            };
            try {
                nsd.discoverServices(kind[0], NsdManager.PROTOCOL_DNS_SD, l);
                new Handler(Looper.getMainLooper()).postDelayed(() -> {
                    try {
                        nsd.stopServiceDiscovery(l);
                    } catch (Exception e) {
                        // Already stopped.
                    }
                }, 180000);
            } catch (Exception e) {
                android.util.Log.w("djsugar", "update: no service discovery: " + e);
            }
        }
    }

    /// Wireless debugging on, which WRITE_SECURE_SETTINGS (granted at setup, kept across restarts) allows.
    static boolean wireless(Context c) {
        try {
            return Settings.Global.putInt(c.getContentResolver(), "adb_wifi_enabled", 1);
        } catch (Exception e) {
            return false;
        }
    }

    /// With no Wi-Fi, the phone's own local-only hotspot (no internet, no other device) is a Wi-Fi network
    /// wireless debugging accepts on Android 11-16; Android 17 stops adbd without a real one, so it is not tried.
    static void hotspot(Context c, String dir) {
        if (Build.VERSION.SDK_INT > 36) {
            write(dir, "hotspot.said", "not on this Android");
            return;
        }
        try {
            c.getSystemService(WifiManager.class).startLocalOnlyHotspot(new WifiManager.LocalOnlyHotspotCallback() {
                public void onStarted(WifiManager.LocalOnlyHotspotReservation r) {
                    hotspot = r;
                    write(dir, "hotspot.said", "on");
                    Handler h = new Handler(Looper.getMainLooper());
                    for (int i = 0; i < 15; i++) {
                        h.postDelayed(() -> wireless(c), i * 2000L);
                    }
                    h.postDelayed(Pair::hotspotOff, 120000);
                }

                public void onFailed(int reason) {
                    write(dir, "hotspot.said", "failed " + reason);
                }
            }, new Handler(Looper.getMainLooper()));
        } catch (Exception e) {
            write(dir, "hotspot.said", "failed " + e);
        }
    }

    static void hotspotOff() {
        if (hotspot != null) {
            hotspot.close();
            hotspot = null;
        }
    }
}
