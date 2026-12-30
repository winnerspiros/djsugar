package app.djsugar;

import android.app.Activity;
import android.content.Intent;
import android.content.res.AssetFileDescriptor;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.graphics.Point;
import android.net.Uri;
import android.os.Bundle;
import android.os.CancellationSignal;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.provider.DocumentsContract.Root;
import android.provider.DocumentsProvider;
import android.webkit.MimeTypeMap;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;

/// The user's folders (skins, packs, songs, lyrics and the rest) shown in the Files app and every file picker,
/// to look in, add to and take from by hand. Only those folders are shown, never the app's other data.
public class Folders extends DocumentsProvider {
    static final String AUTHORITY = "app.djsugar.folders";
    /// The app's folders of the user's things; the app's own table is kept in step by a test.
    static final String[] SHOWN = {
        "skins", "packs", "mixes", "sets", "effects", "samples", "lights", "screens", "controllers", "recordings",
        "exports", "songs", "lyrics", "mods",
    };
    private static final String TOP = "top";
    private static final String[] ROOT_COLUMNS = {
        Root.COLUMN_ROOT_ID, Root.COLUMN_FLAGS, Root.COLUMN_TITLE, Root.COLUMN_DOCUMENT_ID, Root.COLUMN_ICON,
    };
    private static final String[] COLUMNS = {
        Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE, Document.COLUMN_FLAGS,
        Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED,
    };

    @Override
    public boolean onCreate() {
        return true;
    }

    private File home() {
        return getContext().getFilesDir();
    }

    /// The file a document stands for: the top, or a path under one of the shown folders, never out of them.
    private File file(String id) throws FileNotFoundException {
        if (TOP.equals(id)) return home();
        String first = id.split("/", 2)[0];
        boolean shown = false;
        for (String s : SHOWN) shown |= s.equals(first);
        if (!shown || id.contains("..") || id.startsWith("/")) throw new FileNotFoundException(id);
        return new File(home(), id);
    }

    private String id(File f) {
        String base = home().getAbsolutePath() + "/";
        return f.getAbsolutePath().substring(base.length());
    }

    @Override
    public Cursor queryRoots(String[] projection) {
        MatrixCursor c = new MatrixCursor(projection != null ? projection : ROOT_COLUMNS);
        c.newRow()
            .add(Root.COLUMN_ROOT_ID, "djsugar")
            .add(Root.COLUMN_FLAGS, Root.FLAG_SUPPORTS_CREATE | Root.FLAG_SUPPORTS_IS_CHILD | Root.FLAG_LOCAL_ONLY)
            .add(Root.COLUMN_TITLE, "DJ Sugar")
            .add(Root.COLUMN_DOCUMENT_ID, TOP)
            .add(Root.COLUMN_ICON, getContext().getApplicationInfo().icon);
        return c;
    }

    private void row(MatrixCursor c, String id, File f) {
        boolean dir = f.isDirectory();
        int flags = dir ? Document.FLAG_DIR_SUPPORTS_CREATE : Document.FLAG_SUPPORTS_WRITE;
        if (!TOP.equals(id) && id.contains("/")) flags |= Document.FLAG_SUPPORTS_DELETE | Document.FLAG_SUPPORTS_RENAME;
        c.newRow()
            .add(Document.COLUMN_DOCUMENT_ID, id)
            .add(Document.COLUMN_DISPLAY_NAME, TOP.equals(id) ? "DJ Sugar" : f.getName())
            .add(Document.COLUMN_MIME_TYPE, dir ? Document.MIME_TYPE_DIR : mime(f.getName()))
            .add(Document.COLUMN_FLAGS, flags)
            .add(Document.COLUMN_SIZE, dir ? null : f.length())
            .add(Document.COLUMN_LAST_MODIFIED, f.lastModified());
    }

    private static String mime(String name) {
        int dot = name.lastIndexOf('.');
        String ext = dot < 0 ? "" : name.substring(dot + 1).toLowerCase();
        String m = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext);
        return m != null ? m : "application/octet-stream";
    }

    @Override
    public Cursor queryDocument(String id, String[] projection) throws FileNotFoundException {
        MatrixCursor c = new MatrixCursor(projection != null ? projection : COLUMNS);
        row(c, id, file(id));
        return c;
    }

    @Override
    public Cursor queryChildDocuments(String parent, String[] projection, String order) throws FileNotFoundException {
        MatrixCursor c = new MatrixCursor(projection != null ? projection : COLUMNS);
        if (TOP.equals(parent)) {
            for (String s : SHOWN) {
                File f = new File(home(), s);
                f.mkdirs();
                row(c, s, f);
            }
            return c;
        }
        File[] kids = file(parent).listFiles();
        if (kids != null) {
            for (File f : kids) {
                if (!f.getName().startsWith(".") && !f.getName().endsWith(".part")) row(c, id(f), f);
            }
        }
        return c;
    }

    @Override
    public boolean isChildDocument(String parent, String id) {
        return TOP.equals(parent) || id.startsWith(parent + "/");
    }

    @Override
    public ParcelFileDescriptor openDocument(String id, String mode, CancellationSignal signal)
            throws FileNotFoundException {
        return ParcelFileDescriptor.open(file(id), ParcelFileDescriptor.parseMode(mode));
    }

    @Override
    public AssetFileDescriptor openDocumentThumbnail(String id, Point size, CancellationSignal signal)
            throws FileNotFoundException {
        throw new FileNotFoundException(id);
    }

    @Override
    public String createDocument(String parent, String mimeType, String name) throws FileNotFoundException {
        if (TOP.equals(parent)) throw new FileNotFoundException("only inside a folder");
        File f = new File(file(parent), name.replace('/', '-'));
        for (int n = 2; f.exists(); n++) f = new File(file(parent), n + "-" + name.replace('/', '-'));
        try {
            boolean made = Document.MIME_TYPE_DIR.equals(mimeType) ? f.mkdir() : f.createNewFile();
            if (!made) throw new FileNotFoundException(name);
        } catch (IOException e) {
            throw new FileNotFoundException(e.getMessage());
        }
        return id(f);
    }

    @Override
    public void deleteDocument(String id) throws FileNotFoundException {
        if (!id.contains("/") || !file(id).delete()) throw new FileNotFoundException(id);
    }

    @Override
    public String renameDocument(String id, String name) throws FileNotFoundException {
        File from = file(id), to = new File(from.getParentFile(), name.replace('/', '-'));
        if (!id.contains("/") || to.exists() || !from.renameTo(to)) throw new FileNotFoundException(id);
        return id(to);
    }

    /// Opens one folder in the Files app; the folder's name comes in the "folder" extra.
    public static class Show extends Activity {
        @Override
        protected void onCreate(Bundle saved) {
            super.onCreate(saved);
            String folder = getIntent().getStringExtra("folder");
            Uri uri = DocumentsContract.buildDocumentUri(AUTHORITY, folder == null ? TOP : folder);
            Intent view = new Intent(Intent.ACTION_VIEW).setDataAndType(uri, Document.MIME_TYPE_DIR);
            view.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
            try {
                startActivity(view);
            } catch (Exception e) {
                Intent tree = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).putExtra(DocumentsContract.EXTRA_INITIAL_URI, uri);
                try {
                    startActivity(tree);
                } catch (Exception ignored) {
                    // No files app to show it in: the app says where the folder is instead.
                }
            }
            finish();
        }
    }
}
