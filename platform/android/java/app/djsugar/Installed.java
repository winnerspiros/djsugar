package app.djsugar;

import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInstaller;
import java.io.File;

/// Auto update without a tap, from the app's own process, in front or not: "INSTALL" commits the APK, "STATUS"
/// takes Android's answer, and MY_PACKAGE_REPLACED opens the app again if it was in front when the install began.
public class Installed extends BroadcastReceiver {
    static final String INSTALL = "app.djsugar.INSTALL";
    static final String STATUS = "app.djsugar.INSTALL_STATUS";

    @Override
    public void onReceive(Context c, Intent intent) {
        String action = intent.getAction();
        File mark = new File(c.getNoBackupFilesDir(), "relaunch");
        String dir = intent.getStringExtra("dir");
        if (Pair.CODE.equals(action)) {
            Pair.code(c, intent);
        } else if (Pair.REVIVE.equals(action) && dir != null) {
            Pair.write(dir, "wireless.said", Pair.wireless(c) ? "on" : "refused");
            Pair.discover(c, dir);
        } else if (Pair.HOTSPOT.equals(action) && dir != null) {
            Pair.discover(c, dir);
            Pair.hotspot(c, dir);
        } else if ("app.djsugar.HOTSPOT_OFF".equals(action)) {
            Pair.hotspotOff();
        } else if (Intent.ACTION_MY_PACKAGE_REPLACED.equals(action)) {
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
                        // Shown on the card instead.
                    }
                }
                status = -103;
            }
            Update.said(apk, status);
        }
    }
}
