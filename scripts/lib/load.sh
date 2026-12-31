# shellcheck shell=bash
# Running heavy jobs side by side at about 90% of this machine (D142). Sourced
# by build-all.sh, test-distros.sh, check.sh and release.sh; tested with fake
# hardware by scripts/lib/test-load.sh. bash 3.2 (macOS) compatible.
#
# What it measures, every time, on the machine it runs on (nothing is fixed):
#   threads   nproc (Linux) or sysctl hw.ncpu (macOS), lowered by a cgroup CPU
#             quota (cpu.max, or cpu.cfs_quota_us) and by TAPKVM_CPU_LIMIT (a CI
#             runner's own limit, if it has one)
#   memory    MemAvailable (Linux) or vm_stat's free + inactive + speculative
#             pages (macOS), lowered by the cgroup's memory.max - memory.current
#   disk      free space on the project and cache volumes
#   load      the 1-minute load average
# Each job type's real peak memory (sum of the job's processes, or its
# container) is written to $TAPKVM_CACHE/load-peaks after every run and used
# the next time; a type with no record yet starts from a cautious guess.
#
# Use:
#   load_args "$@"; set -- "${LOAD_REST[@]}"     --jobs N, --max-load F (else automatic)
#   load_init                                    detect and log the hardware
#   load_plan TYPE COUNT [THREADS_PER_JOB]       -> LOAD_SLOTS, LOAD_SLOT_THREADS
#   load_spawn TYPE NAME LOGFILE [--container C] [--threads N] [--limit SECONDS] -- CMD…   start when it fits (background)
# Job types: heavy-* run one at a time (one heavy lane); light-* skip the load
# gate and keep to LOAD_SLOTS or, if set, LOAD_LIGHT_SLOTS beside the heavy one.
# A script run inside a job (check.sh's test stage, say) is given its share with
# TAPKVM_CPU_LIMIT and TAPKVM_LOAD_NESTED=1, so it doesn't wait for load its own
# parent run makes.
#   load_wait_all                                -> LOAD_FAILED (names), returns 1 if any failed
#   load_stop_all                                stop every job and its processes (for a trap)
# A job with --limit that runs longer is stopped with all its processes: SIGTERM, and SIGKILL
# for what is left after LOAD_GRACE seconds. Its log and LOAD_LIMITED say so, its status is 124.
# Such a job has a process group of its own, so a Ctrl-C in the terminal does not reach it: the
# script needs a trap with load_stop_all. A container is not a process of the job: a job that
# starts one removes it in an EXIT trap.
# A spawned job sees LOAD_SLOT_THREADS (also as CARGO_BUILD_JOBS and
# RUST_TEST_THREADS) and runs at a lower priority (nice 10, ionice idle-ish), so
# the desktop stays usable. Being root or already niced changes none of the sums.
#
# Settings: TAPKVM_JOBS (= --jobs; 1 is the old one-at-a-time), TAPKVM_MAX_LOAD
# (= --max-load, default 0.9), TAPKVM_LOAD_WAIT (seconds to wait for load that
# is not ours before starting one job anyway, default 120), TAPKVM_LIMIT_FACTOR (a
# whole number, each --limit is multiplied by it, default 1), TAPKVM_LOAD_GRACE and
# TAPKVM_LOAD_ROOT (seconds after SIGTERM, and a fake /, for the tests).

LOAD_ROOT="${TAPKVM_LOAD_ROOT:-}"
LOAD_JOBS="${TAPKVM_JOBS:-auto}"
LOAD_MAX="${TAPKVM_MAX_LOAD:-0.9}"
LOAD_MARGIN_KB=$((768 * 1024))         # kept free on top of a job's peak
LOAD_DISK_MIN_KB=$((5 * 1024 * 1024))  # never start a job below 5 GB free
LOAD_REST=()
LOAD_LIMIT_FACTOR="${TAPKVM_LIMIT_FACTOR:-1}"
LOAD_GRACE="${TAPKVM_LOAD_GRACE:-30}"

