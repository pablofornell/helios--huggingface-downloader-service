#!/usr/bin/env bash
# Installs or updates the HDS server as a systemd service. Run it with sudo:
#
#   sudo bash deploy/install.sh [--uid N] [--gid N | --user NAME] /path/to/hds-server /path/to/download/folder
#
# The arguments, the accounts and the folder are checked before anything is changed, so a
# wrong call changes nothing. Running it again is safe: it updates the binary and the unit,
# keeps an existing /etc/hds/hds.env (only its group may change), and restarts the service.
set -euo pipefail

readonly BIN_DEST=/usr/local/bin/hds-server
readonly ENV_DIR=/etc/hds
readonly UNIT_DIR=/etc/systemd/system
readonly ENV_FILE="$ENV_DIR/hds.env"
readonly UNIT_DEST="$UNIT_DIR/hds.service"
readonly DROPIN_DIR="$UNIT_DIR/hds.service.d"
readonly DROPIN_FILE="$DROPIN_DIR/10-user.conf"
# Folders the unit hides (ProtectHome, PrivateTmp) or makes read-only (ProtectSystem=full).
readonly -a PROTECTED_DIRS=(/home /root /tmp /var/tmp /run/user /usr /etc /boot)
readonly TOTAL=9

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
unit_src="$script_dir/hds.service"
env_example="$script_dir/hds.env.example"

