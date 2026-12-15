// Run the Android project's Gradle wrapper (gradlew / gradlew.bat) with the given tasks.
import { execFileSync } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const android = join(resolve(dirname(fileURLToPath(import.meta.url)), ".."), "android");
const win = process.platform === "win32";
const wrapper = join(android, win ? "gradlew.bat" : "gradlew");
execFileSync(win ? `"${wrapper}"` : wrapper, process.argv.slice(2), { cwd: android, stdio: "inherit", shell: win });