load_log() { printf '    [load] %s\n' "$*" >&2; }

# load_args ARGS…: takes --jobs and --max-load out, leaves the rest in LOAD_REST.
load_args() {
  LOAD_REST=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --jobs) LOAD_JOBS="${2:?--jobs N}"; shift 2 ;;
      --jobs=*) LOAD_JOBS="${1#*=}"; shift ;;
      --max-load) LOAD_MAX="${2:?--max-load F}"; shift 2 ;;
      --max-load=*) LOAD_MAX="${1#*=}"; shift ;;
      *) LOAD_REST+=("$1"); shift ;;
    esac
  done
  case "$LOAD_JOBS" in auto | [1-9] | [1-9][0-9] | [1-9][0-9][0-9]) ;; *) echo "--jobs: a number from 1, or auto (got '$LOAD_JOBS')" >&2; return 2 ;; esac
  awk -v m="$LOAD_MAX" 'BEGIN { exit !(m > 0 && m <= 1) }' || { echo "--max-load: a fraction above 0 and at most 1 (got '$LOAD_MAX')" >&2; return 2; }
  case "$LOAD_LIMIT_FACTOR" in [1-9] | [1-9][0-9]) ;; *) echo "TAPKVM_LIMIT_FACTOR: a whole number from 1 to 99 (got '$LOAD_LIMIT_FACTOR')" >&2; return 2 ;; esac
}

_load_os() { uname -s 2>/dev/null || echo Linux; }

# load_threads: usable CPU threads.
load_threads() {
  local n q p f
  if [ "$(_load_os)" = Darwin ]; then n=$(sysctl -n hw.ncpu 2>/dev/null || echo 1); else n=$(nproc 2>/dev/null || echo 1); fi
  f="$LOAD_ROOT/sys/fs/cgroup/cpu.max"
  if [ -r "$f" ] && read -r q p < "$f" && [ "$q" != max ] && [ "${p:-0}" -gt 0 ]; then
    q=$(((q + p - 1) / p)); [ "$q" -lt "$n" ] && n=$q
  elif [ -r "$LOAD_ROOT/sys/fs/cgroup/cpu/cpu.cfs_quota_us" ]; then
    q=$(cat "$LOAD_ROOT/sys/fs/cgroup/cpu/cpu.cfs_quota_us"); p=$(cat "$LOAD_ROOT/sys/fs/cgroup/cpu/cpu.cfs_period_us" 2>/dev/null || echo 100000)
    if [ "$q" -gt 0 ] 2>/dev/null && [ "$p" -gt 0 ]; then q=$(((q + p - 1) / p)); [ "$q" -lt "$n" ] && n=$q; fi
  fi
  if [ -n "${TAPKVM_CPU_LIMIT:-}" ] && [ "$TAPKVM_CPU_LIMIT" -lt "$n" ] 2>/dev/null; then n=$TAPKVM_CPU_LIMIT; fi
  [ "$n" -ge 1 ] 2>/dev/null || n=1
  echo "$n"
}

