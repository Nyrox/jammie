// Build the Jammie server for Android (arm64) and put it in the app as libjammie.so, for
// "Run Jammie on this phone". Optional: without the Android NDK the app builds without it.
//
// Needs: the Android NDK (Android Studio → SDK Manager → SDK Tools → NDK, or
// `sdkmanager "ndk;27.2.12479018"`), found via ANDROID_NDK_HOME, ANDROID_NDK_ROOT, or the
// newest one in <Android SDK>/ndk (ANDROID_HOME, ANDROID_SDK_ROOT, or android/local.properties).
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const web = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const root = resolve(web, "..");
const TARGET = "aarch64-linux-android";
const API = 26; // = minSdkVersion
const win = process.platform === "win32";

function sdkDir() {
  if (process.env.ANDROID_HOME) return process.env.ANDROID_HOME;
  if (process.env.ANDROID_SDK_ROOT) return process.env.ANDROID_SDK_ROOT;
  const props = join(web, "android", "local.properties");
  if (existsSync(props)) {
    const m = /^sdk\.dir=(.*)$/m.exec(readFileSync(props, "utf8"));
    if (m) return m[1].trim().replace(/\\:/g, ":").replace(/\\\\/g, "\\");
  }
  return null;
}

function ndkDir() {
  for (const v of [process.env.ANDROID_NDK_HOME, process.env.ANDROID_NDK_ROOT]) if (v && existsSync(v)) return v;
  const sdk = sdkDir();
  const dir = sdk && join(sdk, "ndk");
  if (!dir || !existsSync(dir)) return null;
  const versions = readdirSync(dir).sort((a, b) => b.localeCompare(a, undefined, { numeric: true }));
  return versions.length ? join(dir, versions[0]) : null;
}

const ndk = ndkDir();
if (!ndk) {
  console.log("android-server: no Android NDK found: building the app without the on-phone server.");
  console.log("  Install the NDK (Android Studio → SDK Manager → SDK Tools → NDK) to include it.");
  process.exit(0);
}
const host = win ? "windows-x86_64" : process.platform === "darwin" ? "darwin-x86_64" : "linux-x86_64";
const bin = join(ndk, "toolchains", "llvm", "prebuilt", host, "bin");
const clang = join(bin, `${TARGET}${API}-clang${win ? ".cmd" : ""}`);
const ar = join(bin, `llvm-ar${win ? ".exe" : ""}`);
if (!existsSync(clang)) {
  console.error(`android-server: ${clang} not found (NDK at ${ndk})`);
  process.exit(1);
}

const run = (cmd, args, env) => execFileSync(cmd, args, { cwd: root, stdio: "inherit", env: { ...process.env, ...env } });

// The Rust standard library for Android (a no-op once installed).
run("rustup", ["target", "add", TARGET]);
const key = TARGET.replace(/-/g, "_");
run("cargo", ["build", "--release", "-p", "jammie-server", "--target", TARGET], {
  [`CC_${key}`]: clang,
  [`AR_${key}`]: ar,
  [`CARGO_TARGET_${key.toUpperCase()}_LINKER`]: clang,
});

const out = join(web, "android", "app", "src", "main", "jniLibs", "arm64-v8a");
mkdirSync(out, { recursive: true });
copyFileSync(join(root, "target", TARGET, "release", "jammie"), join(out, "libjammie.so"));
console.log(`android-server: ${join(out, "libjammie.so")}`);
