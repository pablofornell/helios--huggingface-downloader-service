#!/usr/bin/env bash
# Installs or updates the HDS server as a systemd service. Run it with sudo:
#
#   sudo bash deploy/install.sh [--uid N] [--gid N] /path/to/hds-server /path/to/download/folder
#
# The arguments are checked before anything else, so a wrong call changes nothing.
# Running it again is safe: it updates the binary and the unit, keeps an existing
# /etc/hds/hds.env, and restarts the service.
set -euo pipefail

readonly BIN_DEST=/usr/local/bin/hds-server
readonly ENV_DIR=/etc/hds
readonly ENV_FILE=/etc/hds/hds.env
readonly UNIT_DEST=/etc/systemd/system/hds.service
readonly TOTAL=8

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
unit_src="$script_dir/hds.service"
env_example="$script_dir/hds.env.example"

die() {
  echo "error: $*" >&2
  exit 1
}

usage() {
  cat <<'EOF'
Usage: sudo bash deploy/install.sh [--uid N] [--gid N] BINARY DOWNLOAD_FOLDER

  BINARY           the built server, for example target/release/hds-server
  DOWNLOAD_FOLDER  the folder that models are downloaded into (must already exist)
  --uid N          user id for the hds user (use the id the NFS server expects)
  --gid N          group id for the hds group (same reason)

Both paths must be absolute and use only letters, digits, ". _ / -".
The folder is not created here. Create the .hds-root marker from the web interface.
EOF
}