# load_mem_kb: memory available now, in kB.
load_mem_kb() {
  local kb max cur
  if [ "$(_load_os)" = Darwin ]; then
    kb=$(vm_stat 2>/dev/null | awk -v ps="$(sysctl -n hw.pagesize 2>/dev/null || echo 4096)" '
      /page size of/ { for (i = 1; i <= NF; i++) if ($i ~ /^[0-9]+$/) ps = $i }
      /Pages (free|inactive|speculative)/ { gsub(/\./, "", $NF); n += $NF }
      END { printf "%d\n", n * ps / 1024 }')
  else
    kb=$(awk '/^MemAvailable:/ { print $2 }' "$LOAD_ROOT/proc/meminfo" 2>/dev/null)
  fi
  kb=${kb:-0}
  max=$(cat "$LOAD_ROOT/sys/fs/cgroup/memory.max" 2>/dev/null || echo max)
  if [ "$max" != max ] && [ -n "$max" ]; then
    cur=$(cat "$LOAD_ROOT/sys/fs/cgroup/memory.current" 2>/dev/null || echo 0)
    max=$(((max - cur) / 1024)); [ "$max" -lt "$kb" ] && kb=$max
  fi
  [ "$kb" -ge 0 ] || kb=0
  echo "$kb"
}

# load_now: the 1-minute load average.
load_now() {
  if [ "$(_load_os)" = Darwin ]; then sysctl -n vm.loadavg 2>/dev/null | tr -d '{}' | awk '{ print $1 }'
  else awk '{ print $1 }' "$LOAD_ROOT/proc/loadavg" 2>/dev/null || echo 0; fi
}

# load_disk_kb: the smallest free space of the project and cache volumes.
load_disk_kb() {
  local min="" d k
  for d in "${TAPKVM_ROOT:-.}" "${TAPKVM_CACHE:-$HOME/.cache/tapkvm}"; do
    [ -d "$d" ] || continue
    k=$(df -Pk "$d" 2>/dev/null | awk 'NR == 2 { print $4 }')
    [ -n "$k" ] || continue
    if [ -z "$min" ] || [ "$k" -lt "$min" ]; then min=$k; fi
  done
  echo "${min:-0}"
}

_load_peaks() { echo "${TAPKVM_CACHE:-$HOME/.cache/tapkvm}/load-peaks"; }
# A first guess per job type, used until a run has measured it (kB).
_load_guess() {
  case "$1" in
    light*) echo $((256 * 1024)) ;;
    cargo-build*) echo $((4 * 1024 * 1024)) ;;
    distro*) echo $((3 * 1024 * 1024)) ;;
    test*) echo $((3 * 1024 * 1024)) ;;
    *) echo $((4 * 1024 * 1024)) ;;
  esac
}
# Every read of the peaks file tolerates its absence: these run in scripts under
# set -euo pipefail, where a failed `x=$(…)` ends the script without a word.
_load_recorded() { { awk -v t="$1" '$1 == t { print $2 }' "$(_load_peaks)" 2>/dev/null || true; } | tail -1; }
# load_peak TYPE: the recorded peak in kB, or the guess.
load_peak() { local p; p=$(_load_recorded "$1"); if [ -n "$p" ]; then echo "$p"; else _load_guess "$1"; fi; }

