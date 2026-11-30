#!/usr/bin/env bash
# Writes the SCIP index of an OpenJDK checkout without building the JDK:
# javac runs with scip-java's plugin over the module sources (plus the
# generated ones), in parallel, and stops after flow analysis (no class files).
#
#   scripts/openjdk-index.sh <jdk-root> [output]      (output: index.scip)
#
# As a Model index command:
#   model build ~/jdk --reindex if-missing --match-limit 1024 \
#     --index-command 'java=/path/to/Model/scripts/openjdk-index.sh {root} {output}'
# (`--match-limit 1024`: without it, one test file with a 32,000-term
# expression makes the tree-sitter pass take 2 minutes.)
#
# Steps, all under <jdk-root>/build (ignored by the JDK's git):
#   1. `bash configure` when no configuration exists (JDK_CONFIGURE_ARGS are
#      added; on macOS without Xcode's Metal toolchain a stub `metal` is used,
#      only the Java sources matter here);
#   2. `make gensrc`: the generated Java sources (NIO buffers, charsets...);
#   3. scip-java's javac plugin and aggregator, fetched with coursier (`cs`);
#   4. every module's files, per platform (`<os>/classes`, `<os-type>/classes`,
#      `share/classes`, first one wins as in the JDK build), split in JOBS
#      chunks, each compiled by one javac on the boot JDK; each chunk keeps the
#      SCIP shards of its own files;
#   5. `scip-java aggregate` merges the shards into <output>.
#
# On the OpenJDK (15,300 files, 16 cores): about 1 minute, plus 1 minute of
# `configure` and 30 s of `make gensrc` the first time.
#
# Compilation errors (platform files the JDK build would exclude, Valhalla
# syntax the boot javac does not know) do not stop the index: javac goes on
# to flow analysis and the plugin writes what it resolved.
#
# Environment:
#   JDK_CONF             configuration name under build/ (default: the only one)
#   JDK_CONFIGURE_ARGS   extra `configure` arguments (e.g. --with-boot-jdk=...)
#   JOBS                 parallel javac processes (default: CPUs / 2, max 8)
#   JAVAC_HEAP           heap of each javac (default: 4g)
#   SCIP_JAVA_VERSION    scip-java version from Maven Central (default: 0.14.2)
#   SKIP_GENSRC=1        do not run `make gensrc` (sources already generated)
set -euo pipefail
export LC_ALL=C

