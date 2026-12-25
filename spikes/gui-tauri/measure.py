#!/usr/bin/env python3
"""Starts the spike and measures its memory, start time and smoothness.

    python3 measure.py [--runs N] [--screen] [--shot FILE] [case ...]

Memory is PSS (shared libraries split between the processes that use them), summed over the app and
the web engine's own processes: the method behind the old GUI's 510 MB. It runs in a virtual
display, so no window appears. --screen uses the real one, which must be awake: a sleeping screen
draws nothing, so the test never starts.
"""
import argparse, os, pathlib, signal, statistics, sys, subprocess, threading, time

HERE = pathlib.Path(__file__).parent
APP = HERE / "target/release/gui-tauri-spike"
# Loads no graphics driver: the processor draws the page.
LIGHT = {
    "__EGL_VENDOR_LIBRARY_FILENAMES": "/nonexistent",
    "GDK_GL": "disable",
    "WEBKIT_DISABLE_COMPOSITING_MODE": "1",
    "WEBKIT_DISABLE_DMABUF_RENDERER": "1",
}
settle = int(os.environ.get("SPIKE_SETTLE", "5"))
CASES = {
    "light-300": {"SPIKE_TOTAL": "300"} | LIGHT,
    "light-2000": {"SPIKE_TOTAL": "2000"} | LIGHT,
    "light-2000-js": {"SPIKE_TOTAL": "2000", "SPIKE_JS_FORMAT": "1"} | LIGHT,
    "light-full-300": {"SPIKE_MODE": "full", "SPIKE_TOTAL": "300"} | LIGHT,
    "empty": {"SPIKE_MODE": "empty"},
    "paged-2000-js": {"SPIKE_TOTAL": "2000", "SPIKE_JS_FORMAT": "1"},
    "paged-300": {"SPIKE_TOTAL": "300"},
    "paged-2000": {"SPIKE_TOTAL": "2000"},
    "empty-nohw": {"SPIKE_MODE": "empty", "SPIKE_TUNE": "nohw"},
    "full-300": {"SPIKE_MODE": "full", "SPIKE_TOTAL": "300"},
    "paged-2000-nohw": {"SPIKE_TOTAL": "2000", "SPIKE_TUNE": "nohw"},
    "paged-2000-cache": {"SPIKE_TOTAL": "2000", "SPIKE_TUNE": "cache"},
    "paged-2000-nohw-cache": {"SPIKE_TOTAL": "2000", "SPIKE_TUNE": "nohw,cache"},
}


def tree(root):
    parents = {}
    for p in pathlib.Path("/proc").glob("[0-9]*"):
        try:
            stat = (p / "stat").read_text()
            parents[int(p.name)] = int(stat[stat.rindex(")") + 2 :].split()[1])
        except OSError:
            pass
    found = [root]
    for pid in found:
        found += [c for c, parent in parents.items() if parent == pid]
    return found


def memory(root):
    """PSS in MB by process name."""
    out = {}
    for pid in tree(root):
        try:
            name = pathlib.Path(f"/proc/{pid}/comm").read_text().strip()
            rollup = pathlib.Path(f"/proc/{pid}/smaps_rollup").read_text()
        except OSError:
            continue
        pss = next(int(l.split()[1]) for l in rollup.splitlines() if l.startswith("Pss:"))
        out[name] = out.get(name, 0) + pss / 1024
    return out


def cpu(root):
    """Processor seconds used so far by the app and its helpers."""
    ticks = 0
    for pid in tree(root):
        try:
            stat = pathlib.Path(f"/proc/{pid}/stat").read_text()
            ticks += sum(int(t) for t in stat[stat.rindex(")") + 2 :].split()[11:13])
        except OSError:
            pass
    return ticks / os.sysconf("SC_CLK_TCK")


def mappings(root, top=14):
    """The files behind the memory, largest first, for each process."""
    for pid in tree(root):
        sizes, name = {}, ""
        try:
            comm = pathlib.Path(f"/proc/{pid}/comm").read_text().strip()
            for line in pathlib.Path(f"/proc/{pid}/smaps").read_text().splitlines():
                parts = line.split()
                if "-" in parts[0] and not parts[0].endswith(":"):
                    name = pathlib.Path(parts[5]).name if len(parts) > 5 else "(heap and other private memory)"
                elif parts[0] == "Pss:":
                    sizes[name] = sizes.get(name, 0) + int(parts[1]) / 1024
        except OSError:
            continue
        print(f"  {comm}: " + ", ".join(f"{n} {v:.0f}" for n, v in sorted(sizes.items(), key=lambda x: -x[1])[:top]))


def run(case, env, shot, maps=False):
    app = subprocess.Popen([APP], env=env | CASES[case], stderr=subprocess.PIPE, text=True)
    signal.signal(signal.SIGTERM, lambda *_: (app.kill(), sys.exit("stopped")))
    marks, samples = [], {}
    kill = threading.Timer(230, app.kill)
    kill.start()
    peak = [0.0]

    def watch():
        while app.poll() is None:
            peak[0] = max(peak[0], sum(memory(app.pid).values()))
            time.sleep(0.5)

    threading.Thread(target=watch, daemon=True).start()
    for line in app.stderr:
        if not line.startswith("MARK"):
            continue
        _, ms, name = line.strip().split(" ", 2)
        marks.append((name, int(ms), cpu(app.pid)))
        if name in ("ready", "scrolled"):
            time.sleep(settle - 2)
            samples[name] = memory(app.pid)
            if maps:
                mappings(app.pid)
            if shot and name == "ready":
                from PIL import ImageGrab  # only for --shot
                ImageGrab.grab(xdisplay=env["DISPLAY"]).save(shot)
        if name == "end":
            break
    app.terminate()
    app.wait()
    kill.cancel()
    return marks, samples, peak[0]


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--runs", type=int, default=1)
    args.add_argument("--screen", action="store_true")
    args.add_argument("--quick", action="store_true", help="no scrolling")
    args.add_argument("--maps", action="store_true", help="show what the memory is")
    args.add_argument("--shot")
    args.add_argument("cases", nargs="*", default=list(CASES))
    args = args.parse_args()
    env, server = dict(os.environ), None
    if args.quick:
        env["SPIKE_QUICK"] = "1"
    if not args.screen:
        display = f":{os.getpid() % 5000 + 100}"
        server = subprocess.Popen(["Xvfb", display, "-screen", "0", "1440x900x24"], stderr=subprocess.DEVNULL)
        time.sleep(1)
        env |= {"DISPLAY": display, "GDK_BACKEND": "x11"}
        env.pop("WAYLAND_DISPLAY", None)
    try:
        for case in args.cases:
            totals = {}
            for _ in range(args.runs):
                marks, samples, peak = run(case, env, args.shot, args.maps)
                for stage, parts in samples.items():
                    totals.setdefault(stage, []).append(sum(parts.values()))
                    detail = ", ".join(f"{n} {v:.0f}" for n, v in sorted(parts.items(), key=lambda x: -x[1]))
                    print(f"{case:22} {stage:9} {sum(parts.values()):4.0f} MB  ({detail})", flush=True)
                print(f"{'':22} peak {peak:.0f} MB; " + "; ".join(f"{n} at {ms / 1000:.1f} s, cpu {c:.1f} s" for n, ms, c in marks), flush=True)
            if args.runs > 1:
                print(f"{case:22} median " + ", ".join(f"{s} {statistics.median(v):.0f} MB" for s, v in totals.items()), flush=True)
    finally:
        if server:
            server.terminate()


main()
