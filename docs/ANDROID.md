# Android app

The Android app is the web client (`web/`) packaged with [Capacitor](https://capacitorjs.com),
with a phone layout (tabs at the bottom), media controls in the notification and on the lock
screen, background playback, and the Android back button. It connects to a Jammie server: on
first start you enter its address (e.g. `jammie.example.com`; Settings → Server changes it).
It signs in with a device token, so it works with any server reachable from the phone.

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

`pnpm android:sync` copies the web build into the Android project; `npx cap open android`
opens it in Android Studio.
