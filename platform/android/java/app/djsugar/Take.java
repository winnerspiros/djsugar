package app.djsugar;

import android.app.Activity;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;

/// A file of the app's own formats opened or shared from another app: copied into the app's inbox folder, where
/// the app checks it and puts it in its own folder, then the app is brought to the front.
public class Take extends Activity {
    private static final long MOST = 512L << 20;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        Intent asked = getIntent();
        Uri uri = asked == null ? null : asked.getData();
        if (uri == null && asked != null && Intent.ACTION_SEND.equals(asked.getAction())) {
            uri = asked.getParcelableExtra(Intent.EXTRA_STREAM);
        }
        File dir = getFilesDir();
        if (uri != null && dir != null) {
            File inbox = new File(dir, "inbox");
            inbox.mkdirs();
            File part = new File(inbox, ".taking");
            try (InputStream in = getContentResolver().openInputStream(uri);
                 OutputStream out = new FileOutputStream(part)) {
                byte[] buffer = new byte[1 << 16];
                long total = 0;
                for (int n; in != null && (n = in.read(buffer)) > 0; ) {
                    total += n;
                    if (total > MOST) throw new java.io.IOException("too big");
                    out.write(buffer, 0, n);
                }
                out.close();
                part.renameTo(new File(inbox, name(uri)));
            } catch (Exception e) {
                part.delete();
            }
        }
        Intent front = new Intent(this, Stage.class);
        front.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT);
        startActivity(front);
        finish();
    }

    /// The file's own name, kept to plain letters so it cannot reach out of the inbox.
    private String name(Uri uri) {
        String name = null;
        try (Cursor c = getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                name = c.getString(0);
            }
        } catch (Exception e) {
            name = null;
        }
        if (name == null) name = uri.getLastPathSegment();
        if (name == null) name = "file";
        name = name.replaceAll("[^A-Za-z0-9._-]", "-");
        return name.startsWith(".") ? "file" + name : name;
    }
}