# _load_locked FILE CMD…: run CMD while holding FILE.lock: flock where there is
# one; elsewhere (macOS) a lock file created with O_EXCL (set -C) holding the
# owner's PID, taken over when that process is gone (_load_unlock). A holder
# removes only its own lock file.
_load_locked() {
  local l="$1.lock" rc=0 owner me=${BASHPID:-$$} mine; shift
  if [ -z "${TAPKVM_NO_FLOCK:-}" ] && command -v flock >/dev/null 2>&1; then
    ( flock -w 60 9 || exit 1; "$@" ) 9>"$l"
    return
  fi
  mine="$$ $me"
  while ! ( set -C; echo "$mine" > "$l.pid" ) 2>/dev/null; do
    owner=$(awk '{ print $2 }' "$l.pid" 2>/dev/null || true)
    if [ -n "$owner" ] && ! kill -0 "$owner" 2>/dev/null; then _load_unlock "$l" "$owner"; fi
    sleep 0.1
  done
  "$@" || rc=$?
  [ "$(cat "$l.pid" 2>/dev/null || true)" != "$mine" ] || unlink "$l.pid" 2>/dev/null || true
  return "$rc"
}
# _load_unlock LOCK OWNER: remove LOCK.pid if OWNER, who is gone, still holds it
# (1.0.15). Between reading the owner and removing the file, the owner may have
# finished and another writer taken the lock: removing by name then deleted a
# live lock and two writers wrote at once. So the owner is read again under
# LOCK.reap (O_EXCL): the file of an owner who is gone changes only by reaping,
# and reapers take turns. A reap lock older than a minute was left by a reaper
# that died, and is removed. (Its own name: as _load_reap, the function for finished jobs
# below took its place, and a lock of an owner who is gone was waited for without end.)
_load_unlock() {
  local l=$1 owner=$2
  if ! ( set -C; echo "$$" > "$l.reap" ) 2>/dev/null; then
    [ -z "$(find "$l.reap" -mmin +1 2>/dev/null || true)" ] || unlink "$l.reap" 2>/dev/null || true
    return 0
  fi
  if [ "$(awk '{ print $2 }' "$l.pid" 2>/dev/null || true)" = "$owner" ] && ! kill -0 "$owner" 2>/dev/null; then
    unlink "$l.pid" 2>/dev/null || true
  fi
  unlink "$l.reap" 2>/dev/null || true
}
# load_record TYPE KB: keep the new peak; a lower one only lowers the record by
# a fifth per run, so one light run doesn't undo what heavy runs taught. Jobs
# finishing at the same time (or two scripts) each take the lock, write a
# temporary file next to the record and move it into place.
_load_record_now() {
  local f=$1 old new tmp
  old=$({ awk -v t="$2" '$1 == t { print $2 }' "$f" 2>/dev/null || true; } | tail -1)
  new=$3
  if [ -n "$old" ] && [ "$new" -lt "$old" ]; then new=$(((old * 4 + new) / 5)); fi
  tmp=$(mktemp "$f.XXXXXX")
  { grep -v "^$2 " "$f" 2>/dev/null || true; echo "$2 $new"; } > "$tmp" && mv "$tmp" "$f"
}
load_record() {
  local f; f=$(_load_peaks); [ "$2" -gt 0 ] 2>/dev/null || return 0
  mkdir -p "$(dirname "$f")"
  _load_locked "$f" _load_record_now "$f" "$1" "$2"
}

_load_gb() { awk -v k="$1" 'BEGIN { printf "%.1f GB", k / 1048576 }'; }

LOAD_THREADS=1
load_init() {
  LOAD_THREADS=$(load_threads)
  local os; os=$(_load_os)
  load_log "hardware: $LOAD_THREADS threads$( [ "$os" = Darwin ] && echo ' (macOS)'), $(_load_gb "$(load_mem_kb)") memory free, $(_load_gb "$(load_disk_kb)") disk free, load $(load_now); target load ${LOAD_MAX} × threads; jobs: $LOAD_JOBS"
}

# load_plan TYPE COUNT [THREADS_PER_JOB]: how many jobs of TYPE at once and how
# many threads each. Memory decides how many fit (measured peak + margin);
# threads are then shared so all of them together stay near the target.
# THREADS_PER_JOB: the fewest threads one job is worth running with (default 2).
LOAD_SLOTS=1; LOAD_SLOT_THREADS=1
load_plan() {
  local type=$1 count=$2 min=${3:-2} peak mem byload bymem s budget
  [ "$count" -ge 1 ] 2>/dev/null || count=1
  peak=$(load_peak "$type"); LOAD_GUESSED=0; [ -n "$(_load_recorded "$type")" ] || LOAD_GUESSED=1
  mem=$(load_mem_kb)
  budget=$(awk -v t="$LOAD_THREADS" -v m="$LOAD_MAX" 'BEGIN { b = int(t * m); print (b < 1 ? 1 : b) }')
  byload=$((budget / min)); [ "$byload" -ge 1 ] || byload=1
  bymem=$((mem / (peak + LOAD_MARGIN_KB))); [ "$bymem" -ge 1 ] || bymem=1
  s=$byload; [ "$bymem" -lt "$s" ] && s=$bymem; [ "$count" -lt "$s" ] && s=$count
  # Nothing measured yet: half as many, until a run has shown the real peak.
  if [ "$LOAD_GUESSED" = 1 ] && [ "$s" -gt 1 ]; then s=$(((s + 1) / 2)); fi
  if [ "$LOAD_JOBS" != auto ]; then s=$LOAD_JOBS; [ "$count" -lt "$s" ] && s=$count; fi
  [ "$s" -ge 1 ] || s=1
  LOAD_SLOTS=$s
  LOAD_SLOT_THREADS=$(awk -v t="$LOAD_THREADS" -v m="$LOAD_MAX" -v s="$s" 'BEGIN { n = int(t * m / s + 0.5); print (n < 1 ? 1 : n) }')
  [ "$LOAD_JOBS" = 1 ] && LOAD_SLOT_THREADS=$LOAD_THREADS   # the old way: one job, every thread
  load_log "plan for $count × $type: $LOAD_SLOTS at once, $LOAD_SLOT_THREADS threads each (peak $(_load_gb "$peak")$( [ "$LOAD_GUESSED" = 1 ] && echo ', not measured yet: a guess'); by memory $bymem, by threads $byload)"
}

