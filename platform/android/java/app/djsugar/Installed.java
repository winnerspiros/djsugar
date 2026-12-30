package app.djsugar;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInstaller;
import java.io.File;

/// Auto update from the app's own process, in front or not: "INSTALL" commits the APK, "STATUS" takes Android's
/// answer (a tap it wants is asked by a notification), and MY_PACKAGE_REPLACED reopens the app if it was in front.
public class Installed extends BroadcastReceiver {
    static final String INSTALL = "app.djsugar.INSTALL";
    static final String STATUS = "app.djsugar.INSTALL_STATUS";
    private static final String CHANNEL = "update";
    private static final int READY = 7;

    @Override
    public void onReceive(Context c, Intent intent) {
        String action = intent.getAction();
        File mark = new File(c.getNoBackupFilesDir(), "relaunch");
        if (Intent.ACTION_MY_PACKAGE_REPLACED.equals(action)) {
            if (mark.delete()) {
                Intent open = c.getPackageManager().getLaunchIntentForPackage(c.getPackageName());
                try {
                    open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                    c.startActivity(open);
                } catch (Exception e) {
                    // Android does not let it open from here: the new build waits for the DJ's tap.
                }
            }
        } else if (INSTALL.equals(action)) {
            String apk = intent.getStringExtra("apk");
            boolean fore = "1".equals(intent.getStringExtra("fore"));
            PendingResult done = goAsync();
            new Thread(() -> {
                try {
                    if (!c.getPackageManager().canRequestPackageInstalls()) {
                        Update.said(apk, -100);
                        return;
                    }
                    if (fore) {
                        try {
                            mark.createNewFile();
                        } catch (Exception e) {
                            // Then it does not open again by itself.
                        }
                    }
                    Intent back = new Intent(c, Installed.class).setAction(STATUS).putExtra("apk", apk).putExtra("fore", fore);
                    int code = Update.commit(c, apk, id -> PendingIntent.getBroadcast(c, id, back, PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT).getIntentSender());
                    if (code != 0) {
                        mark.delete();
                        Update.said(apk, code);
                    }
                } finally {
                    done.finish();
                }
            }).start();
        } else if (STATUS.equals(action)) {
            int status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
            String apk = intent.getStringExtra("apk");
            if (status == PackageInstaller.STATUS_SUCCESS) {
                return;
            }
            mark.delete();
            android.util.Log.w("djsugar", "update: auto install said " + status + ": " + intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE));
            if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                Intent confirm = intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent.class);
                if (confirm != null && intent.getBooleanExtra("fore", false)) {
                    try {
                        confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                        c.startActivity(confirm);
                        return;
                    } catch (Exception e) {
                        // Then the notification asks instead.
                    }
                }
                if (confirm != null) {
                    ask(c, confirm);
                }
                status = -103;
            }
            Update.said(apk, status);
        }
    }

    /// Android wants the DJ's tap for this install (the first self-update, or before Android 12): a notification
    /// opens its confirm screen.
    private static void ask(Context c, Intent confirm) {
        NotificationManager nm = c.getSystemService(NotificationManager.class);
        nm.deleteNotificationChannel("setup");
        nm.createNotificationChannel(new NotificationChannel(CHANNEL, "Updates", NotificationManager.IMPORTANCE_DEFAULT));
        confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        PendingIntent tap = PendingIntent.getActivity(c, 0, confirm, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        nm.notify(READY, new Notification.Builder(c, CHANNEL)
                .setSmallIcon(android.R.drawable.stat_sys_download_done)
                .setContentTitle("Update ready - tap to install")
                .setContentIntent(tap)
                .setAutoCancel(true)
                .build());
    }
}
