# HDS, Huggingface Downloader Service

HDS downloads Hugging Face models to a folder on your network. You use it from a web browser or from the desktop app. It is part of the Helios module.

HDS runs one download job at a time, oldest first. It checks every file it downloads. It can pause, resume, retry and cancel jobs.

## Requirements

- Linux with systemd, for the service install (`deploy/install.sh`). The server itself is a single program and runs elsewhere too.
- Rust 1.89 or newer to build the server, and Rust 1.92 or newer to build the desktop app. These are the minimums that the dependencies need on Linux. The code uses Rust edition 2024.
- Node.js and pnpm, to build the web interface.
- The download folder on a network share (NFS) or on a local disk.
- For the desktop app: the system WebView libraries that Tauri needs.

## Build

HDS embeds the web interface in the server binary. Build the web part first.

```sh
cd web && pnpm install && pnpm build
cd ..
cargo build --release -p hds-server
```

The server is `target/release/hds-server`.

## Quick try (no install)

This runs HDS on your machine with a temporary download folder.

```sh
TRY_DIR="$(mktemp -d)"
mkdir -p "$TRY_DIR/models"
HDS_PASSWORD=try-only-password \
HDS_DATA_DIR="$TRY_DIR/data" \
HDS_ALLOWED_ROOTS="$TRY_DIR" \
./target/release/hds-server
```

In a second terminal, log in, mark the folder and set it as the download folder:

```sh
B=http://127.0.0.1:8750
curl -c "$TRY_DIR/cookies" -H 'Content-Type: application/json' -d '{"password":"try-only-password"}' "$B/api/login"
curl -b "$TRY_DIR/cookies" -H 'Content-Type: application/json' -d "{\"path\":\"$TRY_DIR/models\"}" "$B/api/storage/initialize"
curl -b "$TRY_DIR/cookies" -H 'Content-Type: application/json' -X PUT -d "{\"download_path\":\"$TRY_DIR/models\"}" "$B/api/settings"
```

Then open http://127.0.0.1:8750 in your browser. Stop the server with Ctrl+C.

## Install as a service

Use this on the machine that runs HDS all the time.

