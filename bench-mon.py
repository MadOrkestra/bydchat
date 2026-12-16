#!/usr/bin/env python3
"""bench-mon.py — hold a bench board's serial port, watch it, drive its console.

Replaces `espflash monitor` (which needs a real TTY the sandbox does not have)
and ad-hoc scripts. Standard library only — no pyserial.

The three rules this tool exists to enforce (all learned on hardware, see
AGENTS.md §2 and the session logs under logs/):

1.  **Opening the port can reset the board.** The CH340's RTS line is wired to
    the ESP32's EN (reset); an open — or anything that touches the modem
    lines — can glitch it. Treat every fresh open as a board reset: open once,
    hold the port for the whole session, and never re-open mid-experiment. A
    second process opening the same port resets the board again and its
    reads/writes interleave unpredictably with the first holder's.

2.  **Never send into the boot sequence.** Bytes written before the firmware's
    console task attaches to UART0 are lost silently — a `help` sent 1 s after
    open gets no answer and looks like a broken console. This tool waits for
    the `console: ready` banner before sending anything. A board that is
    already up never re-prints the banner; the gate then falls back to "output
    is flowing, so it is up" — the one case it cannot tell is attaching
    mid-boot, so schedule the first command at ≥5 s there.

3.  **The port number is not the board.** /dev/ttyUSB0 and ttyUSB1 swap
    between sessions; the MAC printed on the boot line is the only truth
    (`espflash board-info --port …`).

Usage:

    bench-mon.py /dev/ttyUSB0                        # monitor for 60 s
    bench-mon.py /dev/ttyUSB0 -d 120 -o logs/x.log   # longer, explicit log file
    bench-mon.py /dev/ttyUSB0 --reset                # pulse RTS first (clean boot)
    bench-mon.py /dev/ttyUSB0 -s "5:status" -s "20:pub #bench hello"
                                                     # schedule commands:
                                                     # SECONDS:COMMAND, counted
                                                     # from console-ready

Everything the board emits is teed to the log file (default
logs/mon-<port>-<UTC>.log, git-ignored) and stdout. Sent commands are echoed
into the log as `### sent:` lines so the transcript stays self-describing.

Requires Linux (the sandbox / the dev container) for the RTS ioctl; the bench
boards are attached there. Python 3.8+.
"""

import argparse
import array
import fcntl
import os
import re
import select
import sys
import termios
import time

# Linux ioctl constants for modem-line control (termios does not expose RTS).
TIOCMGET = 0x5415
TIOCMSET = 0x5418
TIOCM_RTS = 0x004
TIOCM_DTR = 0x002

BOOT_BANNER = b"console: ready"


def log_line(msg):
    print(f"[{time.strftime('%H:%M:%S')}] {msg}", flush=True)


def get_modem(fd):
    buf = array.array("i", [0])
    fcntl.ioctl(fd, TIOCMGET, buf, True)
    return buf[0]


def set_modem(fd, flags):
    buf = array.array("i", [flags])
    fcntl.ioctl(fd, TIOCMSET, buf, True)


