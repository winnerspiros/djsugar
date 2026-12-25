package app.djsugar;

import android.app.Activity;
import android.app.ActivityManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.IntentSender;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.os.Build;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;
import android.provider.Settings;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;

/// Puts a new build in, or opens the app again, from a process of its own (":up") so the app's can end first.
/// "apk": the downloaded APK goes in through the app's own install session: silently where Android allows a
/// self-update, else the system asks the DJ to confirm.
/// "restart": the app's own process is ended and the app opened anew.
public class Update extends Activity {
    private static final String DONE = "app.djsugar.UPDATE_DONE";

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        if (saved != null) {
            return;
        }
        String copy = getIntent().getStringExtra("copy");
        if (copy != null) {
            android.content.ClipboardManager clip = getSystemService(android.content.ClipboardManager.class);
            clip.setPrimaryClip(android.content.ClipData.newPlainText("DJ Sugar install helper", copy));
            android.widget.Toast.makeText(this, "The helper's adb command is copied", android.widget.Toast.LENGTH_LONG).show();
        }
        String pair = getIntent().getStringExtra("pair");
        if (pair != null) {
            Pair.setup(this, pair);
            finish();
            return;
        }
        String apk = getIntent().getStringExtra("apk");
        if (apk != null) {
            install(apk);
        } else if ("1".equals(getIntent().getStringExtra("restart"))) {
            new Handler(Looper.getMainLooper()).postDelayed(this::restart, 700);
        } else {
            finish();
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        int status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            Intent confirm = intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent.class);
            if (confirm != null) {
                startActivity(confirm);
                return;
            }
        }
        said(getIntent().getStringExtra("apk"), status);
        finish();
    }

    private void install(String path) {
        if (!getPackageManager().canRequestPackageInstalls()) {
            // Once allowed in the system's settings, the DJ taps Install again.
            Intent allow = new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + getPackageName()));
            try {
                startActivity(allow);
            } catch (Exception e) {
                // No such settings page: nothing more to do here.
            }
            said(path, -100);
            finish();
            return;
        }
        Intent back = new Intent(this, Update.class).setAction(DONE);
        int code = commit(this, path, pending -> PendingIntent.getActivity(this, pending, back, PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT).getIntentSender());
        if (code != 0) {
            said(path, code);
            finish();
        }
    }

    interface Back {
        IntentSender to(int session);
    }

    /// Checks the APK, writes it into a session asking for no confirmation, and commits it: 0, or why not.
    static int commit(Context c, String path, Back back) {
        int bad = check(c, path);
        if (bad != 0) {
            return bad;
        }
        try {
            PackageInstaller pi = c.getPackageManager().getPackageInstaller();
            PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            params.setAppPackageName(c.getPackageName());
            params.setInstallReason(PackageManager.INSTALL_REASON_USER);
            params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
            params.setPackageSource(PackageInstaller.PACKAGE_SOURCE_OTHER);
            if (Build.VERSION.SDK_INT >= 34) {
                // The app owns its updates from then on: no other store updates it without asking.
                params.setRequestUpdateOwnership(true);
            }
            int id = pi.createSession(params);
            try (PackageInstaller.Session session = pi.openSession(id);
                 InputStream in = new FileInputStream(path);
                 OutputStream out = session.openWrite("djsugar.apk", 0, -1)) {
                byte[] buf = new byte[1 << 16];
                for (int n; (n = in.read(buf)) > 0; ) {
                    out.write(buf, 0, n);
                }
                session.fsync(out);
                out.close();
                session.commit(back.to(id));
            }
            return 0;
        } catch (Exception e) {
            android.util.Log.w("djsugar", "update: the install session failed: " + e);
            return PackageInstaller.STATUS_FAILURE;
        }
    }

    /// The APK must be this app, signed by its key, and newer: -101 another signer, -102 not newer, -104 unreadable.
    static int check(Context c, String path) {
        PackageManager pm = c.getPackageManager();
        try {
            PackageInfo apk = pm.getPackageArchiveInfo(path, PackageManager.GET_SIGNING_CERTIFICATES);
            PackageInfo me = pm.getPackageInfo(c.getPackageName(), PackageManager.GET_SIGNING_CERTIFICATES);
            if (apk == null || apk.signingInfo == null || !c.getPackageName().equals(apk.packageName)) {
                return -104;
            }
            boolean same = false;
            for (Signature a : apk.signingInfo.getApkContentsSigners()) {
                for (Signature b : me.signingInfo.getSigningCertificateHistory()) {
                    same |= a.equals(b);
                }
            }
            if (!same) {
                return -101;
            }
            return apk.getLongVersionCode() > me.getLongVersionCode() ? 0 : -102;
        } catch (Exception e) {
            return -104;
        }
    }

    /// The installer's status beside the APK, for the app's About page to show (a cancel or a refusal, with Retry).
    static void said(String apk, int status) {
        if (apk == null || status == PackageInstaller.STATUS_SUCCESS) {
            return;
        }
        try (FileOutputStream out = new FileOutputStream(new File(new File(apk).getParentFile(), "install.result"))) {
            out.write(Integer.toString(status).getBytes("UTF-8"));
        } catch (Exception e) {
            // The About page then shows Install again, as before.
        }
    }

    private void restart() {
        ActivityManager am = getSystemService(ActivityManager.class);
        if (am != null && am.getRunningAppProcesses() != null) {
            for (ActivityManager.RunningAppProcessInfo p : am.getRunningAppProcesses()) {
                if (p.processName.equals(getPackageName())) {
                    Process.killProcess(p.pid);
                }
            }
        }
        Intent open = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (open != null) {
            open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
            startActivity(open);
        }
        finish();
    }
}