1. Mount the download share. Use a hard mount (see [NFS notes](#nfs-notes)).
2. Create the download folder on the share. The installer does not create it. It cannot be at or below `/home`, `/root`, `/tmp`, `/var/tmp`, `/run/user`, `/usr`, `/etc` or `/boot`: the service unit hides or protects those folders, so HDS could not use them. The installer resolves symbolic links first and refuses such a folder before it changes anything. Use a folder on a share (for example under `/mnt`) or another disk path such as `/srv`.
3. Build the server (see [Build](#build)).
4. From the repository root, run the installer with two absolute paths: the binary and the download folder.

```sh
sudo bash deploy/install.sh "$PWD/target/release/hds-server" /mnt/models-share/models
```

The installer:

- checks the arguments, the user and group ids and the download folder first, so a wrong call changes nothing;
- creates the `hds` system user and group, if they are missing (not with `--user`, see below);
- copies the binary to `/usr/local/bin/hds-server`;
- creates `/etc/hds/hds.env` with a random `HDS_PASSWORD` (see below);
- installs `/etc/systemd/system/hds.service`;
- enables and starts the service, and checks `/api/health`.

To read the generated password:

```sh
sudo grep '^HDS_PASSWORD=' /etc/hds/hds.env
```

The password has 32 letters and digits. It is written to the file only: it is not printed and it is not in the arguments of any program. If you change it, use letters and digits only (see the notes in `deploy/hds.env.example`).

The installer never changes the content of an existing `/etc/hds/hds.env`. It only makes the file readable by root alone. If the file's `HDS_ALLOWED_ROOTS` does not contain the download folder, the installer warns you. It never creates the download folder or the `.hds-root` marker.

Options:

- `--uid N` and `--gid N` give the `hds` user and group a fixed id. Use the id that owns the folder on the NFS server. The installer stops, before it changes anything, if another account or group already has that id.
- `--user NAME` runs the service as an existing account instead of the `hds` user. The service gets the primary group of that account, and the installer does not create `hds`. `root` is refused. The account needs write access to the download folder. The installer writes `User=` and `Group=` to `/etc/systemd/system/hds.service.d/10-user.conf`. You cannot combine `--user` with `--uid` or `--gid`.

A later run without `--user` keeps the drop-in and prints that it does. To go back to the `hds` user, delete `/etc/systemd/system/hds.service.d/10-user.conf` and run the installer again.

The paths must be absolute. They may only contain letters, digits, `.`, `_`, `/` and `-`.

### Reach HDS from other computers

By default HDS listens on `127.0.0.1:8750`, which is this machine only. The installer says so at the end. A browser or the desktop app on another computer cannot connect until you change it:

1. Set `HDS_BIND=0.0.0.0:8750` in `/etc/hds/hds.env`.
2. Run `sudo systemctl restart hds`.

This is plain HTTP, so do it on a trusted network only. For anything else keep the default and put an HTTPS reverse proxy in front (see [HTTPS](#https)).

## Configuration

Settings are read from `/etc/hds/hds.env` when the service starts. Restart the service after a change: `sudo systemctl restart hds`. The file `deploy/hds.env.example` lists every setting. systemd reads the file, so write values without quotes, and see the notes at the top of the example for its rules.

| Variable | Default | Meaning |
|---|---|---|
| `HDS_PASSWORD` | none, required | Password for the web interface and the desktop app. An empty value stops the server. |
| `HDS_BIND` | `127.0.0.1:8750` | Address and port to listen on. The default is this machine only. Use `0.0.0.0:8750` to listen on the network (see [Reach HDS from other computers](#reach-hds-from-other-computers)). |
| `HDS_DATA_DIR` | `./data` | Folder for the database `hds.db`. The service sets `/var/lib/hds`. |
| `HDS_ALLOWED_ROOTS` | `/mnt` | Colon-separated folders where the download folder may be. Absolute paths, no `..`. When the installer creates the file, it sets this to the download folder. |
| `HF_TOKEN` | not set | Hugging Face token for gated or private models. |
| `HDS_HF_BASE` | `https://huggingface.co` | Hub address. Change it only for a mirror. |
| `RUST_LOG` | `info` | Log level. |

The download folder itself is set in the web interface, not in this file. It must be inside `HDS_ALLOWED_ROOTS`.

## NFS notes

### Ownership and root_squash

HDS does not run as root. It runs as the `hds` user, or as the account you give with `--user`. With NFS, the server checks the user id of each request. So that user needs write access to the share.

- Give `hds` the same id as the owner of the folder on the NFS server. Pass `--uid` and `--gid` to the installer. Or run the service as an account that already has that id, with `--user`.
- `root_squash` on the NFS server does not affect HDS, because HDS never runs as root.

### Hard mounts

Use `hard` mounts. With a hard mount, a file call waits until the server answers. It does not fail with an I/O error in the middle of a write. HDS runs its storage calls on their own threads with time limits. A stuck share does not stop the rest of the server.

Do not use `soft` mounts for the download folder.

### The `.hds-root` marker

HDS writes nothing into a folder unless the folder has a file named `.hds-root`. HDS never creates the download folder itself.

This protects your disk. If the share is not mounted, the path is an empty folder on the local disk. Without the marker, HDS does not write there.

Create the marker once, from the storage settings in the web interface, or with `POST /api/storage/initialize` (see `docs/api.md`). HDS keeps its temporary files in a `.hds` folder inside the download folder. Do not delete `.hds-root` or `.hds` while jobs are unfinished.

### First run

1. Mount the share and check that you can write to it as the `hds` user.
2. Create the download folder on the share.
3. Run `deploy/install.sh` with that folder.
4. Open the web interface and log in with the password from `/etc/hds/hds.env`.
5. In the storage settings, initialize the folder. This creates `.hds-root`.
6. Start a download to test.

## Download folder and mounts

The service does not depend on the mount. It starts even when the share is missing. HDS then waits, and continues when the share and its `.hds-root` marker return.

A mount that appears later reaches the running service, because the unit uses `MountFlags=slave`. HDS checks the share every 15 seconds, so an automount idle timeout usually does not fire while HDS is running. The unit uses `ProtectSystem=full`, so system folders stay read-only, and `ProtectHome` and `PrivateTmp` hide home folders and `/tmp`: this is why the download folder cannot be there. File permissions limit the service user everywhere else.

An example `/etc/fstab` line. Replace the export with your own:

```text
nas.lan:/export/models  /mnt/models-share  nfs  rw,hard,nofail,_netdev,x-systemd.automount,x-systemd.idle-timeout=600  0  0
```

## How downloads behave

- **Queue.** One job runs at a time, oldest first. A job downloads up to `parallel_files` files at once (1 to 8, default 3).
- **Resume.** An unfinished file keeps a partial file in the `.hds` folder. Pause, a restart or an error keeps it. HDS continues from the bytes it already has. After a restart, running jobs go back to the queue.
- **Checks.** Large (Git LFS) files are checked with SHA-256. Other files are checked with their Git blob hash. A file that already exists with the right checksum is not downloaded again.
- **Bad data.** If the check fails, HDS deletes the partial file and downloads it again once. If the second try also fails, the file fails with `hash_mismatch`.
- **Pause and resume.** Pausing keeps all partial files. Resuming continues the job.
- **Cancel.** Cancelling deletes the partial files of that job, in the background. Files that were already complete stay in the model folder.
- **Delete.** Deleting a finished, failed or cancelled job removes it from the list. Model files stay. The temporary folder of a failed job is removed.
- **Power cut.** The last changes to the download list can be lost, usually from the last 30 seconds or so. A download that you just cancelled can start again. Model files are not affected.
- **Storage problems.** If the folder or its marker is gone, the job waits and continues when the storage returns.
- **Space.** If the disk is full, the file fails with `insufficient_space`.
- **Hub limits.** If the Hub rate-limits HDS, the job waits and tries again.

## Update

Build the new version, then run the installer again with the same folder:

```sh
cd web && pnpm install && pnpm build
cd ..
cargo build --release -p hds-server
sudo bash deploy/install.sh "$PWD/target/release/hds-server" /mnt/models-share/models
```

The installer replaces the binary and the unit, and restarts the service. It keeps the content of `/etc/hds/hds.env` and the `--user` drop-in, if there is one. Running downloads stop during the restart and continue afterwards from their partial files.

## Desktop app

Build the desktop app:

```sh
cargo build --release -p hds-desktop --features tauri/custom-protocol
```

The binary is `target/release/hds-desktop`. This builds the program only. It does not make an installer package.

Use it:

1. Start the app. The first window asks for the server address, for example `http://192.168.1.20:8750`.
2. Enter the address and connect. The app asks the server for `/api/health` first. It accepts the address only if an HDS server answers within 4 seconds, and it does not follow redirects. Then it saves the address in its settings file, `config.json`, in its config folder. It shows a message and saves nothing if the server does not answer, is not HDS, redirects to another address, or uses an HTTPS certificate that this computer does not trust (for example a self-signed one).
3. Log in with `HDS_PASSWORD`.
4. To use another server, choose the change-server item in the menu.

Links to huggingface.co open in your browser. The app refuses other links. It only connects to the saved server. It refuses the host name `tauri.localhost` and its subdomains, which the app uses for its own pages on some systems.

## HTTPS

HDS speaks plain HTTP. The password and session cookie are not encrypted on the network. For use outside a trusted LAN, put HTTPS in front of it with a reverse proxy. Keep HDS on `127.0.0.1:8750` behind the proxy.

A Caddy example:

```text
hds.example.com {
    reverse_proxy 127.0.0.1:8750 {
        flush_interval -1
    }
}
```

- Caddy passes the original Host header to HDS by default, so the example sets nothing for it. Do not change the Host header in the proxy: HDS compares the Origin and Host headers, and refuses requests where they differ.
- `flush_interval -1` sends the event stream at once. HDS sends live job updates on `/api/events`, and buffering would delay them.

The desktop app needs a certificate that this computer trusts. With a self-signed certificate it refuses to connect.

This example is not tested here. Check it with `caddy validate` before you use it.

## Security notes

- Use a long `HDS_PASSWORD` of letters and digits. The installer generates a 32-character one.
- `/etc/hds/hds.env` is readable by root only (mode 0600). systemd reads it for the service. It holds the password and `HF_TOKEN`.
- HDS never returns the token. The API only says whether one is set.
- Five wrong passwords per minute from one address give `429`.
- The session cookie is HttpOnly and SameSite=Strict. Every non-GET request needs a JSON content type, and a foreign Origin is refused.
- Logs do not contain signed download URLs.
- The service runs as `hds` (or the account from `--user`), with systemd hardening: no new privileges, no extra capabilities, a read-only system, hidden home folders, a private `/tmp`, and only the network address families it needs.
- Do not put HDS on the internet without HTTPS and a firewall.

## Development

```sh
# Server tests (run from the repo root)
cargo test -p hds-server

# Web: type check, then end-to-end tests (Playwright)
cd web && pnpm check && pnpm test

# Web dev server with hot reload
cd web && pnpm dev
```

In this repo, `scripts/cargo-capped.sh` runs cargo with a memory limit. Use it instead of plain `cargo` when you build many crates at once.

If the Playwright tests report missing browsers, run `pnpm exec playwright install`.

## License

MIT. See [LICENSE](LICENSE).
