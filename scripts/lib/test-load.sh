#!/usr/bin/env bash
# shellcheck disable=SC2031  # the count is kept in this shell; the subshells only print
# Test of scripts/lib/load.sh with fake hardware (D142): 2, 4, 12 and 64
# threads; little and much memory; a cgroup CPU quota and memory limit below the
# machine's; macOS's sysctl and vm_stat; no recorded peak versus recorded ones;
# the start gate (load, memory, disk); --jobs and --max-load; nice not changing
# the sums; real jobs run side by side with a failure named and peaks recorded;
# time limits: a job that hangs, or a Ctrl-C, ends the job and all its processes.
set -euo pipefail
cd "$(dirname "$0")/../.."
# What a person sets for the gate must not change what this test expects from it.
unset TAPKVM_JOBS TAPKVM_MAX_LOAD TAPKVM_LIMIT_FACTOR TAPKVM_LOAD_GRACE TAPKVM_LOAD_WAIT TAPKVM_CPU_LIMIT TAPKVM_NO_FLOCK
T=$(mktemp -d)
end() { # also after a failure: nothing of hang.sh (below) stays
  local f
  for f in "$T"/h*/*.pid; do [ ! -s "$f" ] || kill -s KILL "$(cat "$f")" 2>/dev/null || true; done
  rm -rf "$T"
}
trap end EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }

# A fake machine: TAPKVM_LOAD_ROOT holds /proc and /sys files; PATH stubs answer
# nproc, uname, sysctl, vm_stat and df.
machine() { # machine NAME THREADS MEM_KB LOAD [DISK_KB]
  local m="$T/$1"; rm -rf "$m"; mkdir -p "$m/proc" "$m/sys/fs/cgroup" "$m/bin" "$m/cache"
  printf 'MemTotal: 99999999 kB\nMemAvailable: %s kB\n' "$3" > "$m/proc/meminfo"
  printf '%s 1.0 1.0 1/100 1\n' "$4" > "$m/proc/loadavg"
  printf '#!/bin/sh\necho %s\n' "$2" > "$m/bin/nproc"
  printf '#!/bin/sh\necho Linux\n' > "$m/bin/uname"
  printf '#!/bin/sh\necho "Filesystem 1024-blocks Used Available Capacity Mounted"\necho "fake 999999999 1 %s 1%% /"\n' "${5:-99999999}" > "$m/bin/df"
  chmod +x "$m/bin/"*
  M=$m
}
# plan TYPE COUNT [MIN] in machine $M -> "slots threads"
plan() {
  PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" TAPKVM_CACHE="$M/cache" TAPKVM_ROOT="$M" bash -c '
    source scripts/lib/load.sh; load_args "${@:4}"; load_init 2>/dev/null; load_plan "$1" "$2" "$3" 2>/dev/null
    echo "$LOAD_SLOTS $LOAD_SLOT_THREADS"' _ "$1" "$2" "${3:-2}" "${@:4}"
}
want() { [ "$1" = "$2" ] || fail "$3: got '$1', want '$2'"; ok; }
G=$((1024 * 1024))

# Threads: much memory (64 GB), nothing measured yet (a guessed 4 GB peak: half the slots).
machine big 2 $((64 * G)) 0.1;   want "$(plan cargo-build 10)" "1 2" "2 threads"
machine big 4 $((64 * G)) 0.1;   want "$(plan cargo-build 10)" "1 4" "4 threads: 3 usable / 2 = 1 slot, rounded share"
machine big 12 $((64 * G)) 0.1;  want "$(plan cargo-build 10)" "3 4" "12 threads: 10 usable / 2 = 5, halved until measured"
machine big 64 $((64 * G)) 0.1;  want "$(plan cargo-build 40)" "7 8" "64 threads: memory allows 13, halved"
# Fewer jobs than slots: only as many as there are; each gets a larger share.
machine big 12 $((64 * G)) 0.1;  want "$(plan cargo-build 2)" "1 11" "2 jobs, guessed peak"
# Little memory: 6 GB fits one 4 GB job with its margin.
machine small 64 $((6 * G)) 0.1; want "$(plan cargo-build 40)" "1 58" "64 threads, 6 GB"
# Recorded peaks replace the guess: 1 GB per test run on 12 threads, 32 GB.
machine rec 12 $((32 * G)) 0.1; echo "test $G" > "$M/cache/load-peaks"
want "$(plan test 20)" "5 2" "12 threads, measured 1 GB: 5 by threads, 18 by memory"
echo "test $((20 * G))" > "$M/cache/load-peaks"
want "$(plan test 20)" "1 11" "12 threads, measured 20 GB: 1 by memory"
# A cgroup quota below nproc (a container given 3 CPUs of 64), and a memory limit.
machine cg 64 $((64 * G)) 0.1; echo "300000 100000" > "$M/sys/fs/cgroup/cpu.max"
echo $((10 * 1024 * 1024 * 1024)) > "$M/sys/fs/cgroup/memory.max"; echo $((1 * 1024 * 1024 * 1024)) > "$M/sys/fs/cgroup/memory.current"
want "$(PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" bash -c 'source scripts/lib/load.sh; load_threads')" 3 "cpu.max 3 CPUs"
want "$(PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" bash -c 'source scripts/lib/load.sh; load_mem_kb')" $((9 * G)) "memory.max - memory.current"
want "$(plan test 10 1)" "1 3" "quota: 3 threads, 9 GB with a guessed 3 GB peak"
echo "max 100000" > "$M/sys/fs/cgroup/cpu.max"
want "$(PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" bash -c 'source scripts/lib/load.sh; load_threads')" 64 "cpu.max without a quota"
# cgroup v1 quota, and a CI runner's own limit.
machine v1 16 $((64 * G)) 0.1; mkdir -p "$M/sys/fs/cgroup/cpu"; echo 250000 > "$M/sys/fs/cgroup/cpu/cpu.cfs_quota_us"; echo 100000 > "$M/sys/fs/cgroup/cpu/cpu.cfs_period_us"
want "$(PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" bash -c 'source scripts/lib/load.sh; load_threads')" 3 "cgroup v1 2.5 CPUs -> 3"
want "$(PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" TAPKVM_CPU_LIMIT=2 bash -c 'source scripts/lib/load.sh; load_threads')" 2 "TAPKVM_CPU_LIMIT"
# macOS: sysctl and vm_stat.
machine mac 8 0 0 ; printf '#!/bin/sh\necho Darwin\n' > "$M/bin/uname"
cat > "$M/bin/sysctl" <<'S'
#!/bin/sh
case "$2" in hw.ncpu) echo 8 ;; hw.pagesize) echo 16384 ;; vm.loadavg) echo "{ 2.50 2.00 1.80 }" ;; esac
S
cat > "$M/bin/vm_stat" <<'S'
#!/bin/sh
echo "Mach Virtual Memory Statistics: (page size of 16384 bytes)"
echo "Pages free:                               65536."
echo "Pages active:                            200000."
echo "Pages inactive:                          131072."
echo "Pages speculative:                        65536."
S
chmod +x "$M/bin/"*
want "$(PATH="$M/bin:$PATH" bash -c 'source scripts/lib/load.sh; load_threads; load_mem_kb; load_now' | tr '\n' ' ')" "8 4194304 2.50 " "macOS threads, 4 GB free (262144 pages of 16 kB), load"
# --jobs and --max-load.
machine big 12 $((64 * G)) 0.1
want "$(plan cargo-build 10 2 --jobs 1)" "1 12" "--jobs 1: the old way, one job with every thread"
want "$(plan cargo-build 10 2 --jobs 4)" "4 3" "--jobs 4"
want "$(plan cargo-build 10 2 --max-load 0.5)" "2 3" "--max-load 0.5: 6 threads, 3 slots halved"
if (source scripts/lib/load.sh; load_args --jobs zero) 2>/dev/null; then fail "--jobs zero accepted"; fi; ok
if (source scripts/lib/load.sh; load_args --max-load 1.5) 2>/dev/null; then fail "--max-load 1.5 accepted"; fi; ok
# Root or niced: the same sums.
want "$(nice -n 7 bash -c "$(declare -f plan machine); M=$M; plan cargo-build 10")" "3 4" "under nice"

# The start gate.
gate() { # gate RUNNING RESERVED_KB -> "yes" or the reason
  PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" TAPKVM_CACHE="$M/cache" TAPKVM_ROOT="$M" bash -c '
    source scripts/lib/load.sh; load_init 2>/dev/null; load_plan test 8 1 2>/dev/null
    if load_fits test "$1" "$2"; then echo yes; else echo "$LOAD_WHY"; fi' _ "$1" "$2"
}
machine gate 12 $((32 * G)) 3.0; echo "test $G" > "$M/cache/load-peaks"
want "$(gate 0 0)" yes "idle machine"
machine gate 12 $((32 * G)) 11.0; echo "test $G" > "$M/cache/load-peaks"
want "$(gate 1 0)" "load 11.0 ≥ 0.9 × 12" "load at 11 of 12"
machine gate 12 $((3 * G)) 1.0; echo "test $((2 * G))" > "$M/cache/load-peaks"
want "$(gate 0 0)" yes "3 GB free, a 2 GB job"
machine gate 12 $((8 * G)) 1.0; echo "test $((2 * G))" > "$M/cache/load-peaks"
want "$(gate 1 $((6 * G)))" "2.0 GB free after running jobs, a job needs 2.8 GB" "memory promised to a running job"
want "$(gate 1 $((1 * G)))" yes "8 GB, one running job still growing by 1 GB"
# A quick check (light-*) starts at any load; memory still counts.
light() { PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" TAPKVM_CACHE="$M/cache" TAPKVM_ROOT="$M" bash -c '
    source scripts/lib/load.sh; load_init 2>/dev/null; load_plan light-x 8 1 2>/dev/null
    if load_fits light-x 1 0; then echo yes; else echo "$LOAD_WHY"; fi'; }
machine gate 12 $((32 * G)) 11.5; want "$(light)" yes "a light job at load 11.5 of 12"
# Load that isn't ours: after the wait, one job starts; the next one at once.
machine busy 12 $((32 * G)) 11.9; echo "unit $G" > "$M/cache/load-peaks"
s0=$(date +%s)
out=$(PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" TAPKVM_CACHE="$M/cache" TAPKVM_ROOT="$M" TAPKVM_LOAD_WAIT=3 bash -c '
  source scripts/lib/load.sh; load_init 2>/dev/null; load_plan unit 2 1 2>/dev/null
  load_spawn unit one /dev/null -- true; load_wait_all; load_spawn unit two /dev/null -- true; load_wait_all' 2>&1)
grep -q "starting one anyway after 3s: load 11.9" <<<"$out" || fail "forced start: $out"; ok
grep -q "starting two anyway after 0s" <<<"$out" || fail "the second waited again: $out"; ok
[ $(( $(date +%s) - s0 )) -lt 12 ] || fail "too slow"; ok
machine disk 12 $((32 * G)) 1.0 $((4 * G)); echo "test $G" > "$M/cache/load-peaks"
want "$(gate 0 0)" "disk 4.0 GB free, below 5.0 GB" "low disk"

# Real jobs side by side: the failure is named, statuses kept, peaks recorded.
machine run 12 $((32 * G)) 0.1
out=$(PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" TAPKVM_CACHE="$M/cache" TAPKVM_ROOT="$M" bash -c '
  source scripts/lib/load.sh; load_init; load_plan unit 3 1
  for j in a b c; do
    load_spawn unit "job-$j" "'"$T"'/$j.log" -- bash -c "echo threads=\$CARGO_BUILD_JOBS/\$RUST_TEST_THREADS; x=\$(head -c 3000000 /dev/zero | tr \"\\0\" x); sleep 1.5; [ $j != b ]"
  done
  if load_wait_all; then echo "all ok"; else echo "failed: ${LOAD_FAILED[*]}"; fi
  echo "a=$(load_status job-a) b=$(load_status job-b) c=$(load_status job-c)"' 2>"$T/run.err")
grep -q "failed: job-b" <<<"$out" || fail "failure not named: $out"; ok
grep -q "a=0 b=1 c=0" <<<"$out" || fail "statuses: $out"; ok
# Read back under set -e, as check.sh's summary does (st=$(load_status …)):
# a job that is not the last one finished, and an unknown job, must not end
# the calling script.
out=$(bash -c 'set -euo pipefail; source scripts/lib/load.sh
  LOAD_DONE=(job-a=0 job-b=1); LOAD_ELAPSED=(job-a=3 job-b=4)
  st=$(load_status job-a); el=$(load_elapsed job-a); none=$(load_status job-x)
  echo "a=$st/$el x=[$none]"' 2>&1) || fail "load_status/load_elapsed ended a set -e script: $out"; ok
want "$out" "a=0/3 x=[]" "status and time of a job that is not the last one"
grep -q "threads=" "$T/a.log" && [ "$(sed 's/.*=//' "$T/a.log")" = "5/5" ] || fail "slot threads (2 slots of 3 jobs before a record: 10.8 / 2): $(cat "$T/a.log")"; ok
grep -q "start job-a (unit): load 0.1/12" "$T/run.err" || fail "start not logged: $(cat "$T/run.err")"; ok
grep -q "hardware: 12 threads" "$T/run.err" || fail "hardware not logged"; ok
# A shell function as a job, at a lower priority than the script.
out=$(PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" TAPKVM_CACHE="$M/cache" TAPKVM_ROOT="$M" bash -c '
  source scripts/lib/load.sh; load_init 2>/dev/null; load_plan unit 1 1 2>/dev/null
  job() { echo "nice=$(ps -o ni= -p $(exec sh -c "echo \$PPID") | tr -d " ") arg=$1"; }
  load_spawn unit fn "'"$T"'/fn.log" -- job hello 2>/dev/null; load_wait_all 2>/dev/null; cat "'"$T"'/fn.log"')
want "$out" "nice=10 arg=hello" "a function runs as a job, at nice 10"
p=$(awk '$1 == "unit" { print $2 }' "$M/cache/load-peaks"); [ "${p:-0}" -gt 1000 ] || fail "peak not recorded: $(cat "$M/cache/load-peaks" 2>&1)"; ok
# A lighter run lowers the record by a fifth, a heavier one raises it at once.
PATH="$M/bin:$PATH" TAPKVM_CACHE="$M/cache" bash -c 'source scripts/lib/load.sh; echo "x 1000" > "$TAPKVM_CACHE/load-peaks"; load_record x 500; load_record y 7; load_record x 2000'
want "$(sort "$M/cache/load-peaks" | tr '\n' ' ')" "x 2000 y 7 " "records"
PATH="$M/bin:$PATH" TAPKVM_CACHE="$M/cache" bash -c 'source scripts/lib/load.sh; load_record x 1000'
want "$(awk '$1 == "x" { print $2 }' "$M/cache/load-peaks")" 1800 "a lighter run lowers by a fifth"

# The first record of a run, in a script under set -euo pipefail with no peaks
# file yet (test-distros died here with status 2 and no message).
machine first 12 $((32 * G)) 0.1
out=$(PATH="$M/bin:$PATH" TAPKVM_CACHE="$M/cache" bash -c 'set -euo pipefail; source scripts/lib/load.sh; load_record unit 4242; echo "after"' 2>&1) || fail "first record killed the script: $out"
want "$out" after "first record under set -euo pipefail"
want "$(cat "$M/cache/load-peaks")" "unit 4242" "first record written"
# 20 writers at once: every record kept, no temporary files left.
machine many 12 $((32 * G)) 0.1
PATH="$M/bin:$PATH" TAPKVM_CACHE="$M/cache" bash -c 'set -euo pipefail; source scripts/lib/load.sh
  for i in $(seq 1 20); do load_record "t$i" "$((1000 + i))" & done; wait'
want "$(wc -l < "$M/cache/load-peaks" | tr -d ' ')" 20 "20 parallel writers, 20 records"
want "$(find "$M/cache" -type f ! -name load-peaks ! -name load-peaks.lock | wc -l | tr -d ' ')" 0 "no temporary files left"
# The same without flock (macOS): the fallback lock keeps all 20 too.
machine many2 12 $((32 * G)) 0.1
PATH="$M/bin:$PATH" TAPKVM_CACHE="$M/cache" TAPKVM_NO_FLOCK=1 bash -c 'set -euo pipefail; source scripts/lib/load.sh
  for i in $(seq 1 20); do load_record "t$i" "$((1000 + i))" & done; wait'
want "$(wc -l < "$M/cache/load-peaks" | tr -d ' ')" 20 "20 writers with the fallback lock"
# 1.0.15: the fallback lock is never taken from a live holder. The gate lost
# one of the 20 records above: writer A read the owner B, B finished, C took
# the lock, A found B gone and deleted C's lock file. Here that interleaving
# is made certain: A's look at B (kill -0) is where B leaves and C takes the
# lock. A may enter only after C released it.
machine race 12 $((32 * G)) 0.1
sleep 30 & live=$!
echo "1 2147483646" > "$M/cache/load-peaks.lock.pid"   # B, about to leave
PATH="$M/bin:$PATH" TAPKVM_CACHE="$M/cache" TAPKVM_NO_FLOCK=1 LIVE=$live ORDER="$M/order" bash -c 'set -euo pipefail; source scripts/lib/load.sh
  held="$(_load_peaks).lock.pid"   # not "l": the function under test has a local variable of that name
  kill() { if [ "${2:-}" = 2147483646 ]; then echo "2 $LIVE" > "$held.c"; mv -f "$held.c" "$held"; return 1; fi; builtin kill "$@"; }
  _load_locked "$(_load_peaks)" sh -c "echo A-entered >> \"\$ORDER\""' &
ap=$!
sleep 1; echo C-released >> "$M/order"; rm -f "$M/cache/load-peaks.lock.pid"; kill "$live" 2>/dev/null || true
wait "$ap" || fail "writer A failed"
want "$(tr '\n' ' ' < "$M/order")" "C-released A-entered " "A waits for C, whose lock appeared while A looked at B"
# A lock whose owner is gone is taken over, not waited for without end.
machine dead 12 $((32 * G)) 0.1; echo "1 2147483646" > "$M/cache/load-peaks.lock.pid"
PATH="$M/bin:$PATH" TAPKVM_CACHE="$M/cache" TAPKVM_NO_FLOCK=1 bash -c 'set -euo pipefail; source scripts/lib/load.sh; load_record dead 88' & dp=$!
for _ in $(seq 40); do kill -0 "$dp" 2>/dev/null || break; sleep 0.25; done
if kill -0 "$dp" 2>/dev/null; then kill "$dp"; fail "the lock of an owner who is gone is never taken over"; fi
want "$(cat "$M/cache/load-peaks" 2>&1)" "dead 88" "written with the lock of an owner who is gone"
# A held lock is waited for, not skipped.
machine held 12 $((32 * G)) 0.1
if command -v flock >/dev/null 2>&1; then
  : > "$M/cache/load-peaks"; flock "$M/cache/load-peaks.lock" sleep 2 & hp=$!
  sleep 0.3; s0=$(date +%s)
  PATH="$M/bin:$PATH" TAPKVM_CACHE="$M/cache" bash -c 'set -euo pipefail; source scripts/lib/load.sh; load_record held 77'
  wait $hp; [ $(( $(date +%s) - s0 )) -ge 1 ] || fail "the held lock was not waited for"; ok
  want "$(cat "$M/cache/load-peaks")" "held 77" "written after the lock was released"
fi

# One heavy job at a time; light jobs run beside it.
machine lanes 12 $((32 * G)) 0.1; printf 'heavy-a %s\nheavy-b %s\nlight-c %s\n' "$G" "$G" "$G" > "$M/cache/load-peaks"
PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" TAPKVM_CACHE="$M/cache" TAPKVM_ROOT="$M" bash -c '
  set -euo pipefail; source scripts/lib/load.sh; load_init 2>/dev/null; load_plan light-x 3 1 2>/dev/null
  LOAD_LIGHT_SLOTS=1
  span() { echo "start $(date +%s.%N)"; sleep "$1"; echo "end $(date +%s.%N)"; }
  load_spawn heavy-a ha "'"$T"'/ha.log" -- span 1
  load_spawn light-c lc "'"$T"'/lc.log" -- span 1.5
  load_spawn heavy-b hb "'"$T"'/hb.log" -- span 1
  load_wait_all' 2>/dev/null
v() { awk -v k="$2" '$1 == k { print $2 }' "$T/$1.log"; }
awk -v e="$(v ha end)" -v s="$(v hb start)" 'BEGIN { exit !(s >= e) }' || fail "two heavy jobs overlapped"; ok
awk -v hs="$(v ha start)" -v he="$(v ha end)" -v ls="$(v lc start)" 'BEGIN { exit !(ls < he && ls >= hs - 0.5) }' || fail "the light job did not run beside the heavy one"; ok

# check.sh's plan (TAPKVM_CHECK_PLAN_ONLY=1): the stages' threads never add up
# to more than 90% of the machine, and at most one heavy stage runs at a time.
cplan() { # cplan THREADS [check.sh args] -> plan lines
  machine "cp$1" "$1" $((64 * G)) 0.1
  PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" TAPKVM_CACHE="$M/cache" TAPKVM_ROOT="$M" TAPKVM_CHECK_PLAN_ONLY=1 \
    scripts/check.sh "${@:2}" 2>/dev/null
}
for th in 4 12 64; do
  out=$(cplan "$th" --e2e --distros) || fail "plan-only check.sh failed on $th threads: $out"
  budget=$(( th * 9 / 10 )); [ "$budget" -ge 1 ] || budget=1
  sum=$(awk '$1 == "lane" { s += $3 } END { print s + 0 }' <<<"$out")
  heavy_lanes=$(awk '$1 == "lane" && $2 == "heavy" { n++ } END { print n + 0 }' <<<"$out")
  [ "$sum" -ge 1 ] && [ "$sum" -le "$budget" ] || fail "$th threads: lanes add up to $sum, budget $budget: $out"; ok
  [ "$heavy_lanes" -le 1 ] || fail "$th threads: $heavy_lanes heavy lanes: $out"; ok
  grep -q '^stage rust heavy' <<<"$out" || fail "$th threads: rust is not a heavy stage: $out"; ok
  grep -q '^stage shellcheck light' <<<"$out" || fail "$th threads: shellcheck is not light: $out"; ok
done
out=$(cplan 12 --jobs 1 --e2e); want "$(awk '$1 == "lane" { print $2, $3 }' <<<"$out" | tr '\n' ' ')" "heavy 12 " "--jobs 1: one lane with every thread"
# Every stage has a limit, far above what it needs. The factor makes it longer, never shorter.
want "$(awk '$1 == "stage" && $5 < 1800' <<<"$(cplan 12 --e2e --distros --codeql)")" "" "stages with no limit, or a short one"
want "$(TAPKVM_LIMIT_FACTOR=3 cplan 12 | awk '$2 == "docs" { print $5 }')" 5400 "TAPKVM_LIMIT_FACTOR=3"
for f in 0 0.5 -1 x; do
  if TAPKVM_LIMIT_FACTOR=$f cplan 12 >/dev/null; then fail "TAPKVM_LIMIT_FACTOR=$f accepted"; fi; ok
done

# A job that hangs: stopped at its limit with its child, a process whose parent has ended and
# one that ignores SIGTERM. The cleanup of the job runs. The jobs beside it go on.
cat > "$T/hang.sh" <<'S'
#!/usr/bin/env bash
# hang.sh FOLDER: writes the pid of each process there, then waits.
trap 'sleep 1; echo cleaned > "$1/cleanup"' EXIT
echo "it hangs here"
sleep 300 & echo $! > "$1/child.pid"
(sleep 301 & echo $! > "$1/orphan.pid")
bash -c 'trap "" TERM; echo $$ > "$1/deaf.pid"; while :; do sleep 1; done' deaf "$1" &
echo $$ > "$1/main.pid"
sleep 302
S
chmod +x "$T/hang.sh"
alive() { # alive FOLDER: which of the processes of hang.sh are still there (a zombie is not)
  local f
  for f in main child orphan deaf; do [ -s "$1/$f.pid" ] || echo "$f did not start"; done
  for f in "$1"/*.pid; do case "$(ps -o stat= -p "$(cat "$f")" 2>/dev/null || true)" in ''|Z*) ;; *) echo "${f##*/}" ;; esac; done
}
machine over 12 $((32 * G)) 0.1; mkdir "$T/h1"
out=$(PATH="$M/bin:$PATH" TAPKVM_LOAD_ROOT="$M" TAPKVM_CACHE="$M/cache" TAPKVM_ROOT="$M" TAPKVM_LOAD_GRACE=2 bash -c 'set -euo pipefail
  source scripts/lib/load.sh; load_init; LOAD_SLOTS=3
  load_spawn light-a hangs "$1/h.log" --threads 1 --limit 3 -- "$1/hang.sh" "$1/h1"
  load_spawn light-b good "$1/g.log" --threads 1 --limit 60 -- bash -c "sleep 6; echo end; read -r x && exit 1; exit 0"
  load_spawn light-c bad "$1/b.log" --threads 1 --limit 60 -- bash -c "exit 7"
  load_wait_all || true
  for j in hangs good bad; do echo "$j=$(load_status $j)/$(load_limited $j)"; done' _ "$T" 2>"$T/over.err" < /dev/zero) || fail "a limit ended the script: $(cat "$T/over.err")"
want "$(tr '\n' ' ' <<<"$out")" "hangs=124/3 good=0/ bad=7/ " "one job over its limit"
want "$(alive "$T/h1")" "" "processes left after the limit"
want "$(cat "$T/h1/cleanup" 2>&1)" cleaned "the EXIT trap of the job runs"
grep -q "it hangs here" "$T/h.log" || fail "the log of the job is gone: $(cat "$T/h.log")"; ok
grep -q "^TIME LIMIT: hangs did not end in 3 seconds, so it was stopped. It still ran: .*sleep" "$T/h.log" || fail "the message: $(cat "$T/h.log")"; ok
grep -q "TAPKVM_LIMIT_FACTOR=2 " "$T/h.log" || fail "the message does not name the variable: $(cat "$T/h.log")"; ok

# The same with check.sh itself, in a throwaway project with stand-ins for its tools: a stage
# that hangs, then a Ctrl-C, a closed terminal and a stop while a stage hangs.
P="$T/project"; mkdir -p "$P/scripts/lib" "$P/bin" "$P/cache/tools"; git init -q "$P"
cp scripts/lib/load.sh "$P/scripts/lib/"; cp scripts/paths.sh "$P/scripts/"
# shellcheck disable=SC2016  # the written script expands it
awk '/^    \*\) echo 1800 ;;/ { print "    docs) echo ${DOCS_LIMIT:-600} ;;" } { print }' scripts/check.sh > "$P/scripts/check.sh"
grep -q DOCS_LIMIT "$P/scripts/check.sh" || fail "no default limit found in check.sh"
for s in clean-stale.sh build-firmware.sh lib/check-attribution.sh lib/test-attribution.sh lib/check-versions.sh lib/check-ste.sh lib/check-tests.sh lib/run-tests.sh; do
  printf '#!/bin/sh\nexit 0\n' > "$P/scripts/$s"
done
echo 'GITLEAKS_VERSION="1"' > "$P/scripts/fetch-gitleaks.sh"; echo 'dist_check() { :; }' > "$P/scripts/lib/dist.sh"
# shellcheck disable=SC2016  # the written script expands it
printf '#!/bin/sh\nexec "%s" "$HANG"\n' "$T/hang.sh" > "$P/scripts/lib/check-docs.sh"
for t in cargo gitleaks-1; do printf '#!/bin/sh\nexit 0\n' > "$P/bin/$t"; done; mv "$P/bin/gitleaks-1" "$P/cache/tools/"
printf '#!/bin/sh\necho "version: 0.11.0"\n' > "$P/bin/shellcheck"
chmod +x "$P/scripts/"*.sh "$P/scripts/lib/"*.sh "$P/bin/"* "$P/cache/tools/"*
gate() { # gate FOLDER [ENV…] -> GATE: the command of check.sh --quick, with its docs stage in FOLDER
  mkdir -p "$1"
  GATE=(env -u TAPKVM_JOBS -u CARGO_TARGET_DIR PATH="$P/bin:$PATH" TAPKVM_CACHE="$P/cache" TAPKVM_LOAD_NESTED=1 TAPKVM_LOAD_GRACE=2 TMPDIR="$T" HANG="$1" "${@:2}" "$P/scripts/check.sh" --quick)
}
gate "$T/h2" DOCS_LIMIT=3
if "${GATE[@]}" > "$T/gate.log" 2>&1; then fail "a stage that hangs passed: $(cat "$T/gate.log")"; fi; ok
want "$(alive "$T/h2")" "" "processes left after the limit of a stage"
grep -q "stopped at its time limit: docs, 3 seconds" "$T/gate.log" || fail "the summary: $(cat "$T/gate.log")"; ok
grep -q "TIME LIMIT: docs did not end in 3 seconds" "$T/gate.log" || fail "the log of the stage: $(cat "$T/gate.log")"; ok
grep -q "FAILED in .*: docs.\[0m" "$T/gate.log" || fail "only docs fails: $(cat "$T/gate.log")"; ok
# As the terminal does it: the signal goes to the whole process group of the script.
i=2
for c in INT:130 HUP:129 TERM:143; do
  i=$((i + 1)); d="$T/h$i"
  # A gate that itself runs in the background can hand down an ignored SIGINT, and no shell can trap that.
  gate "$d"; set -m; perl -e '$SIG{$_} = "DEFAULT" for qw(INT HUP TERM); exec @ARGV' "${GATE[@]}" > "$d.log" 2>&1 & gp=$!; set +m
  for _ in $(seq 120); do [ ! -s "$d/main.pid" ] || break; sleep 0.25; done
  sleep 1; kill -s "${c%:*}" -- "-$gp"; rc=0; wait "$gp" || rc=$?
  want "$rc" "${c#*:}" "exit status after SIG${c%:*}"
  want "$(alive "$d")" "" "processes left after SIG${c%:*}"
  for _ in $(seq 40); do ! grep -q "interrupted, stopping: .*docs" "$d.log" || break; sleep 0.25; done   # tee writes it, a moment later
  grep -q "interrupted, stopping: .*docs" "$d.log" || fail "SIG${c%:*}: the last line does not name the stage: $(cat "$d.log")"; ok
done
want "$(ls -d "$T"/tapkvm-check.* "$T"/tapkvm-load.* 2>/dev/null || true)" "" "temporary folders left"
echo "load helper: $n checks passed"
