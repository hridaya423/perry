#!/usr/bin/env bash
# Runs a command with the lab's cua-driver wrapped, so every JSON-RPC line Perry sends the driver
# and every line it answers land in $PERRY_LAB_ROOT/evidence/driver-calls.log.
# Debug builds only: a release build refuses the unpinned wrapper.
# Usage (inside session.sh): driver-log.sh <command> [args...]
set -u
root=${PERRY_LAB_ROOT:-$HOME/perry-desktop/ui-lab}
bin=${PERRY_LAB_APP:-$root/app}/resources/CuaDriver/bin
log=$root/evidence/driver-calls.log
mkdir -p "$root/evidence"
: > "$log"
mv "$bin/cua-driver" "$bin/cua-driver.real"
cat > "$bin/cua-driver" <<WRAPPER
#!/usr/bin/env python3
import subprocess, sys, threading, time
log = "$log"
lock = threading.Lock()
def note(prefix, text):
    with lock, open(log, "a") as file:
        file.write(f"== {time.strftime('%H:%M:%S')} {prefix} {text[:1500].rstrip()}\n")
child = subprocess.Popen(["$bin/cua-driver.real", *sys.argv[1:]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
note("start", " ".join(sys.argv[1:]))
def pump_in():
    for line in sys.stdin:
        note("in", line)
        try:
            child.stdin.write(line)
            child.stdin.flush()
        except OSError:
            break
    child.stdin.close()
threading.Thread(target=pump_in, daemon=True).start()
for line in child.stdout:
    note("out", line)
    sys.stdout.write(line)
    sys.stdout.flush()
code = child.wait()
note("exit", str(code))
sys.exit(code)
WRAPPER
chmod 0755 "$bin/cua-driver"
"$@"
status=$?
mv "$bin/cua-driver.real" "$bin/cua-driver"
exit "$status"
