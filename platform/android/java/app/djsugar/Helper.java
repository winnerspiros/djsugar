package app.djsugar;

import android.net.LocalServerSocket;
import android.net.LocalSocket;
import java.io.BufferedReader;
import java.io.DataInputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/// The install helper, run as the adb shell user by app_process (see the card's command). It listens on an
/// abstract socket, serves only DJ Sugar's own uid with the token it was started with, and does only installs
/// of DJ Sugar and a few adb chores; it lives until the phone restarts.
public final class Helper {
    static final String PKG = "app.djsugar";
    static final int VERSION = 1;
    static String token;
    static int uid = -1;

    public static void main(String[] args) throws Exception {
        token = args.length > 0 ? args[0] : "";
        Matcher m = Pattern.compile("uid:(\\d+)").matcher(run("pm list packages -U " + PKG));
        if (token.length() < 16 || !m.find()) {
            System.err.println("djsugar helper: no token, or DJ Sugar is not installed");
            System.exit(1);
        }
        uid = Integer.parseInt(m.group(1));
        LocalServerSocket server;
        try {
            server = new LocalServerSocket("djsugar_helper");
        } catch (Exception e) {
            System.err.println("djsugar helper: already running");
            return;
        }
        while (true) {
            LocalSocket s = server.accept();
            new Thread(() -> serve(s)).start();
        }
    }

    static void serve(LocalSocket s) {
        try (LocalSocket c = s; OutputStream out = c.getOutputStream()) {
            if (c.getPeerCredentials().getUid() != uid) {
                return;
            }
            DataInputStream in = new DataInputStream(c.getInputStream());
            String[] w = line(in).split(" ");
            String said;
            if (w.length < 2 || !w[0].equals(token)) {
                said = "err token";
            } else if (w[1].equals("status")) {
                said = "ok " + VERSION + " uid=" + android.os.Process.myUid();
            } else if (w[1].equals("install") && w.length == 4) {
                said = install(in, Long.parseLong(w[2]), Long.parseLong(w[3]));
            } else if (w[1].equals("grant")) {
                said = "ok " + run("pm grant " + PKG + " android.permission.WRITE_SECURE_SETTINGS").trim();
            } else if (w[1].equals("tcp")) {
                said = "ok " + run("setprop service.adb.tcp.port 5555; setprop ctl.restart adbd; getprop service.adb.tcp.port").trim();
            } else {
                said = "err unknown";
            }
            out.write((said.replace('\n', ' ') + "\n").getBytes(StandardCharsets.UTF_8));
        } catch (Exception e) {
            System.err.println("djsugar helper: " + e);
        }
    }

    /// The APK is taken whole, then put in by a pm session that insists on DJ Sugar's package; Android itself
    /// refuses another signer, and a versionCode not above the installed one is refused here.
    static String install(DataInputStream in, long size, long code) throws Exception {
        Matcher have = Pattern.compile("versionCode=(\\d+)").matcher(run("dumpsys package " + PKG));
        if (have.find() && code <= Long.parseLong(have.group(1))) {
            return "err not newer";
        }
        File f = new File("/data/local/tmp/djsugar-update.apk");
        try (FileOutputStream o = new FileOutputStream(f)) {
            byte[] buf = new byte[1 << 16];
            for (long left = size; left > 0; ) {
                int n = in.read(buf, 0, (int) Math.min(buf.length, left));
                if (n < 0) {
                    return "err short";
                }
                o.write(buf, 0, n);
                left -= n;
            }
        }
        try {
            String made = run("pm install-create -r -i " + PKG + " --pkg " + PKG + " -S " + size);
            Matcher id = Pattern.compile("\\[(\\d+)\\]").matcher(made);
            if (!id.find()) {
                return "err " + made;
            }
            String sid = id.group(1);
            String wrote = run("pm install-write -S " + size + " " + sid + " base.apk " + f.getPath());
            if (!wrote.contains("Success")) {
                run("pm install-abandon " + sid);
                return "err " + wrote;
            }
            String done = run("pm install-commit " + sid);
            return done.contains("Success") ? "ok installed" : "err " + done;
        } finally {
            f.delete();
        }
    }

    static String line(DataInputStream in) throws Exception {
        StringBuilder b = new StringBuilder();
        for (int c; (c = in.read()) != -1 && c != '\n' && b.length() < 256; ) {
            b.append((char) c);
        }
        return b.toString();
    }

    static String run(String cmd) {
        try {
            java.lang.Process p = new ProcessBuilder("sh", "-c", cmd).redirectErrorStream(true).start();
            StringBuilder b = new StringBuilder();
            try (BufferedReader r = new BufferedReader(new InputStreamReader(p.getInputStream()))) {
                for (String l; (l = r.readLine()) != null; ) {
                    b.append(l).append('\n');
                }
            }
            p.waitFor();
            return b.toString();
        } catch (Exception e) {
            return e.toString();
        }
    }
}
