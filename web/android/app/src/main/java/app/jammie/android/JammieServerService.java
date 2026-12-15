package app.jammie.android;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import android.util.Log;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.HashMap;
import java.util.Map;

/**
 * Runs the Jammie server (bundled as libjammie.so) on the Syncthing-synced data folder while the
 * app wants it, as a foreground service. Like the desktop launcher it writes the folder's
 * in-use marker (jammie-in-use.txt) so the computer knows the phone is using the database.
 */
public class JammieServerService extends Service {
    private static final String TAG = "JammieServer";
    private static final String CHANNEL = "jammie-server";
    private static final int PORT = 8484;
    private static volatile Process process;
    private File dataDir;

    static File binary(Context c) {
        return new File(c.getApplicationInfo().nativeLibraryDir, "libjammie.so");
    }

    static boolean isRunning() {
        Process p = process;
        return p != null && p.isAlive();
    }

    static String host() {
        return (Build.MANUFACTURER + " " + Build.MODEL).trim();
    }

    /** The device named in the in-use marker, if it isn't this phone. */
    static String otherDevice(File dataDir) {
        File marker = new File(dataDir, "jammie-in-use.txt");
        if (!marker.exists()) return null;
        try {
            String first = new String(Files.readAllBytes(marker.toPath()), StandardCharsets.UTF_8).split("\\r?\\n")[0].trim();
            return first.isEmpty() || first.equalsIgnoreCase(host()) ? null : first;
        } catch (IOException e) {
            return null;
        }
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        startForegroundNotification();
        if (intent == null || isRunning()) return START_NOT_STICKY;
        dataDir = new File(intent.getStringExtra("dataDir"));
        @SuppressWarnings("unchecked")
        Map<String, String> env = (Map<String, String>) intent.getSerializableExtra("env");
        try {
            launch(env == null ? new HashMap<>() : env);
        } catch (IOException e) {
            Log.e(TAG, "couldn't start the server", e);
            stopSelf();
        }
        return START_NOT_STICKY;
    }

    private void launch(Map<String, String> extra) throws IOException {
        if (!dataDir.isDirectory() && !dataDir.mkdirs()) throw new IOException("no data folder " + dataDir);
        File cache = new File(getCacheDir(), "jammie");
        cache.mkdirs();
        ProcessBuilder pb = new ProcessBuilder(binary(this).getAbsolutePath());
        Map<String, String> env = pb.environment();
        env.put("JAMMIE_LISTEN", "127.0.0.1:" + PORT);
        env.put("JAMMIE_PUBLIC_URL", "http://localhost:" + PORT);
        env.put("JAMMIE_DATA_DIR", dataDir.getAbsolutePath());
        env.put("JAMMIE_CACHE_DIR", cache.getAbsolutePath());
        env.put("HOME", getFilesDir().getAbsolutePath());
        env.put("TMPDIR", getCacheDir().getAbsolutePath());
        env.put("RUST_LOG", "info");
        env.putAll(extra);
        pb.redirectErrorStream(true);
        pb.redirectOutput(ProcessBuilder.Redirect.appendTo(new File(cache, "jammie.log")));
        writeMarker();
        process = pb.start();
        Log.i(TAG, "server started on port " + PORT);
        // Stop the service (and clear the marker) if the server exits by itself.
        new Thread(() -> {
            try {
                int code = process.waitFor();
                Log.i(TAG, "server exited with " + code);
            } catch (InterruptedException ignored) {
            }
            stopSelf();
        }, "jammie-wait").start();
    }

    private void writeMarker() {
        try (FileOutputStream out = new FileOutputStream(new File(dataDir, "jammie-in-use.txt"))) {
            out.write((host() + "\r\nstarted (unix time) " + (System.currentTimeMillis() / 1000) + "\r\n").getBytes(StandardCharsets.UTF_8));
        } catch (IOException e) {
            Log.w(TAG, "couldn't write the in-use marker", e);
        }
    }

    private void clearMarker() {
        if (dataDir == null) return;
        File marker = new File(dataDir, "jammie-in-use.txt");
        if (marker.exists() && otherDevice(dataDir) == null) marker.delete();
    }

    private void startForegroundNotification() {
        NotificationManager nm = getSystemService(NotificationManager.class);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            nm.createNotificationChannel(new NotificationChannel(CHANNEL, "Jammie server", NotificationManager.IMPORTANCE_LOW));
        }
        Notification.Builder b = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O ? new Notification.Builder(this, CHANNEL) : new Notification.Builder(this);
        Notification n = b.setContentTitle("Jammie is running on this phone")
            .setContentText("Using the synced library")
            .setSmallIcon(R.mipmap.ic_launcher)
            .setOngoing(true)
            .build();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(1, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        } else {
            startForeground(1, n);
        }
    }

    @Override
    public void onDestroy() {
        Process p = process;
        process = null;
        if (p != null) {
            // SIGTERM: the server checkpoints the database and exits cleanly.
            p.destroy();
            try {
                if (!p.waitFor(10, java.util.concurrent.TimeUnit.SECONDS)) p.destroyForcibly();
            } catch (InterruptedException ignored) {
            }
        }
        clearMarker();
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