def open_port(path):
    """Open the serial port raw, 115200 8N1, RTS deasserted as fast as possible."""
    fd = os.open(path, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    attrs = termios.tcgetattr(fd)
    IF, OF, CF, LF, ISPEED, OSPEED, CC = range(7)
    attrs[IF] &= ~(
        termios.IGNBRK | termios.BRKINT | termios.PARMRK | termios.ISTRIP
        | termios.INLCR | termios.IGNCR | termios.ICRNL | termios.IXON
        | termios.IXOFF | termios.IXANY
    )
    attrs[OF] &= ~termios.OPOST
    attrs[CF] &= ~(termios.CSIZE | termios.PARENB | termios.CSTOPB)
    try:
        attrs[CF] &= ~termios.CRTSCTS
    except AttributeError:
        pass
    attrs[CF] |= termios.CS8 | termios.CLOCAL | termios.CREAD
    attrs[LF] &= ~(
        termios.ICANON | termios.ECHO | termios.ECHONL | termios.ISIG
        | termios.IEXTEN
    )
    attrs[ISPEED] = attrs[OSPEED] = termios.B115200
    attrs[CC][termios.VMIN] = 0
    attrs[CC][termios.VTIME] = 0
    termios.tcsetattr(fd, termios.TCSANOW, attrs)
    # RTS low immediately after open: the CH340's RTS is the board's reset, and
    # the kernel may have asserted it during open — release it before the board
    # has time to act on it.
    set_modem(fd, get_modem(fd) & ~TIOCM_RTS)
    return fd


def pulse_reset(fd):
    """Deliberately reset the board.

    The CYD's auto-download circuit: RTS asserted (TIOCM_RTS set) pulls EN low
    and HOLDS the board in reset; releasing it boots the board (measured:
    release prints `rst:0x1 (POWERON_RESET)`; RTS alone asserted with DTR low
    is what resets, DTR alone does nothing). Hold RTS ~0.3 s — a 0.1 s pulse
    is too short for the EN capacitor and the board does not reboot.
    """
    flags = get_modem(fd)
    set_modem(fd, (flags | TIOCM_RTS) & ~TIOCM_DTR)
    time.sleep(0.3)
    set_modem(fd, (flags & ~TIOCM_RTS) & ~TIOCM_DTR)
    log_line("reset: pulsed RTS (board is rebooting)")


def read_some(fd):
    """Read whatever is available; '' when the port is quiet."""
    try:
        if select.select([fd], [], [], 0.25)[0]:
            return os.read(fd, 65536)
    except BlockingIOError:
        pass
    return b""


def main():
    ap = argparse.ArgumentParser(
        description="Serial monitor + console driver for the bydchat bench boards"
    )
    ap.add_argument("port", help="serial device, e.g. /dev/ttyUSB0")
    ap.add_argument("-d", "--duration", type=float, default=60.0,
                    help="seconds to run (default 60)")
    ap.add_argument("-o", "--out", default=None,
                    help="log file (default logs/mon-<port>-<UTC>.log)")
    ap.add_argument("-s", "--send", action="append", default=[], metavar="WHEN:CMD",
                    help="command to send; WHEN is seconds after console-ready "
                         "('0:status' or just 'status'). Repeatable.")
    ap.add_argument("--boot-timeout", type=float, default=20.0,
                    help="seconds to wait for the console-ready banner (default 20)")
    ap.add_argument("--reset", action="store_true",
                    help="pulse RTS first, forcing a clean board reboot")
    args = ap.parse_args()

    fd = open_port(args.port)
    if args.reset:
        pulse_reset(fd)

    os.makedirs("logs", exist_ok=True)
    if args.out:
        path = args.out
    else:
        stamp = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
        name = os.path.basename(args.port)
        path = f"logs/mon-{name}-{stamp}.log"

    scheduled = []
    for spec in args.send:
        m = re.match(r"^(\d+(?:\.\d+)?):(.+)$", spec)
        if m:
            scheduled.append([float(m.group(1)), m.group(2), False])
        else:
            scheduled.append([0.0, spec, False])

    def out(data):
        sys.stdout.buffer.write(data)
        sys.stdout.buffer.flush()
        return data

    with open(path, "a", buffering=1) as f:
        f.write(f"=== bench-mon {args.port} "
                f"{time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())} ===\n")

        def tee(data):
            if isinstance(data, bytes):
                data = data.decode("utf-8", "replace")
            f.write(data)

        def write_line(cmd):
            ser_cmd = (cmd + "\r\n").encode()
            os.write(fd, ser_cmd)
            line = f"### sent: {cmd}\n"
            f.write(line)
            log_line(f"sent: {cmd}")

        # Boot gate: hold everything until the console is ready. Bytes sent
        # before the firmware's console task attaches are lost silently. A
        # board that is ALREADY up never re-prints the banner — if output is
        # flowing but no banner appeared, it is running and safe to drive
        # (attach-mid-boot is the one case this cannot distinguish; schedule
        # the first command at ≥5 s there).
        ready = False
        boot_buf = b""
        deadline = time.monotonic() + args.boot_timeout
        while time.monotonic() < deadline:
            data = read_some(fd)
            if data:
                boot_buf += data
                out(data)
                tee(data)
            if BOOT_BANNER in boot_buf:
                ready = True
                break
        if not ready and boot_buf:
            ready = True
            note = "already running (banner missed — attached mid-session)"
        elif not ready:
            note = "NO OUTPUT AT ALL — port/board dead?"
        else:
            note = "fresh boot"
        tee(f"### boot: console ready={ready} ({note})\n")
        log_line(f"console ready={ready} ({note})")
        if not ready and scheduled:
            log_line("WARNING: console never came up — commands will be lost")

        # Once ready, the clock starts for the scheduled commands.
        t0 = time.monotonic()
        end = t0 + args.duration
        while time.monotonic() < end:
            for job in scheduled:
                if not job[2] and time.monotonic() - t0 >= job[0]:
                    job[2] = True
                    write_line(job[1])
            data = read_some(fd)
            if data:
                out(data)
                tee(data)

    log_line(f"log: {path}")


if __name__ == "__main__":
    main()
