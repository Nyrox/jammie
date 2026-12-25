# Jammie: play from YouTube (Firefox, Zen)

Adds a **Play in Jammie** button to YouTube and YouTube Music. Jammie plays the songs in place of
its queue, in the Jammie tab you already have open (the one playing, else the one you used last).
If no Jammie tab is open, it opens one.

- **youtube.com**: the button sits next to Like and Share. On a mix or playlist it reads **Play mix
  in Jammie** and sends every song in the list beside the video, starting at the one playing. The
  list's header gets a **Play N in Jammie** button too. YouTube doesn't let you share personal mixes
  (My Mix and similar) by link, so the songs are read off the page.
- **music.youtube.com**: the button is in the player bar and sends the play queue (the mix or
  playlist you're playing), starting at the current song.
- **Toolbar icon**: the same as the page button. **Right-click** a YouTube page for "Play this song /
  this mix in Jammie", or a video link for "Play song in Jammie".

Jammie looks each video up on YouTube Music, which gives proper song and artist names; a video it
doesn't know keeps the name shown on the page. By default the YouTube tab pauses once Jammie plays,
and the extension switches to the Jammie tab. Both can be turned off in the options.

A mix only lists the songs YouTube has loaded so far, usually 25 to 50.

## Install

Firefox and Zen want signed extensions for permanent installs.

- **To try it**: open `about:debugging#/runtime/this-firefox` → Load Temporary Add-on → pick
  `manifest.json` in this folder. It's removed when the browser restarts.
- **To keep it**: sign it as an unlisted add-on (free, automatic, not published) with
  [web-ext](https://extensionworkshop.com/documentation/develop/web-ext-command-reference/#web-ext-sign):
  `npx web-ext sign --channel unlisted --api-key … --api-secret …` (keys from
  addons.mozilla.org → Developer Hub → Manage API Keys), then open the `.xpi` it makes in the browser.
  On builds that allow unsigned add-ons (Developer Edition, Nightly, and others that let you set
  `xpinstall.signatures.required` to false in `about:config`), `npx web-ext build` and installing that
  zip works too.

Then, in the options page that opens, enter your Jammie address, press Save and allow access.
Jammie needs to be signed in in that browser.

## How it talks to Jammie

The extension runs a small script in the Jammie tab that posts the video ids to the page
(`window.postMessage`, `type: "jammie-open"`) until the app answers. See
`web/src/lib/youtubeHandoff.ts`. It doesn't use Jammie's API or any token.
