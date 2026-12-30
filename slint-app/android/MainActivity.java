package com.ferritenotes.slint;

import android.app.NativeActivity;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.Handler;
import android.provider.MediaStore;
import android.view.SurfaceHolder;
import java.io.IOException;
import java.io.OutputStream;

/** Everything else is Rust. src/system_android.rs calls these methods. */
public class MainActivity extends NativeActivity {
    private static boolean started;

    // Both are only used on the main thread.
    private boolean shown;
    private Runnable whenShown;

    @Override
    protected void onCreate(Bundle state) {
        if (started) {
            // Android sometimes makes a second window, after an update for example, but Slint can
            // start only once in a process, so that window would stay black. Start afresh: the
            // first one has saved its note, as Android paused it before this.
            startActivity(Intent.makeRestartActivityTask(getComponentName()));
            Runtime.getRuntime().exit(0);
        }
        started = true;
        super.onCreate(state);
        // Draw behind the system bars on every version, as Android 15 does by itself.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            getWindow().setDecorFitsSystemWindows(false);
        }
    }

    /**
     * Android removes its start screen as soon as the window says it is drawn. NativeActivity says
     * so before Rust has drawn anything, which left the screen black for a moment.
     */
    @Override
    public void surfaceRedrawNeededAsync(SurfaceHolder holder, Runnable drawn) {
        if (shown) {
            super.surfaceRedrawNeededAsync(holder, drawn);
            return;
        }
        whenShown = drawn;
        surfaceRedrawNeeded(holder);
        // Never keep the start screen for good.
        new Handler(getMainLooper()).postDelayed(this::show, 3000);
    }

    /** Rust has drawn the first picture. */
    public void firstPicture() {
        runOnUiThread(this::show);
    }

    private void show() {
        shown = true;
        if (whenShown != null) {
            whenShown.run();
            whenShown = null;
        }
    }

    /** Saves a file in Downloads, and returns what went wrong, or null. */
    public String save(String name, String mime, byte[] bytes, boolean share) {
        ContentResolver files = getContentResolver();
        ContentValues about = new ContentValues();
        about.put(MediaStore.MediaColumns.DISPLAY_NAME, name);
        about.put(MediaStore.MediaColumns.MIME_TYPE, mime);
        about.put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS);
        about.put(MediaStore.MediaColumns.IS_PENDING, 1);
        Uri file = null;
        try {
            file = files.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, about);
            if (file == null) {
                return "Downloads can't be used";
            }
            try (OutputStream out = files.openOutputStream(file)) {
                if (out == null) {
                    throw new IOException("no access");
                }
                out.write(bytes);
            }
            ContentValues done = new ContentValues();
            done.put(MediaStore.MediaColumns.IS_PENDING, 0);
            files.update(file, done, null, null);
            if (share) {
                Intent send = new Intent(Intent.ACTION_SEND)
                        .setType(mime)
                        .putExtra(Intent.EXTRA_STREAM, file)
                        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                startActivity(Intent.createChooser(send, name));
            }
            return null;
        } catch (IOException | RuntimeException e) {
            if (file != null) {
                try {
                    files.delete(file, null, null);
                } catch (RuntimeException ignored) {
                    // The first problem is the one to report.
                }
            }
            return String.valueOf(e.getMessage());
        }
    }

    public void openLink(String url) {
        startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
    }
}
