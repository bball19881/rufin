#!/usr/bin/env python3
"""Records what Rufin plays to the loopback sound card (snd-aloop) and compares it with files.

loopback-capture.py FILE... [--seconds 3] [--sub N]

Run it while a scripts/check.py run plays the FILEs, in that order, with bit-perfect on for the
Loopback output, unmuted (a run starts muted at zero volume). It reads what the card was opened
with, records that many seconds from the card's other side, and says when the card closed, opened
or changed format meanwhile. It then decodes the FILEs, one after the other, to the same format and
says where in them the recording begins and whether every frame after that is theirs.
A DSD file is compared as DSD where the card runs in DSD, and as DoP where the recording carries
DoP markers. Dolby and DTS arrive as IEC 61937 bursts where the output's receiver formats take them:
each burst's payload is compared with the files' frames in order, and each burst that doesn't follow
the one before by its period, as a gap or a reopened card leaves it, is listed with the pause bursts
the output told the receiver of the gap with.
"""
import argparse, pathlib, subprocess, sys, tempfile, threading, time

CARD = pathlib.Path("/proc/asound/Loopback/pcm0p")
FORMATS = {"S16_LE": ("S16LE", 2), "S24_3LE": ("S24LE", 3), "S24_LE": ("S24_32LE", 4), "S32_LE": ("S32LE", 4),
           "FLOAT_LE": ("F32LE", 4)}
DSD = {"DSD_U8": ("DSDU8", 1), "DSD_U16_LE": ("DSDU16LE", 2), "DSD_U16_BE": ("DSDU16BE", 2),
       "DSD_U32_LE": ("DSDU32LE", 4), "DSD_U32_BE": ("DSDU32BE", 4)}
# Where a sample's DoP bytes sit, lowest first, in each PCM format that holds 24 bits.
DOP = {"S24_3LE": 0, "S24_LE": 0, "S32_LE": 1}
# A burst's preamble words Pa and Pb as the card carries them, and by the data type in Pc's low five
# bits its codec and period in stereo frames.
PREAMBLE = bytes.fromhex("72f81f4e")
BURSTS = {1: ("AC-3", 1536), 21: ("E-AC-3", 6144), 11: ("DTS", 512), 12: ("DTS", 1024), 13: ("DTS", 2048)}
# The data type of a pause burst, which fills a gap between a stream's bursts.
PAUSE = 3
# A DTS-HD extension substream's sync word, in either byte order: what follows a core sent alone.
DTS_HD = (bytes.fromhex("64582025"), bytes.fromhex("58642520"))


def card(sub):
    """The substream's state, and its format and rate once it has them."""
    path = CARD / f"sub{sub}"
    status = (path / "status").read_text()
    params = dict(line.split(": ", 1) for line in (path / "hw_params").read_text().splitlines() if ": " in line)
    return (status.split()[1] if status.startswith("state:") else status.strip(),
            params.get("format"), params.get("rate", "").split(" ")[0])


def watch(sub, start, changes, done):
    """Each change of the substream while it records, in milliseconds from `start`."""
    last = None
    while not done.is_set():
        now = card(sub)
        if now != last:
            changes.append(((time.monotonic() - start) * 1000, now))
            last = now
        time.sleep(0.002)


def decoded(files, folder, caps):
    """The files decoded to `caps`, one after the other."""
    joined = b""
    for index, file in enumerate(files):
        target = pathlib.Path(folder, f"decoded{index}")
        subprocess.run(["gst-launch-1.0", "-q", "filesrc", f"location={file}", "!", "decodebin", "!",
                        "audioconvert", "dithering=none", "!", caps, "!", "filesink", f"location={target}"],
                       check=True)
        joined += target.read_bytes()
    return joined


def dsd_bytes(files, grouping, folder):
    """The files' DSD regrouped as `grouping`, interleaved, each byte's oldest bit first."""
    joined = b""
    for index, file in enumerate(files):
        target = pathlib.Path(folder, f"dsd{index}")
        subprocess.run(["gst-launch-1.0", "-q", "uridecodebin", f"uri={pathlib.Path(file).resolve().as_uri()}",
                        "caps=audio/x-dsd", "!", "dsdconvert", "!",
                        f"audio/x-dsd,format={grouping},layout=interleaved,reversed-bytes=false", "!",
                        "filesink", f"location={target}"], check=True)
        joined += target.read_bytes()
    return joined


