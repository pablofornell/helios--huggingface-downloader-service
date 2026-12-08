# HGDS deploy guide

A short guide to install HGDS on a server. The [README](../README.md) has all the details.

## Before you start

- The server runs Linux with systemd.
- The NFS share is mounted with the `hard` option.
- The download folder already exists on the share. The installer does not create it.
- You know which user ID owns that folder on the NFS server.

## 1. Build

Run this in the project folder. The order matters: the server contains the web page.

```sh
cd web && pnpm install && pnpm build && cd ..
cargo build --release -p hgds-server
```

You need Rust 1.89 or newer, Node.js and pnpm.

## 2. Install

Use your own folder. Choose one of these:

```sh
# Run as a new "hgds" user
sudo bash deploy/install.sh "$PWD/target/release/hgds-server" /mnt/share/models

# Same, but with the ID that owns the folder on the NFS server
sudo bash deploy/install.sh --uid 2000 --gid 2000 "$PWD/target/release/hgds-server" /mnt/share/models

# Run as a user that already exists
sudo bash deploy/install.sh --user NAME "$PWD/target/release/hgds-server" /mnt/share/models
```

If the ID already belongs to a user on the server (1000 often does), use `--user`.

Check that the service user can write (use your `--user` name instead of `hgds` if you chose one):

```sh
sudo -u hgds sh -c 'touch /mnt/share/models/.w && rm /mnt/share/models/.w' && echo OK
```

## 3. Open it

1. Read the password: `sudo grep '^HGDS_PASSWORD=' /etc/hgds/hgds.env`
2. On the server, open http://127.0.0.1:8750
3. Go to **Settings**, type the folder, and select **Test**.
4. Check that it says the folder is on the network. If not, the share is not mounted: stop here.
5. Select **Initialize**, then save the folder.

To use HGDS from other computers, set `HGDS_BIND=0.0.0.0:8750` in `/etc/hgds/hgds.env`, then run `sudo systemctl restart hgds`.

## Things to know

- **`.hgds-root`**: this file marks the right folder. Without it, HGDS writes no downloads. This stops it from filling the local disk when the share is not mounted. If it goes missing, check the mount first. Do not initialize again until the share is back.
- **`.hgds`**: this folder holds unfinished downloads. Do not delete it while a download is unfinished.
- **Folders that do not work**: anything in `/home`, `/root`, `/tmp`, `/var/tmp`, `/run/user`, `/usr`, `/etc` or `/boot`.
- **Allowed folders**: to use another folder later, add it to `HGDS_ALLOWED_ROOTS` (separate with `:`) and restart.
- **Database**: it is in `/var/lib/hgds`. Keep it on the local disk, never on NFS. It has your saved answers for access forms, so only the service user (and root) can read the folder.
- **Private or gated models and datasets**: save a Hugging Face token in the web interface (Settings); no restart is needed. Or add `HF_TOKEN=...` to `/etc/hgds/hgds.env` and restart. The saved token wins.
- **Datasets**: by default they go to the folder `datasets` inside the download folder. To keep them in a different folder, for example on a different share, set the dataset folder in Settings. That folder must be in `HGDS_ALLOWED_ROOTS` too, for example `HGDS_ALLOWED_ROOTS=/mnt/models:/mnt/datasets`.
- **Docker**: the container sees only the folders that you mount into it. Mount the dataset folder as a second volume (for example `/mnt/datasets:/datasets`) and set `HGDS_ALLOWED_ROOTS=/models:/datasets`. HGDS cannot move old datasets between two mounts ("different file systems"). Those datasets stay in the old folder and stay in the library.
- **Saved token**: it is in `/var/lib/hgds/hf_token`, readable by the service user only. To remove it, use the web interface. If you delete the file by hand, restart.
- **Password**: use only letters and digits.
- **Restart**: everyone must log in again. Downloads continue where they stopped.
- **Storage lost**: downloads wait, and can take about 15 seconds to notice that it is back.
- **Security**: HGDS uses plain HTTP. Use it on a network you trust, or put an HTTPS proxy in front (see the README).

## Everyday commands

```sh
systemctl status hgds            # Is it running?
journalctl -u hgds -n 50         # Last messages
sudo systemctl restart hgds      # Restart after a settings change
curl http://127.0.0.1:8750/api/health
```

**Update:** get the new code, build again, and run the same install command. Your settings and downloads stay. An older version cannot open the database after an update.

## If something fails

| Problem | Try this |
|---|---|
| The service does not start | Read `journalctl -u hgds -n 50`. An empty password stops it. |
| "Not writable" | Give the service user write access on the NFS server. |
| "Path not allowed" | Add the folder to `HGDS_ALLOWED_ROOTS` and restart. |
| Downloads wait for storage | Check the mount with `findmnt`, then look for `.hgds-root`. |
| Other computers cannot connect | Check `HGDS_BIND` and the firewall (port 8750). |
| Login or buttons give "forbidden" behind a proxy | The proxy must keep the `Host` header, including the port. |
| A model or dataset is refused | Save a token in the settings and ask for access on its page. |

## Not tested yet

The installer and the service have not run on a real server. Check both after the first install.
