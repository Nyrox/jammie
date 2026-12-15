package app.jammie.android;

import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.Settings;
import androidx.activity.result.ActivityResult;
import com.getcapacitor.JSObject;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.ActivityCallback;
import com.getcapacitor.annotation.CapacitorPlugin;
import java.io.File;
import java.util.HashMap;
import java.util.Iterator;
import java.util.Map;

/** "Run Jammie on this phone": starts and stops {@link JammieServerService}. */
@CapacitorPlugin(name = "JammieServer")
public class JammieServerPlugin extends Plugin {

    private boolean storageGranted() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) return Environment.isExternalStorageManager();
        return getContext().checkSelfPermission(android.Manifest.permission.WRITE_EXTERNAL_STORAGE)
            == android.content.pm.PackageManager.PERMISSION_GRANTED;
    }

    @PluginMethod
    public void info(PluginCall call) {
        JSObject r = new JSObject();
        r.put("available", JammieServerService.binary(getContext()).exists());
        r.put("running", JammieServerService.isRunning());
        r.put("storageGranted", storageGranted());
        call.resolve(r);
    }

    @PluginMethod
    public void requestStorage(PluginCall call) {
        if (storageGranted()) {
            JSObject r = new JSObject();
            r.put("granted", true);
            call.resolve(r);
            return;
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Intent i = new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:" + getContext().getPackageName()));
            startActivityForResult(call, i, "storageResult");
        } else {
            getActivity().requestPermissions(new String[] { android.Manifest.permission.WRITE_EXTERNAL_STORAGE, android.Manifest.permission.READ_EXTERNAL_STORAGE }, 1);
            JSObject r = new JSObject();
            r.put("granted", storageGranted());
            call.resolve(r);
        }
    }

    @ActivityCallback
    private void storageResult(PluginCall call, ActivityResult result) {
        JSObject r = new JSObject();
        r.put("granted", storageGranted());
        call.resolve(r);
    }

    @PluginMethod
    public void start(PluginCall call) {
        String dataDir = call.getString("dataDir");
        if (dataDir == null || dataDir.isEmpty()) {
            call.reject("dataDir is required");
            return;
        }
        if (!JammieServerService.binary(getContext()).exists()) {
            call.reject("This build doesn't include the server");
            return;
        }
        JSObject r = new JSObject();
        if (JammieServerService.isRunning()) {
            r.put("started", true);
            call.resolve(r);
            return;
        }
        // Another device runs Jammie on this database (the desktop launcher's marker).
        String other = JammieServerService.otherDevice(new File(dataDir));
        if (other != null && !call.getBoolean("force", false)) {
            r.put("started", false);
            r.put("inUseBy", other);
            call.resolve(r);
            return;
        }
        HashMap<String, String> env = new HashMap<>();
        JSObject e = call.getObject("env", new JSObject());
        for (Iterator<String> it = e.keys(); it.hasNext();) {
            String k = it.next();
            env.put(k, e.getString(k));
        }
        Intent i = new Intent(getContext(), JammieServerService.class);
        i.putExtra("dataDir", dataDir);
        i.putExtra("env", env);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) getContext().startForegroundService(i);
        else getContext().startService(i);
        r.put("started", true);
        call.resolve(r);
    }

    @PluginMethod
    public void stop(PluginCall call) {
        getContext().stopService(new Intent(getContext(), JammieServerService.class));
        call.resolve();
    }
}