def coded(files, folder):
    """The files' Dolby or DTS bitstream as they hold it, one after the other."""
    joined = b""
    for index, file in enumerate(files):
        target = pathlib.Path(folder, f"coded{index}")
        found = subprocess.run(["gst-launch-1.0", "-q", "uridecodebin",
                                f"uri={pathlib.Path(file).resolve().as_uri()}",
                                "caps=audio/x-ac3;audio/x-eac3;audio/x-dts", "!", "filesink",
                                f"location={target}"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        # A file without Dolby or DTS adds nothing to the bitstream.
        if found.returncode == 0:
            joined += target.read_bytes()
    return joined


def dop(dsd, channels, offset, width):
    """DSD bytes packed as DoP: two bytes of a channel a sample under an alternating marker."""
    packed = bytearray(len(dsd) // (2 * channels) * channels * width)
    for sample in range(len(dsd) // (2 * channels)):
        marker = 0xfa if sample % 2 else 0x05
        for channel in range(channels):
            at = (sample * channels + channel) * width + offset
            packed[at] = dsd[(2 * sample + 1) * channels + channel]
            packed[at + 1] = dsd[2 * sample * channels + channel]
            packed[at + 2] = marker
    return bytes(packed)


def swapped(data):
    """Each 16-bit word's two bytes the other way round."""
    turned = bytearray(len(data))
    turned[0::2], turned[1::2] = data[1::2], data[0::2]
    return bytes(turned)


def bursts(capture):
    """The recording's whole bursts: the stereo frame each starts at, its data type, its payload words
    as they arrived and its payload length in bytes."""
    found, at = [], capture.find(PREAMBLE)
    while at >= 0:
        kind = capture[at + 4] & 0x1f if at + 8 <= len(capture) else None
        if at % 4 == 0 and kind in BURSTS:
            pd = int.from_bytes(capture[at + 6:at + 8], "little")
            # E-AC-3 counts its payload in bytes, the others in bits.
            length = pd if kind == 21 else pd // 8
            end = at + 8 + length + length % 2
            if end > len(capture):
                break
            found.append((at // 4, kind, capture[at + 8:end], length))
            at = capture.find(PREAMBLE, end)
        else:
            at = capture.find(PREAMBLE, at + 1)
    return found


def pauses(capture):
    """The stereo frames the recording's pause bursts start at."""
    found, at = [], capture.find(PREAMBLE)
    while at >= 0:
        if at % 4 == 0 and at + 8 <= len(capture) and capture[at + 4] & 0x1f == PAUSE:
            found.append(at // 4)
        at = capture.find(PREAMBLE, at + 1)
    return found


def compare_bursts(found, stream, rate, paused):
    """Whether every burst follows the one before by its period and carries the files' next frames.
    `paused` are the frames pause bursts start at: a gap they fill is one the output told the receiver of."""
    name, period = BURSTS[found[0][1]]
    print(f"IEC 61937 bursts of {name}, one every {period} frames ({period / rate * 1000:.1f} ms): {len(found)}, "
          f"from {found[0][0] / rate * 1000:.1f} to {found[-1][0] / rate * 1000:.1f} ms into the recording")
    if paused:
        print(f"pause bursts: {len(paused)}, from {paused[0] / rate * 1000:.1f} to {paused[-1] / rate * 1000:.1f} ms")
    off = [(at, following - at - BURSTS[kind][1]) for (at, kind, _, _), (following, *_) in zip(found, found[1:])
           if following - at != BURSTS[kind][1]]
    for at, by in off:
        held = sum(1 for pause in paused if at < pause < at + BURSTS[found[0][1]][1] + by)
        print(f"  at {at / rate * 1000:9.1f} ms the next burst comes {abs(by)} frames ({abs(by) / rate * 1000:.1f} ms) "
              + ("late" if by > 0 else "early") + (f", after {held} pause bursts" if held else ""))
    # Dolby's payload words are big-endian; DTS's are in the order the file holds them.
    first = found[0]
    big = first[1] in (1, 21) or swapped(first[2])[:first[3]] in stream
    position, start, left_out, other, repeated = 0, None, [], 0, 0
    for at, kind, sent, length in found:
        payload = (swapped(sent) if big else sent)[:length]
        where = position if stream.startswith(payload, position) else stream.find(payload, position)
        if where < 0:
            other += 1
            continue
        if start is None:
            start = where
        elif where > position and not stream.startswith(DTS_HD, position):
            left_out.append((at, where - position))
        repeated += stream.find(payload) != where or stream.find(payload, where + 1) >= 0
        position = where + length
    if start is None:
        sys.exit("NOT the files' bitstream: no burst carries their frames")
    print(f"{len(found) - other} bursts compared, from byte {start} of the files' bitstream")
    if repeated:
        print(f"  {repeated} of them carry frames the files hold more than once, so where those sit is a guess: "
              "compare files whose frames all differ, as .local/formats/bitstream's sweeps do")
    for at, length in left_out:
        print(f"  at {at / rate * 1000:9.1f} ms {length} bytes of the files' bitstream were left out")
    if other or left_out or off:
        sys.exit(f"NOT continuous: {len(off)} bursts off their period, {other} not the files', "
                 f"{len(left_out)} after a part left out")
    print("every burst at its period, carrying the files' frames in order")


def playing(sub):
    """The (substream, parameters) Rufin has open and running, waiting a few seconds for it."""
    end = time.time() + 5
    while True:
        found = [path for path in sorted(CARD.glob("sub*"))
                 if "RUNNING" in (path / "status").read_text() and (sub is None or path.name == f"sub{sub}")]
        if len(found) == 1:
            params = dict(line.split(": ", 1) for line in (found[0] / "hw_params").read_text().splitlines())
            return int(found[0].name[3:]), params
        if found:
            sys.exit("several substreams play: " + ", ".join(path.name for path in found) + "; pick one with --sub")
        if time.time() > end:
            sys.exit("nothing plays to the loopback card: is bit-perfect on for it, and the track playing?")
        time.sleep(0.1)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("files", nargs="+", metavar="file")
    parser.add_argument("--seconds", type=int, default=3)
    parser.add_argument("--sub", type=int)
    args = parser.parse_args()
    sub, params = playing(args.sub)
    alsa, rate, channels = params["format"], params["rate"].split()[0], int(params["channels"])
    print(f"the card is open at {alsa} {rate} Hz, {channels} channels")
    if alsa not in FORMATS and alsa not in DSD:
        sys.exit(f"no comparison for {alsa} yet")
    gst, width = FORMATS.get(alsa) or DSD[alsa]
    frame = width * channels
    with tempfile.TemporaryDirectory() as folder:
        recorded = pathlib.Path(folder, "recorded")
        changes, done, start = [], threading.Event(), time.monotonic()
        watcher = threading.Thread(target=watch, args=(sub, start, changes, done))
        watcher.start()
        # A second of buffer rides out a busy machine; what the recorder still loses stops the recording,
        # so a gap in it is Rufin's.
        recording = subprocess.run(["arecord", "-q", "--fatal-errors", "-B", "1000000", "-D", f"hw:Loopback,1,{sub}",
                                    "-f", alsa, "-r", rate, "-c", str(channels), "-t", "raw", "-d", str(args.seconds),
                                    str(recorded)], stderr=subprocess.PIPE, text=True)
        done.set()
        watcher.join()
        capture = recorded.read_bytes()
        for at, (state, form, hz) in changes[1:]:
            print(f"  at {at:9.1f} ms the card is {state.lower()}" + (f" at {form} {hz} Hz" if form else ""))
        if recording.returncode:
            print(f"the recording stopped after {len(capture) / frame / int(rate):.3f} s: "
                  + (recording.stderr.strip().splitlines() or ["arecord failed"])[-1])
        if not any(capture):
            sys.exit("the recording is silent: unmute the run and set its volume to 1")
        found = bursts(capture) if alsa == "S16_LE" and channels == 2 else []
        if found:
            return compare_bursts(found, coded(args.files, folder), int(rate), pauses(capture))
        markers = alsa in DOP and set(capture[DOP[alsa] + 2::width]) <= {0x05, 0xfa}
        if alsa in DSD:
            file = dsd_bytes(args.files, gst, folder)
            print("comparing as DSD")
        elif markers and all(pathlib.Path(file).suffix.lower() in (".dsf", ".dff") for file in args.files):
            file = dop(dsd_bytes(args.files, "DSDU8", folder), channels, DOP[alsa], width)
            print("the recording carries DoP markers: comparing as DoP")
        else:
            file = decoded(args.files, folder, f"audio/x-raw,format={gst},channels={channels}")
    # A stretch from the middle of the recording finds where in the files it sits.
    middle = len(capture) // frame // 2 * frame
    at = file.find(capture[middle:middle + 400 * frame])
    while at >= 0 and at % frame:
        at = file.find(capture[middle:middle + 400 * frame], at + 1)
    if at < 0:
        sys.exit("the recording is not the files' audio: what arrived was changed, or another track played")
    start = at - middle
    first = max(0, -start)
    length = min(len(capture) - first, len(file) - start - first)
    same = capture[first:first + length] == file[start + first:start + first + length]
    print(f"{length // frame} frames compared, from frame {(start + first) // frame} of the files"
          + (f" ({first // frame} recorded frames before they begin left out)" if first else ""))
    if not same:
        differing = sum(capture[first + offset:first + offset + frame] != file[start + first + offset:start + first + offset + frame]
                        for offset in range(0, length, frame))
        # Where it first differs, and whether the files go on from there shifted, as a join that lost or
        # doubled frames leaves them.
        at = next(offset for offset in range(first, first + length, frame)
                  if capture[offset:offset + frame] != file[start + offset:start + offset + frame])
        stretch = capture[at + 10 * frame:at + 410 * frame]
        found = file.find(stretch, max(0, start + at - 100_000 * frame))
        while found >= 0 and (found - start) % frame:
            found = file.find(stretch, found + 1)
        print(f"  the first frame that differs is {at // frame / int(rate) * 1000:.1f} ms into the recording, "
              f"frame {(start + at) // frame} of the files")
        if found >= 0 and len(stretch) == 400 * frame:
            shift = (found - start - at - 10 * frame) // frame
            print(f"  from there the recording is the files' audio {abs(shift)} frames "
                  + ("further on: frames were lost" if shift > 0 else "back: frames were played twice"))
        sys.exit(f"NOT identical: {differing} frames differ")
    print("identical to the files, bit for bit")


main()
