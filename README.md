# mpdris2-rs

A lightweight implementation of MPD to D-Bus bridge, which exposes MPD player and playlist information onto [MPRIS2](https://specifications.freedesktop.org/mpris-spec/latest/index.html) interface so other programs can use this generic interface to retrieve MPD's playback state.

Distinctively, mpdris2-rs uses MPD protocol's native `readpicture/albumart` methods to fetch album arts. This means mpdris2-rs won't need any access to your local filesystem (apart from your `$XDG_RUNTIME_DIR` for temporarily storing fetched albumarts) and can provide album arts even with remote MPD servers and Internet radios.

## Installation
If you are using Arch Linux, mpdris2-rs is available on [AUR](https://aur.archlinux.org/packages/mpdris2-rs).

To build, clone this repository, and run `cargo build --release`. The MSRV (minimum supported Rust version) is **1.89.0**.

If using Linux with systemd, you can use systemd user service to run mpdris2-rs. Copy the result binary (`target/release/mpdris2-rs`) to `/usr/local/bin`, add [mpdris2-rs.service](misc/mpdris2-rs.service) to `~/.config/systemd/user` and run `systemctl --user enable mpdris2-rs.service`.

## Configuration
This program reads the D-Bus session bus path from `$DBUS_SESSION_BUS_ADDRESS` and fall back to `$XDG_RUNTIME_DIR/bus` if such variable is not defined. Usually this variable should be set automatically when using desktop environments like KDE and GNOME, but if you are using a window manager or launching DE session by yourself, you might need to start your graphical session with `dbus-launch --exit-with-session $CMD`.

Currently the following command line arguments are supported:
- `--host $MPD_HOST` or `-h $MPD_HOST` hostname + port, or UNIX socket path of MPD server, similar to what `mpc` takes
  - if not configured, `MPD_HOST` will be used
  - if `MPD_HOST` is not set either, `localhost:6600` is the default
  - UNIX socket path has to be absolute
  - Abstract sockets are supported on Linux (socket path that starts with `@`, e.g., `@mpd_socket`)
- `--no-notification` don't send desktop notification
- `-v` show debug information
- `-V` show VERY verbose debug information
- `-t` notification timeout (default 5 secs)
- `-i` minimal interval between notifications, used to prevent throttling on desktops like KDE
- `--app-name` app name shown on notifications
- `--app-icon` default icon when no song cover art is available for display
- `--notification-urgency` or `-u` 0 -> low, 1 -> normal, 2 -> high
- `--notification-summary`, `--notification-summary-paused`, `--notification-body`, `--notification-body-paused`
  - templating notification summary and body. most notification servers will render [Pango markups](https://docs.gtk.org/Pango/pango_markup.html), so markups like `<b>` for bold can be used and will be passed to the notification server
  - default for body is `<b>%title%</b>\n%artist%\n%album%\n%empty%`. available substitutions are:
  - `%state%` Playback state
  - `%loop%` Loop setting
  - `%elapsed%` Current song elapsed time
  - `%random%` Print "Random" when random is on, none otherwise
  - `%uri%` Internal song URI
  - `%id%` Song position from the playlist
  - `%duration%` Current song length
  - `%title%` Song/Internet radio current title
  - `%album%` `%album_artist%` `%artist%` `%composer%` `%genre%` `%disc%` `%track%` `%comment%` Self explanatory
  - `%empty%` Print "Empty Playlist" when no song is playing and playlist is empty
- `--notification-max-segment-len` limit how long each song metadata substitution can be, so that a very long artist doesn't make the whole notification unreadable

## Implementation Status
- [x] Root Interface
- [x] Player control
- [x] Track list (the current playing queue)
  - Read-only, modifying tracklist not supported
- [ ] Playlists
