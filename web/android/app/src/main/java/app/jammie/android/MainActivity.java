package app.jammie.android;

import android.os.Bundle;
import android.webkit.WebView;
import androidx.webkit.WebViewCompat;
import androidx.webkit.WebViewFeature;
import com.getcapacitor.BridgeActivity;
import java.util.Collections;

public class MainActivity extends BridgeActivity {
    /**
     * Pages (and YouTube's embedded player, which pauses itself in a hidden page like YouTube's
     * mobile site) always see a visible page, so YouTube playback goes on with the app in the
     * background. Runs at the start of every frame, the YouTube iframe included.
     */
    private static final String ALWAYS_VISIBLE =
        "(() => {" +
        "  const def = (o, k, v) => { try { Object.defineProperty(o, k, { get: () => v, configurable: true }); } catch (e) {} };" +
        "  def(Document.prototype, 'hidden', false);" +
        "  def(Document.prototype, 'webkitHidden', false);" +
        "  def(Document.prototype, 'visibilityState', 'visible');" +
        "  def(Document.prototype, 'webkitVisibilityState', 'visible');" +
        "  const stop = (e) => e.stopImmediatePropagation();" +
        "  for (const t of ['visibilitychange', 'webkitvisibilitychange']) {" +
        "    window.addEventListener(t, stop, true);" +
        "    document.addEventListener(t, stop, true);" +
        "  }" +
        "})();";

    @Override
    public void onCreate(Bundle savedInstanceState) {
        registerPlugin(RelayPlugin.class);
        super.onCreate(savedInstanceState);
        WebView web = getBridge().getWebView();
        if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            WebViewCompat.addDocumentStartJavaScript(web, ALWAYS_VISIBLE, Collections.singleton("*"));
        }
    }

    @Override
    public void onPause() {
        super.onPause();
        // Keep the page (and the player in it) running while the app is in the background.
        WebView web = getBridge() != null ? getBridge().getWebView() : null;
        if (web != null) {
            web.onResume();
            web.resumeTimers();
        }
    }
}
