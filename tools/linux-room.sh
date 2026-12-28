# shellcheck shell=bash
# Read by scripts that run inside tools/linux-session.sh. Makes a simulated room:
# what the "loudspeaker" plays reaches the "microphone" with reverberation. To say
# something, play it with: pw-play --target room <file>
# ECHO: how loud the loudspeaker arrives (1 is as loud as it is played).
cd "$UPDRAFT_LAB" || exit 1
# A small room: the direct sound, and echoes that die away within 0.25 s.
python3 -I - "${ECHO:-0.5}" <<"PY"
import math, random, struct, sys, wave
random.seed(1)
level, rate = float(sys.argv[1]), 48000
ir = [0.0] * (rate // 4)
for i in range(144, len(ir)):
    ir[i] = random.gauss(0, 1) * 0.02 * math.exp(-i / (rate * 0.05))
ir[144] = 1.0
with wave.open("room.wav", "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(rate)
    w.writeframes(b"".join(struct.pack("<h", int(max(-1, min(1, s * level)) * 32767)) for s in ir))
PY
cat >room.conf <<CONF
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert, support.* = support/libspa-support }
context.modules = [
  { name = libpipewire-module-protocol-native } { name = libpipewire-module-client-node }
  { name = libpipewire-module-adapter }
  { name = libpipewire-module-filter-chain args = {
      filter.graph = { nodes = [ { type = builtin name = room label = convolver
          config = { filename = "$UPDRAFT_LAB/room.wav" } } ] }
      audio.channels = 1 audio.position = [ MONO ]
      capture.props = { node.name = air.in target.object = speaker stream.capture.sink = true }
      playback.props = { node.name = air.out target.object = room } } }
  { name = libpipewire-module-loopback args = {
      audio.channels = 1 audio.position = [ MONO ]
      capture.props = { node.name = mic.in target.object = room stream.capture.sink = true }
      playback.props = { node.name = mic media.class = Audio/Source node.description = "Test microphone" } } }
]
CONF
for sink in speaker room; do
    pw-cli create-node adapter "{ factory.name=support.null-audio-sink node.name=$sink media.class=Audio/Sink object.linger=true audio.position=[MONO] audio.rate=48000 monitor.channel-volumes=true }" >/dev/null 2>&1
done
sleep 0.4
pipewire -c "$UPDRAFT_LAB/room.conf" >room.log 2>&1 & air=$!
trap 'kill "$air" 2>/dev/null' EXIT
trap 'exit 1' TERM HUP
sleep 1
pw-metadata 0 default.configured.audio.sink "{ \"name\": \"speaker\" }" Spa:String:JSON >/dev/null
pw-metadata 0 default.configured.audio.source "{ \"name\": \"mic\" }" Spa:String:JSON >/dev/null
pw-metadata 0 default.audio.sink "{ \"name\": \"speaker\" }" Spa:String:JSON >/dev/null
pw-metadata 0 default.audio.source "{ \"name\": \"mic\" }" Spa:String:JSON >/dev/null
sleep 0.3
