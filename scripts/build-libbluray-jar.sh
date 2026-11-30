#!/usr/bin/env bash
# Builds libbluray's BD-J Java classes, libbluray-j2se-VERSION.jar and
# libbluray-awt-j2se-VERSION.jar, from libbluray's release source, as
# libbluray's own build does with Apache Ant and a JDK. Homebrew's and
# MSYS2's libbluray have BD-J compiled in but ship no jar; libbluray looks
# for one beside itself, which is where the packages put these.
#
#   scripts/build-libbluray-jar.sh OUTPUT_DIR
#
# Needs curl, tar with xz, and a JDK 8 to 21: JAVA_HOME, else macOS's
# /usr/libexec/java_home, else javac on the PATH. Uses `ant` from the PATH,
# or downloads Apache Ant. Both downloads are pinned by SHA-512.
set -euo pipefail

libbluray_version=1.5.0
# VideoLAN's redirector first: single mirrors can stall.
libbluray_urls="https://get.videolan.org/libbluray/$libbluray_version/libbluray-$libbluray_version.tar.xz https://download.videolan.org/pub/videolan/libbluray/$libbluray_version/libbluray-$libbluray_version.tar.xz"
libbluray_sha512=f35d89097ad0c263ffa2102aba0068e7fe9b85afe27b14cf3c34ed6eff5876d1528aa8a62c3941b767353be2e1de4ae765f1402bd44af4544d922ffb69cea354
ant_version=1.10.18
ant_urls="https://dlcdn.apache.org/ant/binaries/apache-ant-$ant_version-bin.tar.gz https://archive.apache.org/dist/ant/binaries/apache-ant-$ant_version-bin.tar.gz"
ant_sha512=c510d744876d8da48dabc9495b023b6ec5284a0f18b40ee50d98ce099e791ca5c73e3cd4c80d3c90d3efc03f9620be43aad0a373ed47198284f7e3373e0db2c3

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

[[ $# -eq 1 ]] || die "usage: scripts/build-libbluray-jar.sh OUTPUT_DIR"
mkdir -p "$1"
output=$(cd "$1" && pwd -P)

sha512() {
  if command -v sha512sum > /dev/null; then
    sha512sum "$1" | awk '{ print $1 }'
  else
    shasum -a 512 "$1" | awk '{ print $1 }'
  fi
}

fetch() {
  local file=$1 sum=$2 url
  shift 2
  for url in "$@"; do
    # A transfer slower than 2 KB/s for 30 s counts as failed.
    if curl -fsSL --retry 2 --connect-timeout 20 --speed-limit 2048 --speed-time 30 -o "$file" "$url"; then
      [[ $(sha512 "$file") == "$sum" ]] && return 0
      printf 'checksum mismatch: %s\n' "$url" >&2
    fi
  done
  die "could not download $(basename "$file") with its expected checksum"
}

java_home=${JAVA_HOME:-}
if [[ -z $java_home && -x /usr/libexec/java_home ]]; then
  java_home=$(/usr/libexec/java_home 2> /dev/null || true)
fi
if [[ -n $java_home ]]; then
  javac=$java_home/bin/javac
else
  javac=$(command -v javac || true)
fi
[[ -n $javac && -x $javac ]] || die "no JDK: set JAVA_HOME to one, or put javac on the PATH"
if [[ -z ${JAVA_HOME:-} && -n $java_home ]]; then export JAVA_HOME=$java_home; fi

# The class file versions libbluray's meson.build chooses for each javac.
javac_major=$({ "$javac" -version 2>&1 || true; } | sed -nE 's/^javac (1\.)?([0-9]+).*/\2/p')
[[ -n $javac_major ]] || die "$javac is not a working JDK: set JAVA_HOME to one"
javac_arg=-Xlint:-deprecation
if ((javac_major >= 18)); then
  bdj_version=1.8 asm_version=1.8 javac_arg=-Xlint:-removal
elif ((javac_major >= 12)); then
  bdj_version=1.7 asm_version=1.7
elif ((javac_major >= 9)); then
  bdj_version=1.6 asm_version=1.6
else
  bdj_version=1.4 asm_version=1.5
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# shellcheck disable=SC2086 # one URL per word
fetch "$work/libbluray.tar.xz" "$libbluray_sha512" $libbluray_urls
tar -xJf "$work/libbluray.tar.xz" -C "$work"
source_dir=$work/libbluray-$libbluray_version

ant=$(command -v ant || true)
if [[ -z $ant ]]; then
  # shellcheck disable=SC2086 # one URL per word
  fetch "$work/ant.tar.gz" "$ant_sha512" $ant_urls
  tar -xzf "$work/ant.tar.gz" -C "$work"
  ant=$work/apache-ant-$ant_version/bin/ant
fi

printf '==> Building libbluray %s Java classes with %s (Java %s classes)\n' \
  "$libbluray_version" "$("$javac" -version 2>&1)" "$bdj_version"
"$ant" -quiet -f "$source_dir/src/libbluray/bdj/build.xml" \
  -Dbuild="$work/classes" \
  -Ddist="$work/dist" \
  -Dbootclasspath= \
  -Dsrc_awt=:java-j2se:java-build-support \
  -Djavac_path="$javac" \
  -Djavac_arg="$javac_arg" \
  -Dversion="j2se-$libbluray_version" \
  -Djava_version_asm="$asm_version" \
  -Djava_version_bdj="$bdj_version" > "$work/ant.log" 2>&1 || {
  tail -40 "$work/ant.log" >&2
  die "ant failed"
}

for jar in "libbluray-j2se-$libbluray_version.jar" "libbluray-awt-j2se-$libbluray_version.jar"; do
  [[ -s $work/dist/$jar ]] || die "ant did not write $jar"
  cp "$work/dist/$jar" "$output/$jar"
  printf '    %s\n' "$output/$jar"
done
# libbluray's license, for the packages' license folders.
cp "$source_dir/COPYING" "$output/libbluray-COPYING.txt"
