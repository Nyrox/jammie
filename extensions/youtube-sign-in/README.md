# Jammie browser extension

Keeps a Jammie server's YouTube cookies current: whenever this browser's YouTube or Google cookies
change (and every six hours), it sends them to the server, which uses them for yt-dlp. YouTube asks
servers in datacenters to sign in, and pasted cookies go stale within days; this keeps them fresh.

The cookies give access to the Google account they belong to. Use a browser profile signed in to a
spare Google account, not your main one.

## Install (Chrome, Edge, Brave)

1. Open `chrome://extensions` and turn on Developer mode.
2. Load unpacked → pick this `extensions/youtube-sign-in` folder.
3. In the options page that opens from the extension's icon, enter the server address and press
   Connect, then press Link in the Jammie tab that opens (Settings → Library).

The extension shows up under Settings → Devices as "Browser extension"; revoking it there unlinks it.
