#!/usr/bin/env bash
# Starts a PulseAudio server with a null sink whose monitor is the default source, so Perry's real
# cpal capture reads what the lab plays into lab_sink, and a second null sink, lab_speaker, as the
# default output, so Perry's own speech never reaches its microphone. Usage: audio.sh <command> [args...]
set -u
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/tmp/runtime-$(id -u)}
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
pulseaudio --daemonize=yes --exit-idle-time=-1 --disallow-exit --log-target=file:/root/ui-lab/evidence/pulseaudio.log 2>/dev/null
for _ in $(seq 1 50); do pactl info > /dev/null 2>&1 && break; sleep 0.1; done
pactl load-module module-null-sink sink_name=lab_sink sink_properties=device.description=Lab_Microphone > /dev/null
pactl set-default-source lab_sink.monitor
pactl load-module module-null-sink sink_name=lab_speaker sink_properties=device.description=Lab_Speaker > /dev/null
pactl set-default-sink lab_speaker
export PERRY_LAB_PULSE=1 PULSE_SERVER=unix:$XDG_RUNTIME_DIR/pulse/native
"$@"
status=$?
pulseaudio --kill 2>/dev/null
exit "$status"
