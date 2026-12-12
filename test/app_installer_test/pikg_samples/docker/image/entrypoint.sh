#!/bin/sh
set -eu

# An app may create, rename and delete files in /tmp and in its data
# directory, also on a node with SELinux enforcing. If it cannot, stop here:
# the installer test then never sees the success line below.
check_writable() {
  dir=$1
  probe="$dir/write-check.$$"
  if ! { mkdir "$probe" &&
    echo ok > "$probe/file" &&
    mv "$probe/file" "$probe/renamed" &&
    rm "$probe/renamed" &&
    rmdir "$probe"; }; then
    echo "write check failed: cannot create, rename and delete in $dir" >&2
    exit 1
  fi
}

data_dir=${BUCKYOS_DATA_DIR:?BUCKYOS_DATA_DIR is not set}
check_writable /tmp
check_writable "$data_dir"
# The Zone folders the app declares are mounted only when the installer
# chose them: /mnt/shared read-write (other instances may write it too),
# /mnt/readonly read-only.
checked="/tmp and $data_dir"
if [ -d /mnt/shared ]; then
  check_writable /mnt/shared
  echo "$$" > "/mnt/shared/$(hostname)"
  checked="$checked, /mnt/shared"
fi
if [ -d /mnt/readonly ]; then
  if touch "/mnt/readonly/write-check.$$" 2>/dev/null; then
    rm -f "/mnt/readonly/write-check.$$"
    echo "write check failed: the read-only mount /mnt/readonly is writable" >&2
    exit 1
  fi
  checked="$checked, read-only /mnt/readonly"
fi

# What the data directory kept from the previous start must still read back.
starts=0
if [ -f "$data_dir/starts" ]; then
  starts=$(cat "$data_dir/starts")
fi
starts=$((starts + 1))
echo "$starts" > "$data_dir/starts.new"
mv "$data_dir/starts.new" "$data_dir/starts"
echo "write checks passed: $checked, start $starts"

mkdir -p /www
cat > /www/index.html <<'EOF'
<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title>Docker Fixture</title>
  </head>
  <body>
    <h1>Docker Fixture</h1>
    <p>Built and packaged locally with buckyos-tool.</p>
  </body>
</html>
EOF

if busybox --list | grep -qx httpd; then
  exec busybox httpd -f -p 80 -h /www
fi

while true; do
  {
    printf 'HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n'
    cat /www/index.html
  } | busybox nc -l -p 80
done