# load_fits TYPE RUNNING RESERVED_KB: 0 when one more job of TYPE may start now.
load_fits() {
  local peak mem load disk
  peak=$(load_peak "$1"); mem=$(load_mem_kb); load=$(load_now); disk=$(load_disk_kb)
  LOAD_WHY=""
  [ "$2" -lt "$LOAD_SLOTS" ] || { LOAD_WHY="all $LOAD_SLOTS slots busy"; return 1; }
  [ "$disk" -ge "$LOAD_DISK_MIN_KB" ] || { LOAD_WHY="disk $(_load_gb "$disk") free, below $(_load_gb "$LOAD_DISK_MIN_KB")"; return 1; }
  # One heavy job (type heavy-*) at a time; light jobs keep to LOAD_LIGHT_SLOTS
  # beside it, so the two add up to the plan's budget.
  if [ "${1#heavy}" != "$1" ] && [ "$(_load_running heavy)" -gt 0 ]; then LOAD_WHY="a heavy job is running"; return 1; fi
  if [ "${1#light}" != "$1" ] && [ -n "${LOAD_LIGHT_SLOTS:-}" ] && [ "$(_load_running light)" -ge "$LOAD_LIGHT_SLOTS" ]; then
    LOAD_WHY="all $LOAD_LIGHT_SLOTS light slots busy"; return 1
  fi
  [ "$2" -eq 0 ] && [ "$LOAD_JOBS" != auto ] && return 0
  # A quick one-thread check (type light-*) doesn't wait for the load.
  # Nor does a run inside a job that was already let in (TAPKVM_LOAD_NESTED=1):
  # the load it would see includes the jobs beside it in its own parent run.
  if [ "${1#light}" = "$1" ] && [ -z "${TAPKVM_LOAD_NESTED:-}" ]; then
  awk -v l="$load" -v t="$LOAD_THREADS" -v m="$LOAD_MAX" 'BEGIN { exit !(l < t * m) }' || { LOAD_WHY="load $load ≥ ${LOAD_MAX} × $LOAD_THREADS"; return 1; }
  fi
  [ $((mem - $3)) -ge $((peak + LOAD_MARGIN_KB)) ] || { LOAD_WHY="$(_load_gb $((mem - $3))) free after running jobs, a job needs $(_load_gb $((peak + LOAD_MARGIN_KB)))"; return 1; }
  return 0
}

