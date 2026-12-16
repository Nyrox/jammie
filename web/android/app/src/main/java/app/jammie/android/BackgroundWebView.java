package app.jammie.android;

import android.content.Context;
import android.util.AttributeSet;
import android.view.View;
import com.getcapacitor.CapacitorWebView;

/**
 * Capacitor's WebView, except that it never learns its window went invisible: the browser
 * engine pauses video (YouTube's embedded player) when it does, so with this YouTube keeps
 * playing with the app in the background or the screen off, like audio already does.
 */
public class BackgroundWebView extends CapacitorWebView {
    public BackgroundWebView(Context context, AttributeSet attrs) {
        super(context, attrs);
    }

    @Override
    protected void onWindowVisibilityChanged(int visibility) {
        super.onWindowVisibilityChanged(View.VISIBLE);
    }
}
