package dev.rimelight.space;

import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.net.Uri;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.Optional;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.LinkedBlockingQueue;

/**
 * The NativeActivity of the app. It picks images for the Rust side, and keeps the newest intent. android-activity does not forward a new intent to Rust, and a
 * singleTask activity gets the sign-in return (rimelight-space://auth) as a new intent. Keeping that intent as the
 * activity's intent lets the Rust side read it with getIntent() (rimelight_platform, PROJECT.md section 15.11).
 */
public class RimelightActivity extends NativeActivity {
    private static final int PICK_IMAGE = 1;

    /** The answer of the picker. It is static, because Android may make the activity again while the picker is open. */
    private static final BlockingQueue<Optional<Uri>> PICKED = new LinkedBlockingQueue<>();

    /**
     * Asks for an image and returns its first bytes, at most this many. Null when the person cancels. The Rust side calls it
     * on a worker thread, which waits here for the answer.
     */
    public byte[] pickImage(int most) throws IOException, InterruptedException {
        PICKED.clear();
        runOnUiThread(() -> {
            Intent intent = new Intent(Intent.ACTION_GET_CONTENT);
            intent.addCategory(Intent.CATEGORY_OPENABLE);
            intent.setType("image/*");
            try {
                startActivityForResult(intent, PICK_IMAGE);
            } catch (ActivityNotFoundException e) {
                PICKED.add(Optional.empty());
            }
        });
        Uri uri = PICKED.take().orElse(null);
        if (uri == null) {
            return null;
        }
        try (InputStream in = getContentResolver().openInputStream(uri)) {
            if (in == null) {
                throw new IOException("the image is gone");
            }
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] part = new byte[64 * 1024];
            int read;
            while (out.size() < most && (read = in.read(part, 0, Math.min(part.length, most - out.size()))) > 0) {
                out.write(part, 0, read);
            }
            return out.toByteArray();
        }
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == PICK_IMAGE) {
            PICKED.add(Optional.ofNullable(result == RESULT_OK && data != null ? data.getData() : null));
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
    }
}
