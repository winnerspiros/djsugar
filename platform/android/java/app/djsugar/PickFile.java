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
import java.nio.charset.StandardCharsets;

/// The phone's file chooser. To open: the file picked (of the kind `type` names) is copied into the folder `dir`,
/// as the app cannot read where the chooser found it. To save: the file `save` is written where the DJ picks, under
/// the name `name`. Either way the path, or "saved", is written to the file the app waits for: empty when none.
public class PickFile extends Activity {
    private static final int ASK = 1;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        if (saved != null) {
            return;
        }
        String save = getIntent().getStringExtra("save");
        String type = getIntent().getStringExtra("type");
        Intent ask = new Intent(save != null ? Intent.ACTION_CREATE_DOCUMENT : Intent.ACTION_OPEN_DOCUMENT);
        ask.addCategory(Intent.CATEGORY_OPENABLE);
        ask.setType(type != null ? type : "audio/*");
        if (save != null) {
            ask.putExtra(Intent.EXTRA_TITLE, getIntent().getStringExtra("name"));
        }
        try {
            startActivityForResult(ask, ASK);
        } catch (Exception e) {
            answer("");
        }
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        String path = "";
        Uri uri = data != null ? data.getData() : null;
        String save = getIntent().getStringExtra("save");
        if (result == RESULT_OK && uri != null && save != null) {
            try (InputStream in = new java.io.FileInputStream(save);
                 OutputStream out = getContentResolver().openOutputStream(uri)) {
                byte[] buffer = new byte[1 << 16];
                for (int n; out != null && (n = in.read(buffer)) > 0; ) {
                    out.write(buffer, 0, n);
                }
                path = "saved";
            } catch (Exception e) {
                path = "";
            }
        } else if (result == RESULT_OK && uri != null) {
            File file = new File(getIntent().getStringExtra("dir"), name(uri));
            try (InputStream in = getContentResolver().openInputStream(uri);
                 OutputStream out = new FileOutputStream(file)) {
                byte[] buffer = new byte[1 << 16];
                for (int n; in != null && (n = in.read(buffer)) > 0; ) {
                    out.write(buffer, 0, n);
                }
                path = file.getPath();
            } catch (Exception e) {
                file.delete();
            }
        }
        answer(path);
    }

    /// The file's own name as the chooser shows it, kept safe for a file name.
    private String name(Uri uri) {
        String name = null;
        try (Cursor c = getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                name = c.getString(0);
            }
        } catch (Exception e) {
            name = null;
        }
        if (name == null || name.isEmpty()) {
            name = "file";
        }
        return name.replaceAll("[\\\\/:*?\"<>|]", "_");
    }

    private void answer(String path) {
        String out = getIntent().getStringExtra("out");
        File part = new File(out + ".part");
        try (OutputStream o = new FileOutputStream(part)) {
            o.write(path.getBytes(StandardCharsets.UTF_8));
        } catch (Exception e) {
            part.delete();
        }
        part.renameTo(new File(out));
        finish();
    }
}
