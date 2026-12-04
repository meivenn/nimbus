# nimbus

A small, fast SoundCloud player for the terminal. Plays public tracks from SoundCloud; not made by SoundCloud.

Needs: `mpv`, `yt-dlp`, `ffmpeg` (cover art), `curl` (lyrics), `dbus`, and a truecolor terminal. Covers are sharp images in kitty and Ghostty, and text blocks elsewhere.

## Install
    cargo install --path .

## Likes, playlists and feed
- Press `@` and enter your username to show your public likes and playlists. Nimbus only reads them.
- `f` likes a song or saves a playlist, on this computer only.
- `w` follows an artist. Feed shows the newest songs from artists you follow here.

## Starting again
nimbus reopens the last song at the same spot and plays it.

## Copy-protected songs
Some songs only play on SoundCloud's own site and apps. nimbus crosses them out, skips them, and `o` opens them in your browser.

## Views
- `c` shows only the cover. `v` shows lyrics. Press again, or `esc`, to go back.
- Lyrics come from lrclib.net, or from the song's description when it has them. While that page is open, the song's title and artist are sent there.
- Lyrics without timing scroll by an estimate, marked "estimated timing". It is often off by several seconds: click the line you hear to fix it.
- Click a timed line to jump to it. `[` and `]` shift the timing.

## Discord
1. Create an application at https://discord.com/developers/applications. Its name is what Discord shows.
2. Run `nimbus discord` and paste the Application ID.

## Media keys
nimbus works with anything that supports MPRIS, such as `playerctl`:

    bindl = , XF86AudioPlay, exec, playerctl play-pause
    bindl = , XF86AudioNext, exec, playerctl next
    bindl = , XF86AudioPrev, exec, playerctl previous

`nimbus ctl toggle|next|prev|volup|voldown|like|status` also works.

Press `?` in the app for all keys.