root=$(cd "${1:?usage: openjdk-index.sh <jdk-root> [output]}" && pwd)
output=${2:-index.scip}
case $output in /*) ;; *) output=$root/$output ;; esac
SCIP_JAVA_VERSION=${SCIP_JAVA_VERSION:-0.14.2}
JAVAC_HEAP=${JAVAC_HEAP:-4g}

log() { echo "openjdk-index: $*" >&2; }
now() { date +%s; }
t0=$(now)

[ -f "$root/src/java.base/share/classes/module-info.java" ] ||
  { log "$root is not an OpenJDK checkout"; exit 1; }

# 1. configuration ------------------------------------------------------------
conf_dir() {
  if [ -n "${JDK_CONF:-}" ]; then echo "$root/build/$JDK_CONF"; return; fi
  local specs=("$root"/build/*/spec.gmk)
  [ -f "${specs[0]}" ] || return 0
  [ ${#specs[@]} -eq 1 ] || { log "several configurations, set JDK_CONF"; exit 1; }
  dirname "${specs[0]}"
}
conf=$(conf_dir)
if [ -z "$conf" ] || [ ! -f "$conf/spec.gmk" ]; then
  log "configuring (bash configure ${JDK_CONFIGURE_ARGS:-})"
  extra=()
  # As configure looks for it: on the PATH, else `xcrun metal` that runs.
  if [ "$(uname)" = Darwin ] && ! command -v metal >/dev/null &&
    ! xcrun metal --version >/dev/null 2>&1; then
    stub=$root/build/.scip-stub-bin
    mkdir -p "$stub"
    printf '#!/bin/sh\necho "metal stub (Java sources only)"\n' > "$stub/metal"
    cp "$stub/metal" "$stub/metallib"
    chmod +x "$stub/metal" "$stub/metallib"
    extra+=("METAL=$stub/metal" "METALLIB=$stub/metallib")
  fi
  # shellcheck disable=SC2086
  (cd "$root" && bash configure --disable-warnings-as-errors ${JDK_CONFIGURE_ARGS:-} ${extra[@]+"${extra[@]}"}) >&2
  conf=$(conf_dir)
fi
spec() { sed -n "s/^$1 := *//p" "$conf/spec.gmk" | head -1; }
boot_jdk=$(spec BOOT_JDK)
os=$(spec OPENJDK_TARGET_OS)
os_type=$(spec OPENJDK_TARGET_OS_TYPE)
gensrc=$conf/support/gensrc
log "configuration $(basename "$conf"), boot JDK $boot_jdk"

# 2. generated sources --------------------------------------------------------
if [ "${SKIP_GENSRC:-}" != 1 ]; then
  log "make gensrc"
  make -C "$root" CONF_NAME="$(basename "$conf")" gensrc >&2
fi
log "sources generated ($(( $(now) - t0 )) s)"

# 3. scip-java ----------------------------------------------------------------
work=$root/build/scip
tools=$work/tools-$SCIP_JAVA_VERSION
mkdir -p "$tools"
if [ ! -s "$tools/classpath" ]; then
  cs=$(command -v cs || command -v coursier || echo "$HOME/.local/bin/cs")
  [ -x "$cs" ] || { log "coursier (cs) is needed to fetch scip-java"; exit 1; }
  "$cs" fetch --classpath "org.scip-code:scip-java:$SCIP_JAVA_VERSION" > "$tools/classpath.tmp"
  mv "$tools/classpath.tmp" "$tools/classpath"
fi
cp_scip=$(cat "$tools/classpath")
if [ ! -s "$tools/scip-plugin.jar" ]; then
  jar=$(tr ':' '\n' <<< "$cp_scip" | grep "/scip-java-$SCIP_JAVA_VERSION.jar$")
  (cd "$tools" && unzip -o -q "$jar" scip-plugin.jar)
fi

# 4. sources (first file of each relative path wins), javac -------------------
rm -rf "$work/shards" "$work/lists"
mkdir -p "$work/shards" "$work/lists"
modules=()
for m in "$root"/src/*/; do
  m=$(basename "$m")
  for d in "$gensrc/$m" "$root/src/$m/$os/classes" "$root/src/$m/$os_type/classes" "$root/src/$m/share/classes"; do
    if [ -f "$d/module-info.java" ]; then modules+=("$m"); break; fi
  done
done
for m in "${modules[@]}"; do
  for d in "$gensrc/$m" "$root/src/$m/$os/classes" "$root/src/$m/$os_type/classes" "$root/src/$m/share/classes"; do
    if [ -d "$d" ]; then (cd "$d" && find . -name '*.java' | sed "s|^\./|$d	|"); fi
  done
done | awk -F'\t' '!seen[$2]++ { print $1 "/" $2 }' | sort > "$work/lists/all"
total=$(wc -l < "$work/lists/all" | tr -d ' ')

cpus=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)
jobs=${JOBS:-$(( cpus / 2 ))}
[ "$jobs" -ge 1 ] || jobs=1
[ "$jobs" -le 8 ] || [ -n "${JOBS:-}" ] || jobs=8
# Contiguous chunks: files of a package stay together, so each javac enters
# few packages it does not analyse.
per=$(( (total + jobs - 1) / jobs ))
split -l "$per" "$work/lists/all" "$work/lists/chunk."
log "$total files in ${#modules[@]} modules, $jobs javac processes"

modsrc="$gensrc/*:$root/src/*/$os/classes:$root/src/*/$os_type/classes:$root/src/*/share/classes"
exports=()
for p in api code comp file main model parser processing tree util; do
  exports+=("-J--add-exports=jdk.compiler/com.sun.tools.javac.$p=ALL-UNNAMED")
done
pids=()
for list in "$work"/lists/chunk.*; do
  name=${list##*.}
  (
    cd "$root"
    "$boot_jdk/bin/javac" "${exports[@]}" "-J-Xmx$JAVAC_HEAP" -J-Xss16m \
      -J-XX:+UseParallelGC \
      --system none --module-source-path "$modsrc" \
      -proc:none -implicit:none -nowarn -Xlint:none -XDsuppressNotes \
      -Xmaxerrs 100000 -XDshould-stop.ifError=FLOW -XDshould-stop.ifNoError=FLOW \
      -processorpath "$tools/scip-plugin.jar" \
      "-Xplugin:scip -sourceroot:$root -targetroot:$work/shards/$name" \
      -d "$work/classes-$name" "@$list" > "$work/javac-$name.log" 2>&1 || true
    # With a plugin listening, javac analyses the sources it only needed to
    # enter too (`-implicit:none` then only skips their class files): keep
    # the shards of this chunk's own files, the other chunks write the rest.
    out=$work/shards/$name/META-INF/scip
    if [ -d "$out" ]; then
      sed "s|^$root/||; s|\$|.scip|" "$list" | sort > "$list.own"
      (cd "$out" && find . -name '*.scip' | sed 's|^\./||' | sort) > "$list.got"
      comm -23 "$list.got" "$list.own" | (cd "$out" && tr '\n' '\0' | xargs -0 rm -f)
    fi
    n=$(comm -12 "$list.got" "$list.own" 2>/dev/null | wc -l | tr -d ' ')
    e=$(grep -c ': error:' "$work/javac-$name.log" || true)
    log "chunk $name: $n shards, $e errors"
  ) &
  pids+=($!)
done
for p in "${pids[@]}"; do wait "$p"; done
log "javac done ($(( $(now) - t0 )) s)"

# 5. aggregate ----------------------------------------------------------------
tmp=$output.tmp.$$
(cd "$root" && "$boot_jdk/bin/java" -cp "$cp_scip" org.scip_code.scip_java.ScipJava \
  aggregate --output "$tmp" "$work"/shards/*) >&2
mv "$tmp" "$output"
rm -rf "$work"/classes-*
log "wrote $output ($(du -h "$output" | cut -f1), $(( $(now) - t0 )) s)"
