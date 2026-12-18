package app.jammie.android;

import android.content.Context;
import android.net.ConnectivityManager;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.CapacitorPlugin;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.ByteBuffer;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.WebSocket;
import okhttp3.WebSocketListener;
import okio.ByteString;
import org.json.JSONObject;

/**
 * Connection sharing: lends this phone's connection to the server's YouTube downloads (see
 * crates/jammie-server/src/relay.rs for the protocol). Only to YouTube's and Google's hosts on
 * port 443, and only on unmetered networks (Wi-Fi), so it never uses mobile data.
 */
@CapacitorPlugin(name = "Relay")
public class RelayPlugin extends Plugin {
    private static final String[] ALLOWED = {
        "youtube.com", "youtu.be", "youtube-nocookie.com", "googlevideo.com", "ytimg.com",
        "ggpht.com", "google.com", "googleapis.com", "googleusercontent.com", "gstatic.com",
    };

    private final OkHttpClient client = new OkHttpClient.Builder()
        .pingInterval(25, TimeUnit.SECONDS)
        .readTimeout(0, TimeUnit.MILLISECONDS)
        .build();
    private final ExecutorService pool = Executors.newCachedThreadPool();
    private final Map<Integer, Socket> sockets = new ConcurrentHashMap<>();
    private volatile String url;
    private volatile WebSocket ws;
    private volatile int generation;

    @PluginMethod
    public void start(PluginCall call) {
        String server = call.getString("url");
        String token = call.getString("token");
        if (server == null || token == null) {
            call.reject("url and token are required");
            return;
        }
        String next = server + (server.contains("?") ? "&" : "?") + "token=" + token;
        if (!next.equals(url) || ws == null) {
            url = next;
            connect(++generation);
        }
        call.resolve();
    }

    @PluginMethod
    public void stop(PluginCall call) {
        url = null;
        generation++;
        disconnect();
        call.resolve();
    }

    private void disconnect() {
        WebSocket w = ws;
        ws = null;
        if (w != null) w.close(1000, null);
        for (Socket s : sockets.values()) closeQuietly(s);
        sockets.clear();
    }

    private void connect(int gen) {
        disconnect();
        String u = url;
        if (u == null) return;
        ws = client.newWebSocket(new Request.Builder().url(u).build(), new Listener(gen));
    }

    private void retry(int gen) {
        pool.execute(() -> {
            try {
                Thread.sleep(10_000);
            } catch (InterruptedException ignored) {
            }
            if (gen == generation && url != null) connect(gen);
        });
    }

    private boolean metered() {
        ConnectivityManager cm = (ConnectivityManager) getContext().getSystemService(Context.CONNECTIVITY_SERVICE);
        return cm == null || cm.isActiveNetworkMetered();
    }

    private static boolean allowed(String host, int port) {
        if (port != 443 || host == null) return false;
        String h = host.toLowerCase().replaceAll("\\.$", "");
        for (String d : ALLOWED) if (h.equals(d) || h.endsWith("." + d)) return true;
        return false;
    }

    private static void closeQuietly(Socket s) {
        try {
            s.close();
        } catch (Exception ignored) {
        }
    }

    private void send(WebSocket w, String type, int id, String error) {
        try {
            JSONObject o = new JSONObject().put("t", type).put("id", id);
            if (error != null) o.put("error", error);
            w.send(o.toString());
        } catch (Exception ignored) {
        }
    }

    private void open(WebSocket w, int id, String host, int port) {
        if (!allowed(host, port)) {
            send(w, "failed", id, "not allowed");
            return;
        }
        if (metered()) {
            send(w, "failed", id, "on mobile data");
            return;
        }
        Socket s = new Socket();
        try {
            s.connect(new InetSocketAddress(host, port), 15_000);
        } catch (Exception e) {
            closeQuietly(s);
            send(w, "failed", id, String.valueOf(e.getMessage()));
            return;
        }
        sockets.put(id, s);
        send(w, "opened", id, null);
        byte[] buf = new byte[32 * 1024];
        try {
            InputStream in = s.getInputStream();
            int n;
            while ((n = in.read(buf)) > 0) {
                // Keep OkHttp's send queue small (it closes the socket past 16 MB).
                while (w.queueSize() > 2 * 1024 * 1024 && w == ws) Thread.sleep(20);
                if (w != ws) break;
                ByteBuffer frame = ByteBuffer.allocate(4 + n);
                frame.putInt(id).put(buf, 0, n).flip();
                w.send(ByteString.of(frame));
            }
        } catch (Exception ignored) {
        }
        if (sockets.remove(id) != null) send(w, "close", id, null);
        closeQuietly(s);
    }

    private class Listener extends WebSocketListener {
        private final int gen;

        Listener(int gen) {
            this.gen = gen;
        }

        @Override
        public void onMessage(WebSocket w, String text) {
            try {
                JSONObject o = new JSONObject(text);
                int id = o.getInt("id");
                String t = o.getString("t");
                if (t.equals("open")) {
                    String host = o.getString("host");
                    int port = o.getInt("port");
                    pool.execute(() -> open(w, id, host, port));
                } else if (t.equals("close")) {
                    Socket s = sockets.remove(id);
                    if (s != null) closeQuietly(s);
                }
            } catch (Exception ignored) {
            }
        }

        @Override
        public void onMessage(WebSocket w, ByteString bytes) {
            if (bytes.size() < 4) return;
            int id = ByteBuffer.wrap(bytes.substring(0, 4).toByteArray()).getInt();
            Socket s = sockets.get(id);
            if (s == null) return;
            try {
                OutputStream out = s.getOutputStream();
                out.write(bytes.substring(4).toByteArray());
                out.flush();
            } catch (Exception e) {
                sockets.remove(id);
                closeQuietly(s);
                send(w, "close", id, null);
            }
        }

        @Override
        public void onClosed(WebSocket w, int code, String reason) {
            if (w == ws) retry(gen);
        }

        @Override
        public void onFailure(WebSocket w, Throwable t, Response response) {
            if (w == ws) retry(gen);
        }
    }
}
