#!/bin/sh
# Build a distroless root filesystem: only the given ELF files' shared-library
# closure, the dynamic loader, CA certificates, a loader cache, a minimal
# passwd/group for the runtime user, and a writable /tmp. No shell, no package
# manager, no coreutils. Runs in a Debian build stage; the result is copied
# into `FROM scratch`.
#
# Usage: assemble-rootfs.sh ROOTFS FILE...
#   Each FILE must already be inside ROOTFS (e.g. ROOTFS/usr/local/bin/app) or
#   be an absolute path on the build stage that is copied in at the same path.
set -eu
root="$1"
shift
[ -d "$root" ] || { echo "no such rootfs: $root" >&2; exit 1; }

copy_in() { # copy a host path into the rootfs at the same path, following links
  src="$1"
  [ -e "$root$src" ] && return 0
  mkdir -p "$root$(dirname "$src")"
  cp -L "$src" "$root$src"
}

libs_of() { # print the absolute library paths ldd resolves for an ELF file
  ldd "$1" 2>/dev/null | awk '
    /=> \// { print $3 }
    /^[[:space:]]*\/[^ ]*ld-linux/ { print $1 }
  '
}

missing=0
for f in "$@"; do
  case "$f" in "$root"/*) elf="$f" ;; *) copy_in "$f"; elf="$root$f" ;; esac
  # Skip non-ELF files (scripts, data) quietly.
  head -c 4 "$elf" | grep -q 'ELF' || continue
  out=$(ldd "$elf" 2>&1 || true)
  if printf '%s' "$out" | grep -q 'not found'; then
    echo "unresolved libraries for $elf:" >&2
    printf '%s\n' "$out" | grep 'not found' >&2
    missing=1
  fi
  for lib in $(libs_of "$elf"); do
    case "$lib" in "$root"/*) continue ;; esac
    copy_in "$lib"
    # Keep the loader reachable at its canonical path too (/lib64 is a link on merged-/usr).
    case "$lib" in */ld-linux-x86-64.so.2) [ -e "$root/lib64/ld-linux-x86-64.so.2" ] || { mkdir -p "$root/lib64"; cp -L "$lib" "$root/lib64/"; } ;; esac
    case "$lib" in */ld-linux-aarch64.so.1) [ -e "$root/lib/ld-linux-aarch64.so.1" ] || { mkdir -p "$root/lib"; cp -L "$lib" "$root/lib/"; } ;; esac
  done
done
[ "$missing" -eq 0 ] || exit 1

# CA certificates (rustls with native roots, Python ssl).
if [ -f /etc/ssl/certs/ca-certificates.crt ]; then
  mkdir -p "$root/etc/ssl/certs"
  cp -L /etc/ssl/certs/ca-certificates.crt "$root/etc/ssl/certs/"
fi

# Loader cache so libraries outside the default paths (e.g. /usr/local/lib) resolve.
mkdir -p "$root/etc/ld.so.conf.d"
cp -L /etc/ld.so.conf "$root/etc/" 2>/dev/null || true
cp -L /etc/ld.so.conf.d/*.conf "$root/etc/ld.so.conf.d/" 2>/dev/null || true
echo /usr/local/lib > "$root/etc/ld.so.conf.d/zz-local.conf"
ldconfig -r "$root"

# Runtime identity (uid/gid 10001, matching the Kubernetes securityContext) and /tmp.
mkdir -p "$root/tmp" "$root/home/rdl"
chmod 1777 "$root/tmp"
printf 'root:x:0:0:root:/root:/sbin/nologin\nrdl:x:10001:10001:rdl:/home/rdl:/sbin/nologin\n' > "$root/etc/passwd"
printf 'root:x:0:\nrdl:x:10001:\n' > "$root/etc/group"
chown 10001:10001 "$root/home/rdl"

# Fail loudly if any shell or package manager slipped in.
for bad in bin/sh bin/bash usr/bin/apt usr/bin/dpkg usr/bin/pip usr/local/bin/pip usr/local/bin/pip3; do
  if [ -e "$root/$bad" ]; then echo "rootfs must not contain $bad" >&2; exit 1; fi
done
echo "rootfs ready: $(find "$root" -type f | wc -l) files, $(du -sh "$root" | cut -f1)"
