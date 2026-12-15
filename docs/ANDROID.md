# Android app

The Android app is the web client (`web/`) packaged with [Capacitor](https://capacitorjs.com),
with a phone layout (tabs at the bottom), media controls in the notification and on the lock
screen, background playback, and the Android back button. It works two ways, chosen on first
start (and later under Settings → Server):

- **On my computer**: the app talks to a Jammie server on your network (or over Tailscale).
  The server must listen on the network: set `JAMMIE_LISTEN=0.0.0.0:8484` (the desktop
  launcher reads it from `jammie.env`). Settings → Devices on the computer shows the address
  to enter.
- **On this phone** (optional): the app runs the Jammie server itself, on a data folder that
  Syncthing keeps in sync with the computer's, streaming from the same S3 bucket. Like the
  desktop launcher it writes `jammie-in-use.txt` into the folder and warns if another device is
  using the database: run Jammie on one device at a time. Features that need yt-dlp or ffmpeg
  (YouTube/SoundCloud downloads, transcoding, loudness analysis) aren't available on the phone.

## Build

Needs Node + pnpm (as for `web/`), a JDK 17 or 21 (`JAVA_HOME` or `java` on the `PATH`) and
the Android SDK with API 34 (`ANDROID_HOME`, or `sdk.dir` in `web/android/local.properties`;
Android Studio sets both up). Gradle is fetched by the wrapper.

```sh
cd web
pnpm install
pnpm android:apk        # → android/app/build/outputs/apk/debug/app-debug.apk
pnpm android:install    # build and install on a connected phone (USB debugging on)
```

`pnpm android:apk` also builds the server for the phone (`scripts/android-server.mjs`) when the
Android NDK is installed (Android Studio → SDK Manager → SDK Tools → NDK; found via
`ANDROID_NDK_HOME` or `<sdk>/ndk/*`) together with Rust (it adds the `aarch64-linux-android`
target). Without the NDK the app is built without "On this phone".

Other commands: `pnpm android:sync` (copy the web build into the Android project) and
`npx cap open android` (open it in Android Studio).
