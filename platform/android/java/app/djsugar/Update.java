package app.djsugar;

import android.app.Activity;
import android.app.ActivityManager;
import android.app.PendingIntent;
import android.content.Intent;
import android.content.pm.PackageInstaller;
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
/// "apk": the downloaded APK is handed to the system's package installer, which asks the DJ to confirm.
/// "restart": the app's own process is ended and the app opened anew.
public class Update extends Activity {
    private static final String DONE = "app.djsugar.UPDATE_DONE";

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        if (saved != null) {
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
        said(status);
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
            said(-100);
            finish();
            return;
        }
        try {
            PackageInstaller pi = getPackageManager().getPackageInstaller();
            PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            params.setAppPackageName(getPackageName());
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
                Intent back = new Intent(this, Update.class).setAction(DONE);
                PendingIntent pending = PendingIntent.getActivity(this, id, back, PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
                session.commit(pending.getIntentSender());
            }
        } catch (Exception e) {
            said(PackageInstaller.STATUS_FAILURE);
            finish();
        }
    }

    /// The installer's status beside the APK, for the app's About page to show (a cancel or a refusal, with Retry).
    private void said(int status) {
        String apk = getIntent().getStringExtra("apk");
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