# A path is OK when it is absolute, uses only safe characters, and has no "." or ".." parts.
valid_path() {
  local p="$1" re='^/[A-Za-z0-9._/-]+$'
  [[ $p =~ $re ]] || return 1
  [[ $p != */ ]] || return 1
  case "$p/" in
    */./* | */../* | *//*) return 1 ;;
  esac
  return 0
}

valid_id() {
  local re='^[0-9]+$'
  [[ $1 =~ $re ]] && (("$1" >= 1 && "$1" <= 65533))
}

uid_opt=""
gid_opt=""
while (($# > 0)); do
  case "$1" in
    --uid)
      (($# >= 2)) || die "--uid needs a number"
      valid_id "$2" || die "--uid must be a number from 1 to 65533"
      uid_opt="$2"
      shift 2
      ;;
    --gid)
      (($# >= 2)) || die "--gid needs a number"
      valid_id "$2" || die "--gid must be a number from 1 to 65533"
      gid_opt="$2"
      shift 2
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    --)
      shift
      break
      ;;
    -*)
      die "unknown option: $1 (see --help)"
      ;;
    *)
      break
      ;;
  esac
done

(($# == 2)) || die "two arguments are needed: BINARY DOWNLOAD_FOLDER (see --help)"
bin_src="$1"
download_dir="$2"

valid_path "$bin_src" || die "BINARY must be an absolute path with only letters, digits, . _ / - : $bin_src"
valid_path "$download_dir" || die "DOWNLOAD_FOLDER must be an absolute path with only letters, digits, . _ / - : $download_dir"
[[ -f $bin_src && -x $bin_src ]] || die "BINARY is not an executable file: $bin_src"
[[ -f $unit_src && -f $env_example ]] || die "run this script from the repository: $script_dir is missing hds.service or hds.env.example"
[[ -d $download_dir ]] || echo "warning: $download_dir does not exist yet. The service will not write there until it exists." >&2

if ((EUID != 0)); then
  die "run this script with sudo (argument checks passed; nothing was changed)"
fi

for tool in systemctl useradd groupadd getent curl; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool is needed but not found"
done

echo "[1/$TOTAL] Creating the hds group and user if they are missing"
if getent group hds >/dev/null; then
  if [[ -n $gid_opt && $(getent group hds | cut -d: -f3) != "$gid_opt" ]]; then
    die "group hds exists with another id than --gid $gid_opt"
  fi
else
  groupadd --system ${gid_opt:+--gid "$gid_opt"} hds
  echo "  created group hds"
fi
if getent passwd hds >/dev/null; then
  if [[ -n $uid_opt && $(id -u hds) != "$uid_opt" ]]; then
    die "user hds exists with another id than --uid $uid_opt"
  fi
  [[ $(id -gn hds) == hds ]] || die "user hds must have hds as its primary group"
  echo "  user hds exists"
else
  useradd --system --gid hds --home-dir /var/lib/hds --no-create-home \
    --shell /usr/sbin/nologin ${uid_opt:+--uid "$uid_opt"} hds
  echo "  created user hds"
fi

echo "[2/$TOTAL] Installing the server binary to $BIN_DEST"
install -o root -g root -m 0755 -- "$bin_src" "$BIN_DEST.new"
# Rename over the old file: a running server keeps the old inode, and nothing fails with "text file busy".
mv -f -- "$BIN_DEST.new" "$BIN_DEST"

echo "[3/$TOTAL] Preparing $ENV_FILE (an existing file is never changed)"
install -d -o root -g root -m 0755 "$ENV_DIR"
if [[ -e $ENV_FILE ]]; then
  echo "  kept the existing $ENV_FILE"
  grep -q '^HDS_PASSWORD=.' "$ENV_FILE" || echo "warning: HDS_PASSWORD is empty or missing in $ENV_FILE" >&2
else
  # Random 32-character password. It is written to the file only, never printed.
  password="$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c 32)"
  [[ ${#password} -eq 32 ]] || die "cannot generate a password"
  tmp_env="$(mktemp "$ENV_DIR/.hds.env.XXXXXX")"
  sed -e "s|^HDS_PASSWORD=\$|HDS_PASSWORD=$password|" \
    -e "s|^HDS_ALLOWED_ROOTS=/mnt\$|HDS_ALLOWED_ROOTS=$download_dir|" \
    -- "$env_example" >"$tmp_env"
  grep -q "^HDS_PASSWORD=$password\$" "$tmp_env" || die "cannot write HDS_PASSWORD"
  grep -qxF "HDS_ALLOWED_ROOTS=$download_dir" "$tmp_env" || die "cannot write HDS_ALLOWED_ROOTS"
  chown root:hds "$tmp_env"
  chmod 0640 "$tmp_env"
  mv -f -- "$tmp_env" "$ENV_FILE"
  unset password
  echo "  created $ENV_FILE with a random HDS_PASSWORD"
  echo "  read it with: sudo grep '^HDS_PASSWORD=' $ENV_FILE"
fi

echo "[4/$TOTAL] Installing the unit"
install -o root -g root -m 0644 -- "$unit_src" "$UNIT_DEST"

echo "[5/$TOTAL] Reloading systemd and checking the unit"
systemctl daemon-reload
systemd-analyze verify "$UNIT_DEST" || die "systemd-analyze reports an error in $UNIT_DEST"

echo "[6/$TOTAL] Enabling the service at boot"
systemctl enable hds.service >/dev/null

echo "[7/$TOTAL] Starting or restarting the service"
if systemctl is-active --quiet hds.service; then
  systemctl restart hds.service
else
  systemctl start hds.service
fi

echo "[8/$TOTAL] Checking that the service runs and answers /api/health"
for _ in $(seq 1 15); do
  systemctl is-active --quiet hds.service && break
  sleep 1
done
systemctl is-active --quiet hds.service || die "hds.service is not active. See: journalctl -u hds.service -n 50"

bind="$(grep -E '^HDS_BIND=' "$ENV_FILE" | tail -n 1 | cut -d= -f2- || true)"
bind="${bind:-127.0.0.1:8750}"
port="${bind##*:}"
host="${bind%:*}"
case "$host" in
  0.0.0.0 | "") host=127.0.0.1 ;;
  "[::]") host="[::1]" ;;
esac
health_url="http://$host:$port/api/health"
body=""
for _ in $(seq 1 15); do
  body="$(curl --silent --show-error --max-time 5 -- "$health_url" || true)"
  [[ $body == *'"status":"ok"'* ]] && break
  sleep 1
done
[[ $body == *'"status":"ok"'* ]] || die "no healthy answer from $health_url. See: journalctl -u hds.service -n 50"

echo "done: HDS answers at $health_url"
echo "next: open the web interface, then set the download folder and create its .hds-root marker."