# Running jobs (parallel arrays: bash 3.2 has no associative arrays).
LOAD_PIDS=(); LOAD_NAMES=(); LOAD_TYPES=(); LOAD_PEAKF=(); LOAD_SAMPLERS=(); LOAD_FAILED=(); LOAD_DONE=(); LOAD_T0=(); LOAD_ELAPSED=(); LOAD_LIMITS=(); LOAD_LIMITED=()
LOAD_DIR=""
_load_dir() { [ -n "$LOAD_DIR" ] || LOAD_DIR=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-load.XXXXXX"); }   # not in $(...): LOAD_DIR must stay set

# The memory a job uses now: its processes, or its container (kB).
_load_usage() { # _load_usage PID [CONTAINER]
  local kb
  kb=$(ps -A -o pid= -o ppid= -o rss= 2>/dev/null | awk -v root="$1" '
    { pp[$1] = $2; rss[$1] = $3 }
    END { for (p in pp) { q = p; while (q != "" && q != 0 && q != root) q = pp[q]; if (q == root) s += rss[p] } print s + 0 }')
  if [ -n "${2:-}" ] && command -v docker >/dev/null 2>&1; then
    local c; c=$(docker stats --no-stream --format '{{.MemUsage}}' "$2" 2>/dev/null | awk '{
      v = $1; u = v; gsub(/[0-9.]/, "", u); gsub(/[^0-9.]/, "", v)
      f = (u == "GiB") ? 1048576 : (u == "MiB") ? 1024 : (u == "KiB") ? 1 : (u == "B") ? 1 / 1024 : 1
      printf "%d\n", v * f }')
    kb=$((kb + ${c:-0}))
  fi
  echo "${kb:-0}"
}

_load_reserved() { # memory promised to running jobs beyond what they use now
  local i r=0 peak now
  for i in "${!LOAD_PIDS[@]}"; do
    [ -n "${LOAD_PIDS[$i]}" ] || continue
    peak=$(load_peak "${LOAD_TYPES[$i]}"); now=$(cat "${LOAD_PEAKF[$i]}.now" 2>/dev/null || echo 0)
    peak=${peak:-0} now=${now:-0}   # the file is empty for a moment while the job writes it
    [ "$peak" -gt "$now" ] && r=$((r + peak - now))
  done
  echo "$r"
}
_load_running() { # [PREFIX]: running jobs, or those whose type starts with PREFIX
  local i n=0
  for i in "${!LOAD_PIDS[@]}"; do
    [ -n "${LOAD_PIDS[$i]}" ] || continue
    [ -z "${1:-}" ] || [ "${LOAD_TYPES[$i]#"$1"}" != "${LOAD_TYPES[$i]}" ] || continue
    n=$((n + 1))
  done
  echo "$n"
}

# _load_tree ROOTS: the processes that belong to ROOTS now, one "pid:group" a line: a root,
# its group, and everything that descends from it. A root is a pid, or a line of an earlier
# call: then a process whose parent has ended is still found, and another process that got
# the same pid is not taken.
_load_tree() {
  { ps -A -o pid= -o ppid= -o pgid= -o stat= 2>/dev/null || true; } | awk -v roots="$(echo "$1" | tr '\n' ' ')" '
    $4 !~ /^Z/ { pp[$1] = $2; g[$1] = $3 }
    END {
      n = split(roots, r, " ")
      for (i = 1; i <= n; i++) {
        if (split(r[i], a, ":") == 1) { root[a[1]] = 1; group[a[1]] = 1 }
        else if ((a[1] in g) && g[a[1]] == a[2]) root[a[1]] = 1
      }
      for (p in pp) {
        q = p
        while (q != 0 && (q in pp) && !(q in root)) q = pp[q]
        if ((q in root) || (g[p] in group)) print p ":" g[p]
      }
    }'
}
# _load_kill PIDS: stop these and all their processes (see _load_tree). SIGCONT: a process that
# is stopped, because it asked the terminal something, gets the SIGTERM only when it goes on.
_load_kill() {
  local all=$1 now t=0 p
  now=$(_load_tree "$all")
  for p in $now; do kill -s TERM "${p%:*}" 2>/dev/null && kill -s CONT "${p%:*}" 2>/dev/null || true; done
  while [ -n "$now" ] && [ "$t" -lt $((LOAD_GRACE * 2 + 20)) ]; do
    if [ "$t" -ge $((LOAD_GRACE * 2)) ]; then
      for p in $now; do kill -s KILL "${p%:*}" 2>/dev/null || true; done
    fi
    sleep 0.5; t=$((t + 1))
    all="$all $now"; now=$(_load_tree "$all")
  done
}
# load_stop_all: every background process of this shell, with the samplers.
load_stop_all() {
  _load_kill "$(jobs -p)"
  [ -z "$LOAD_DIR" ] || rm -rf "$LOAD_DIR"; LOAD_DIR=""
}
# _load_over NAME LOG LIMIT PID: the job runs longer than its limit.
_load_over() {
  local p names
  names=$(for p in $(_load_tree "$4"); do ps -o comm= -p "${p%:*}" 2>/dev/null || true; done | sed 's|.*/||' | sort -u | tr '\n' ' ')
  _load_kill "$4"
  printf '\nTIME LIMIT: %s did not end in %s seconds, so it was stopped. It still ran: %s\nIf the computer is only slow: TAPKVM_LIMIT_FACTOR=%s makes each limit longer.\n' \
    "$1" "$3" "$names" "$((LOAD_LIMIT_FACTOR + 1))" >> "$2"
}

# load_spawn TYPE NAME LOGFILE [--container C] [--threads N] [--limit SECONDS] -- CMD…
# (--threads: this job's share instead of LOAD_SLOT_THREADS)
LOAD_FORCED=0
load_spawn() {
  local type=$1 name=$2 log=$3 container="" waited=0 dir pid peakf limit=0 threads=$LOAD_SLOT_THREADS; shift 3
  if [ "${1:-}" = --container ]; then container=$2; shift 2; fi
  if [ "${1:-}" = --threads ]; then threads=$2; shift 2; fi
  if [ "${1:-}" = --limit ]; then limit=$(($2 * LOAD_LIMIT_FACTOR)); shift 2; fi
  [ "${1:-}" = -- ] && shift
  _load_dir; dir=$LOAD_DIR
  while :; do
    _load_reap
    if load_fits "$type" "$(_load_running)" "$(_load_reserved)"; then break; fi
    # Load or memory taken by others, and none of ours running: wait a while, then start one.
    # (Once that has happened in this run, the next one doesn't wait again.)
    if [ "$(_load_running)" -eq 0 ] && { [ "$waited" -ge "${TAPKVM_LOAD_WAIT:-120}" ] || [ "${LOAD_FORCED:-0}" = 1 ]; } \
       && [ "${LOAD_WHY#disk}" = "$LOAD_WHY" ]; then
      load_log "starting $name anyway after ${waited}s: $LOAD_WHY (not our jobs)"; LOAD_FORCED=1; break
    fi
    if [ $((waited % 30)) -eq 0 ] && [ "$waited" -gt 0 ]; then load_log "waiting for $name: $LOAD_WHY"; fi
    sleep 3; waited=$((waited + 3))
  done
  load_log "start $name ($type): load $(load_now)/$LOAD_THREADS, $(_load_gb "$(load_mem_kb)") free, $(_load_running) running, $threads threads"
  peakf="$dir/$(echo "$name" | tr -c 'A-Za-z0-9._-' '_')"
  : > "$peakf"
  # A subshell lowers its own priority, then runs the job (a program or a shell function).
  if [ "$limit" = 0 ]; then
    ( _load_job "$threads" "$@" ) > "$log" 2>&1 &
    pid=$!
  else
    # set -m gives it a process group of its own. It must not read the terminal then.
    set -m
    ( set +m; _load_job "$threads" "$@" ) < /dev/null > "$log" 2>&1 &
    pid=$!
    set +m
  fi
  # The sampler: the job's peak memory and its limit, once a second. A step is at most 10 s:
  # the time that the computer slept does not count.
  ( peak=0; used=0; t=$(date +%s)
    while kill -0 "$pid" 2>/dev/null; do
      u=$(_load_usage "$pid" "$container"); echo "$u" > "$peakf.now"
      [ "$u" -gt "$peak" ] && { peak=$u; echo "$peak" > "$peakf"; }
      sleep 1
      [ "$limit" -gt 0 ] || continue
      d=$(($(date +%s) - t)); t=$((t + d))
      [ "$d" -le 10 ] || d=10
      [ "$d" -le 0 ] || used=$((used + d))
      if [ "$used" -ge "$limit" ] && kill -0 "$pid" 2>/dev/null; then
        : > "$peakf.limit"; _load_over "$name" "$log" "$limit" "$pid"
      fi
    done ) &
  LOAD_SAMPLERS+=($!)
  LOAD_T0+=("$(date +%s)")
  LOAD_PIDS+=("$pid"); LOAD_NAMES+=("$name"); LOAD_TYPES+=("$type"); LOAD_PEAKF+=("$peakf"); LOAD_LIMITS+=("$limit")
}

# The job's side of load_spawn, in its own subshell: lower priority, its thread
# share in the environment, then the command.
_load_job() {
  local me; me=$(exec sh -c 'echo $PPID')
  renice -n 10 -p "$me" >/dev/null 2>&1 || true
  if command -v ionice >/dev/null 2>&1; then ionice -c 2 -n 7 -p "$me" >/dev/null 2>&1 || true; fi
  export LOAD_SLOT_THREADS="$1" CARGO_BUILD_JOBS="$1" RUST_TEST_THREADS="$1"; shift
  "$@"
}

# Finished jobs: status kept, peak recorded.
_load_reap() {
  local i rc
  for i in "${!LOAD_PIDS[@]}"; do
    [ -n "${LOAD_PIDS[$i]}" ] || continue
    kill -0 "${LOAD_PIDS[$i]}" 2>/dev/null && continue
    rc=0; wait "${LOAD_PIDS[$i]}" || rc=$?
    wait "${LOAD_SAMPLERS[$i]}" 2>/dev/null || true
    if [ -e "${LOAD_PEAKF[$i]}.limit" ]; then rc=124; LOAD_LIMITED+=("${LOAD_NAMES[$i]}=${LOAD_LIMITS[$i]}"); fi
    load_record "${LOAD_TYPES[$i]}" "$(cat "${LOAD_PEAKF[$i]}" 2>/dev/null || echo 0)"
    LOAD_DONE+=("${LOAD_NAMES[$i]}=$rc")
    LOAD_ELAPSED+=("${LOAD_NAMES[$i]}=$(( $(date +%s) - LOAD_T0[i] ))")
    [ "$rc" = 0 ] || LOAD_FAILED+=("${LOAD_NAMES[$i]}")
    load_log "done ${LOAD_NAMES[$i]}: $( [ "$rc" = 0 ] && echo ok || echo "FAILED ($rc)"), peak $(_load_gb "$(cat "${LOAD_PEAKF[$i]}" 2>/dev/null || echo 0)")"
    LOAD_PIDS[i]=""
  done
}

# load_wait_all: wait for every job; LOAD_FAILED lists the failed ones.
load_wait_all() {
  while [ "$(_load_running)" -gt 0 ]; do _load_reap; [ "$(_load_running)" -eq 0 ] || sleep 1; done
  _load_reap
  [ -z "$LOAD_DIR" ] || rm -rf "$LOAD_DIR"; LOAD_DIR=""
  [ ${#LOAD_FAILED[@]} -eq 0 ]
}

# load_status NAME: the exit status of a finished job (empty if unknown).
load_status() { local d; for d in ${LOAD_DONE[@]+"${LOAD_DONE[@]}"}; do if [ "${d%=*}" = "$1" ]; then echo "${d##*=}"; fi; done; }

# load_limited NAME: the limit in seconds at which the job was stopped (empty if it was not).
load_limited() { local d; for d in ${LOAD_LIMITED[@]+"${LOAD_LIMITED[@]}"}; do if [ "${d%=*}" = "$1" ]; then echo "${d##*=}"; fi; done; }

# load_elapsed NAME: how many seconds a finished job ran.
load_elapsed() { local d; for d in ${LOAD_ELAPSED[@]+"${LOAD_ELAPSED[@]}"}; do if [ "${d%=*}" = "$1" ]; then echo "${d##*=}"; fi; done; }