# Temp files made by this script. They are removed on every exit, successful or not.
tmp_files=()
cleanup() {
  if ((${#tmp_files[@]} > 0)); then
    rm -f -- "${tmp_files[@]}"
  fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

die() {
  echo "error: $*" >&2
  exit 1
}

usage() {
  cat <<'EOF'
Usage: sudo bash deploy/install.sh [--uid N] [--gid N | --user NAME] BINARY DOWNLOAD_FOLDER

  BINARY           the built server, for example target/release/hds-server
  DOWNLOAD_FOLDER  the folder that models are downloaded into (must already exist)
  --uid N          user id for the hds user (use the id the NFS server expects)
  --gid N          group id for the hds group (same reason)
  --user NAME      run the service as this existing account instead of the hds user,
                   with its primary group (not root). Cannot be combined with --uid/--gid.
                   It is stored in /etc/systemd/system/hds.service.d/10-user.conf and kept
                   by later runs. Delete that file to go back to the hds user.

Both paths must be absolute and use only letters, digits, ". _ / -".
The download folder cannot be at or below /home, /root, /tmp, /var/tmp, /run/user, /usr,
/etc or /boot: the service cannot use them. Symbolic links are resolved before the check.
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

valid_account_name() {
  local re='^[A-Za-z_][A-Za-z0-9_.-]{0,31}$'
  [[ $1 =~ $re ]]
}

# Prints the protected folder that path $1 is at or below. Fails when there is none.
# Each protected folder is also compared by its resolved name (on some systems /home is a link).
protected_dir_for() {
  local p="$1" d r
  for d in "${PROTECTED_DIRS[@]}"; do
    r="$(realpath -m -- "$d")"
    if [[ $p == "$d" || $p == "$d"/* || $p == "$r" || $p == "$r"/* ]]; then
      printf '%s\n' "$d"
      return 0
    fi
  done
  return 1
}

# The last KEY=value line of a KEY=value file, without spaces and quotes. HDS values
# (addresses, paths, user names) never contain them.
file_value() {
  local key="$1" file="$2" line v=""
  while IFS= read -r line || [[ -n $line ]]; do
    line="${line#"${line%%[![:space:]]*}"}"
    if [[ $line == "$key="* ]]; then
      v="${line#"$key="}"
    fi
  done <"$file"
  printf '%s' "${v//[\"\'[:space:]]/}"
}

# Whether file $2 has a line that is exactly $1. Compares in bash, so the value (which may be
# the password) is never in the argument list of a program.
file_has_line() {
  local want="$1" file="$2" line
  while IFS= read -r line || [[ -n $line ]]; do
    [[ $line == "$want" ]] && return 0
  done <"$file"
  return 1
}

# Whether path $1 is $2 or below it.
is_within() {
  local p="$1" root="$2"
  root="${root%/}"
  [[ -z $root || $p == "$root" || $p == "$root"/* ]]
}

uid_opt=""
gid_opt=""
user_opt=""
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
    --user)
      (($# >= 2)) || die "--user needs an account name"
      valid_account_name "$2" || die "--user must be an account name with only letters, digits, . _ - : $2"
      user_opt="$2"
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

[[ -z $user_opt || (-z $uid_opt && -z $gid_opt) ]] \
  || die "--user cannot be combined with --uid or --gid: they only apply to the hds user that --user replaces"
(($# == 2)) || die "two arguments are needed: BINARY DOWNLOAD_FOLDER (see --help)"
bin_src="$1"
download_dir="$2"

valid_path "$bin_src" || die "BINARY must be an absolute path with only letters, digits, . _ / - : $bin_src"
valid_path "$download_dir" || die "DOWNLOAD_FOLDER must be an absolute path with only letters, digits, . _ / - : $download_dir"
[[ -f $bin_src && -x $bin_src ]] || die "BINARY is not an executable file: $bin_src"
[[ -f $unit_src && -f $env_example ]] || die "run this script from the repository: $script_dir is missing hds.service or hds.env.example"

if ((EUID != 0)); then
  die "run this script with sudo (argument checks passed; nothing was changed)"
fi

for tool in systemctl systemd-analyze useradd groupadd getent curl install mktemp realpath base64; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool is needed but not found"
done

echo "[1/$TOTAL] Checking the account and the download folder (nothing is changed yet)"

# --- Download folder ---------------------------------------------------------------
download_real="$(realpath -m -- "$download_dir")"
for candidate in "$download_dir" "$download_real"; do
  if blocked="$(protected_dir_for "$candidate")"; then
    if [[ $candidate == "$download_dir" ]]; then
      die "DOWNLOAD_FOLDER $download_dir is at or below $blocked. The service cannot use it: its unit hides or protects that folder. Use a folder on a share, for example under /mnt or /srv."
    fi
    die "DOWNLOAD_FOLDER $download_dir resolves to $download_real, which is at or below $blocked. The service cannot use it: its unit hides or protects that folder. Use a folder on a share, for example under /mnt or /srv."
  fi
done
[[ -d $download_dir ]] || echo "warning: $download_dir does not exist yet. The service will not write there until it exists." >&2

# --- Account the service runs as ---------------------------------------------------
# run_user/run_group: who runs the service. create_hds: whether this run makes the hds account.
run_user=hds
run_group=hds
create_hds=1
write_dropin=0

if [[ -n $user_opt ]]; then
  entry="$(getent passwd "$user_opt" || true)"
  [[ -n $entry ]] || die "--user $user_opt: no such account. It must already exist."
  acct_uid="$(cut -d: -f3 <<<"$entry")"
  acct_gid="$(cut -d: -f4 <<<"$entry")"
  [[ $user_opt != root && $acct_uid != 0 ]] || die "--user must not be root: the service does not need it and runs without it"
  [[ $acct_gid != 0 ]] || die "--user $user_opt has root as its primary group; pick an account with its own group"
  group_entry="$(getent group "$acct_gid" || true)"
  [[ -n $group_entry ]] || die "--user $user_opt: its primary group (id $acct_gid) has no name"
  run_user="$user_opt"
  run_group="$(cut -d: -f1 <<<"$group_entry")"
  valid_account_name "$run_group" || die "--user $user_opt: the group name is not usable in a unit file: $run_group"
  create_hds=0
  write_dropin=1
elif [[ -e $DROPIN_FILE ]]; then
  # An earlier run used --user. Do not silently go back to the hds user.
  run_user="$(file_value User "$DROPIN_FILE")"
  run_group="$(file_value Group "$DROPIN_FILE")"
  if ! valid_account_name "$run_user" || ! valid_account_name "$run_group"; then
    die "cannot read User= and Group= from $DROPIN_FILE. Fix or delete that file."
  fi
  [[ -n $(getent passwd "$run_user" || true) ]] \
    || die "$DROPIN_FILE runs the service as $run_user, which does not exist. Pass --user NAME, or delete that file to use the hds user."
  [[ -z $uid_opt && -z $gid_opt ]] \
    || die "--uid and --gid are for the hds user, but $DROPIN_FILE runs the service as $run_user. Pass --user NAME, or delete that file."
  create_hds=0
  echo "  keeping User=$run_user Group=$run_group from $DROPIN_FILE (delete the file to go back to the hds user)"
fi

if ((create_hds)); then
  # All ids are checked here, before anything is created.
  need_group=1
  need_user=1
  group_entry="$(getent group hds || true)"
  if [[ -n $group_entry ]]; then
    need_group=0
    if [[ -n $gid_opt && $(cut -d: -f3 <<<"$group_entry") != "$gid_opt" ]]; then
      die "group hds exists with another id than --gid $gid_opt"
    fi
  elif [[ -n $gid_opt ]]; then
    other="$(getent group "$gid_opt" | cut -d: -f1 || true)"
    [[ -z $other ]] || die "--gid $gid_opt is already used by the group $other"
  fi
  entry="$(getent passwd hds || true)"
  if [[ -n $entry ]]; then
    need_user=0
    if [[ -n $uid_opt && $(cut -d: -f3 <<<"$entry") != "$uid_opt" ]]; then
      die "user hds exists with another id than --uid $uid_opt"
    fi
    primary="$(getent group "$(cut -d: -f4 <<<"$entry")" | cut -d: -f1 || true)"
    [[ $primary == hds ]] || die "user hds must have hds as its primary group"
  elif [[ -n $uid_opt ]]; then
    other="$(getent passwd "$uid_opt" | cut -d: -f1 || true)"
    [[ -z $other ]] || die "--uid $uid_opt is already used by the account $other"
  fi
fi

# --- Existing settings -------------------------------------------------------------
if [[ -e $ENV_FILE ]]; then
  roots="$(file_value HDS_ALLOWED_ROOTS "$ENV_FILE")"
  roots="${roots:-/mnt}"
  found=0
  IFS=: read -ra root_list <<<"$roots"
  for root in "${root_list[@]}"; do
    if is_within "$download_dir" "$root" || is_within "$download_real" "$root"; then
      found=1
    fi
  done
  if ((!found)); then
    echo "warning: HDS_ALLOWED_ROOTS in $ENV_FILE is '$roots' and does not contain $download_dir. HDS will refuse that folder. Add it to the list, then run: sudo systemctl restart hds" >&2
  fi
fi

echo "[2/$TOTAL] Preparing the service account"
if ((create_hds)); then
  if ((need_group)); then
    groupadd --system ${gid_opt:+--gid "$gid_opt"} hds
    echo "  created group hds"
  fi
  if ((need_user)); then
    useradd --system --gid hds --home-dir /var/lib/hds --no-create-home \
      --shell /usr/sbin/nologin ${uid_opt:+--uid "$uid_opt"} hds
    echo "  created user hds"
  else
    echo "  user hds exists"
  fi
else
  echo "  the service runs as the existing account $run_user (group $run_group)"
  echo "  it needs write access to $download_dir"
fi

echo "[3/$TOTAL] Installing the server binary to $BIN_DEST"
tmp_files+=("$BIN_DEST.new")
install -o root -g root -m 0755 -- "$bin_src" "$BIN_DEST.new"
# Rename over the old file: a running server keeps the old inode, and nothing fails with "text file busy".
mv -f -- "$BIN_DEST.new" "$BIN_DEST"

echo "[4/$TOTAL] Preparing $ENV_FILE (an existing file keeps its content)"
install -d -o root -g root -m 0755 "$ENV_DIR"
if [[ -e $ENV_FILE ]]; then
  echo "  kept the existing $ENV_FILE"
  [[ -n $(file_value HDS_PASSWORD "$ENV_FILE") ]] || echo "warning: HDS_PASSWORD is empty or missing in $ENV_FILE" >&2
  # The group follows the account the service runs as.
  env_group="$(stat -c %G -- "$ENV_FILE")"
  if [[ $env_group != "$run_group" ]]; then
    chgrp "$run_group" "$ENV_FILE"
    echo "  changed the group of $ENV_FILE from $env_group to $run_group"
  fi
else
  # Random 32-character password. It is written to the file only, never printed, and it is
  # only ever used by bash builtins, so no program sees it in its arguments.
  password="$(head -c 48 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c 32 || true)"
  [[ ${#password} -eq 32 ]] || die "cannot generate a password"
  old_umask="$(umask)"
  umask 077
  tmp_env="$(mktemp "$ENV_DIR/.hds.env.XXXXXX")"
  tmp_files+=("$tmp_env")
  while IFS= read -r line || [[ -n $line ]]; do
    case "$line" in
      'HDS_PASSWORD=') line="HDS_PASSWORD=$password" ;;
      'HDS_ALLOWED_ROOTS=/mnt') line="HDS_ALLOWED_ROOTS=$download_dir" ;;
    esac
    printf '%s\n' "$line"
  done <"$env_example" >"$tmp_env"
  file_has_line "HDS_PASSWORD=$password" "$tmp_env" || die "cannot write HDS_PASSWORD"
  file_has_line "HDS_ALLOWED_ROOTS=$download_dir" "$tmp_env" || die "cannot write HDS_ALLOWED_ROOTS"
  chown "root:$run_group" "$tmp_env"
  chmod 0640 "$tmp_env"
  mv -f -- "$tmp_env" "$ENV_FILE"
  unset password
  umask "$old_umask"
  echo "  created $ENV_FILE with a random HDS_PASSWORD"
  echo "  read it with: sudo grep '^HDS_PASSWORD=' $ENV_FILE"
fi

echo "[5/$TOTAL] Installing the unit"
install -o root -g root -m 0644 -- "$unit_src" "$UNIT_DEST"
if ((write_dropin)); then
  install -d -o root -g root -m 0755 "$DROPIN_DIR"
  tmp_dropin="$(mktemp "$DROPIN_DIR/.10-user.conf.XXXXXX")"
  tmp_files+=("$tmp_dropin")
  {
    printf '%s\n' "# Written by deploy/install.sh --user. Delete this file to run as the hds user again."
    printf '%s\n' "[Service]" "User=$run_user" "Group=$run_group"
  } >"$tmp_dropin"
  chmod 0644 "$tmp_dropin"
  mv -f -- "$tmp_dropin" "$DROPIN_FILE"
  echo "  wrote $DROPIN_FILE: the service runs as $run_user:$run_group"
fi

echo "[6/$TOTAL] Reloading systemd and checking the unit"
systemctl daemon-reload
systemd-analyze verify "$UNIT_DEST" || die "systemd-analyze reports an error in $UNIT_DEST"

echo "[7/$TOTAL] Enabling the service at boot"
systemctl enable hds.service >/dev/null

echo "[8/$TOTAL] Starting or restarting the service"
if systemctl is-active --quiet hds.service; then
  systemctl restart hds.service
else
  systemctl start hds.service
fi

echo "[9/$TOTAL] Checking that the service runs and answers /api/health"
for _ in $(seq 1 15); do
  systemctl is-active --quiet hds.service && break
  sleep 1
done
systemctl is-active --quiet hds.service || die "hds.service is not active. See: journalctl -u hds.service -n 50"

bind="$(file_value HDS_BIND "$ENV_FILE")"
bind="${bind:-127.0.0.1:8750}"
[[ $bind == *:* ]] || die "HDS_BIND in $ENV_FILE has no port: $bind"
port="${bind##*:}"
host="${bind%:*}"
case "$host" in
  0.0.0.0 | "") host=127.0.0.1 ;;
  "[::]" | "::") host="[::1]" ;;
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
case "$bind" in
  127.* | localhost:* | "[::1]:"*)
    echo "note: HDS listens only on this machine ($bind). Other computers, and the desktop app on them, cannot reach it."
    echo "      To allow them, set HDS_BIND=0.0.0.0:$port in $ENV_FILE and run: sudo systemctl restart hds"
    echo "      That is plain HTTP: use it on a trusted network only, or keep $bind behind an HTTPS reverse proxy."
    ;;
esac
echo "next: open the web interface, then set the download folder and create its .hds-root marker."
