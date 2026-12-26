#!/usr/bin/env python3
"""全量渲染对比：hyperframes CLI 与 opencat CLI 渲染同一批项目，再算 MAE / PSNR / SSIM。

用法：
  uv run --with numpy python3 scripts/render-compare.py [--ref-root DIR] [--out DIR]
      [--only NAME] [--force] [--skip-render] [--jobs N] [--ref-mode hf|swgl]

`--ref-mode swgl` 直接用各项目 `renders/*_swgl.mp4` 作参考，不再渲染 hyperframes，
opencat 走 CPU 软腿（`OC_GPU_PIPELINE=0 OC_ANGLE_SWIFTSHADER=1`）。

输出：
  <out>/hf/<name>.mp4    hyperframes 渲染结果
  <out>/oc/<name>.mp4    opencat 渲染结果
  <out>/logs/            每个项目的渲染日志
  <out>/summary.json     逐项目指标与失败信息
"""

import argparse
import json
import math
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

import numpy as np

REPO = Path(__file__).resolve().parent.parent
HYPERFRAMES = "hyperframes@0.9.72"
if sys.platform == "win32":
    ANGLE_EGL = ("libEGL.dll",)
    ANGLE_GLES = ("libGLESv2.dll",)
    BINARY = "opencat.exe"
else:
    ANGLE_EGL = ("libEGL.dylib", "libEGL.so")
    ANGLE_GLES = ("libGLESv2.dylib", "libGLESv2.so")
    BINARY = "opencat"


def find_projects(ref_root: Path) -> list[tuple[str, Path]]:
    projects = []
    for p in sorted(ref_root.iterdir()):
        if not p.is_dir():
            continue
        if (p / "index.html").is_file():
            projects.append((p.name, p))
            continue
        for sub in sorted(p.iterdir()):
            if sub.is_dir() and (sub / "index.html").is_file():
                name = f"heygen-{sub.name}" if p.name == "heygen-apple-motion" else f"{p.name}__{sub.name}"
                projects.append((name, sub))
    return projects


def detect_angle_dir() -> str | None:
    if os.environ.get("OC_ANGLE_DIR"):
        return os.environ["OC_ANGLE_DIR"]
    candidates = [REPO / "tools/angle-linux", REPO / "tools/angle-mac"]
    cache = Path.home() / ".cache/hyperframes/chrome/chrome-headless-shell"
    if cache.is_dir():
        candidates.extend(sorted(cache.glob("*/*"), reverse=True))
    for c in candidates:
        egl = next((c / n for n in ANGLE_EGL if (c / n).is_file()), None)
        gles = next((c / n for n in ANGLE_GLES if (c / n).is_file()), None)
        if egl and gles and egl.stat().st_size > 100_000 and angle_exports_egl(egl):
            return str(c)
    return None


def angle_exports_egl(egl: Path) -> bool:
    if sys.platform != "win32":
        return True
    import ctypes

    kernel32 = ctypes.windll.kernel32
    kernel32.GetProcAddress.restype = ctypes.c_void_p
    kernel32.GetProcAddress.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
    try:
        module = ctypes.WinDLL(str(egl))
    except OSError:
        return False
    return bool(kernel32.GetProcAddress(module._handle, b"eglGetProcAddress"))


def find_swgl(proj: Path) -> Path | None:
    files = sorted((proj / "renders").glob("*_swgl.mp4"))
    return files[-1] if files else None


def render_hf(name: str, proj: Path, out: Path, log_dir: Path, timeout: int) -> dict:
    target = out / "hf" / f"{name}.mp4"
    log_path = log_dir / f"hf-{name}.log"
    cmd = [
        "npx", "--yes", HYPERFRAMES, "render", str(proj),
        "--output", str(target), "--crf", "18",
    ]
    t0 = time.monotonic()
    try:
        with open(log_path, "w") as log:
            proc = subprocess.run(cmd, cwd=proj, stdout=log, stderr=subprocess.STDOUT, timeout=timeout)
        elapsed = time.monotonic() - t0
    except subprocess.TimeoutExpired:
        return {"ok": False, "seconds": round(time.monotonic() - t0, 2), "error": f"timeout {timeout}s"}
    if proc.returncode != 0 or not target.is_file() or target.stat().st_size == 0:
        tail = tail_text(log_path)
        return {
            "ok": False,
            "seconds": round(elapsed, 2),
            "error": f"exit {proc.returncode}: {tail}",
        }
    return {"ok": True, "seconds": round(elapsed, 2), "file": str(target)}


def render_oc(
    name: str, proj: Path, out: Path, log_dir: Path, binary: Path, timeout: int, soft: bool
) -> dict:
    target = out / "oc" / f"{name}.mp4"
    log_path = log_dir / f"oc-{name}.log"
    entry = proj / "index.html"
    cmd = [str(binary), "render", str(entry), str(target), "--base-dir", str(proj)]
    env = os.environ.copy()
    if soft:
        env["OC_GPU_PIPELINE"] = env.get("OC_GPU_PIPELINE", "0")
        env["OC_ANGLE_SWIFTSHADER"] = env.get("OC_ANGLE_SWIFTSHADER", "1")
    else:
        env["OC_GPU_PIPELINE"] = env.get("OC_GPU_PIPELINE", "1")
        env["OC_ANGLE_GPU"] = env.get("OC_ANGLE_GPU", "1")
    angle_dir = detect_angle_dir()
    if angle_dir:
        env["OC_ANGLE_DIR"] = angle_dir
    t0 = time.monotonic()
    try:
        with open(log_path, "w") as log:
            proc = subprocess.run(cmd, cwd=REPO, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=timeout)
        elapsed = time.monotonic() - t0
    except subprocess.TimeoutExpired:
        return {"ok": False, "seconds": round(time.monotonic() - t0, 2), "error": f"timeout {timeout}s"}
    if proc.returncode != 0 or not target.is_file() or target.stat().st_size == 0:
        tail = tail_text(log_path)
        return {
            "ok": False,
            "seconds": round(elapsed, 2),
            "error": f"exit {proc.returncode}: {tail}",
        }
    return {"ok": True, "seconds": round(elapsed, 2), "file": str(target)}


def tail_text(path: Path, limit: int = 400) -> str:
    try:
        text = path.read_text(errors="replace").strip()
    except OSError:
        return ""
    return text[-limit:].replace("\n", " | ")


def probe_video(path: Path) -> dict:
    cmd = [
        "ffprobe", "-v", "error", "-select_streams", "v:0", "-count_packets",
        "-show_entries", "stream=width,height,r_frame_rate,nb_read_packets",
        "-of", "json", str(path),
    ]
    data = json.loads(subprocess.check_output(cmd, text=True))["streams"][0]
    num, den = data["r_frame_rate"].split("/")
    fps = float(num) / float(den)
    frames = data.get("nb_read_packets")
    if frames is None:
        raise RuntimeError(f"cannot determine frame count for {path}")
    return {
        "width": int(data["width"]),
        "height": int(data["height"]),
        "fps": fps,
        "fps_rational": data["r_frame_rate"],
        "frames": int(frames),
    }


def video_seconds(path: Path) -> float:
    cmd = ["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=duration", "-of", "csv=p=0", str(path)]
    text = subprocess.check_output(cmd, text=True).strip().splitlines()[0]
    return float(text) if text and text != "N/A" else 0.0


def stale_reference(ref_path: Path, test_path: Path) -> bool:
    ref = video_seconds(ref_path)
    test = video_seconds(test_path)
    return ref > 0 and abs(test - ref) > max(0.5, ref * 0.02)


def norm_filter(index: int, w: int, h: int, fps: str, frames: int) -> str:
    return (
        f"[{index}:v]scale={w}:{h},fps={fps},setpts=PTS-STARTPTS,"
        f"trim=end_frame={frames},setpts=PTS-STARTPTS"
    )


def compute_metrics(ref_path: Path, test_path: Path, tmp: Path) -> dict:
    ref_path = ref_path.resolve()
    test_path = test_path.resolve()
    ref = probe_video(ref_path)
    test = probe_video(test_path)
    w, h, fps = ref["width"], ref["height"], ref["fps_rational"]
    frames = min(ref["frames"], test["frames"])
    if frames <= 0:
        raise RuntimeError("empty video")
    a = norm_filter(0, w, h, fps, frames)
    b = norm_filter(1, w, h, fps, frames)

    ssim_log = tmp / "ssim.log"
    psnr_log = tmp / "psnr.log"
    for log in (ssim_log, psnr_log):
        with open(log, "w") as _:
            pass
    ssim_file = ssim_log.name
    psnr_file = psnr_log.name

    subprocess.run(
        [
            "ffmpeg", "-v", "error", "-nostdin", "-i", str(ref_path), "-i", str(test_path),
            "-filter_complex", f"{a}[a];{b}[b];[a][b]ssim=stats_file={ssim_file}",
            "-f", "null", "-",
        ],
        check=True,
        capture_output=True,
        cwd=tmp,
    )
    ssim_vals = []
    for line in ssim_log.read_text().splitlines():
        m = re.search(r"All:([0-9.]+)", line)
        if m:
            ssim_vals.append(float(m.group(1)))
    if not ssim_vals:
        raise RuntimeError("no SSIM frames")

    subprocess.run(
        [
            "ffmpeg", "-v", "error", "-nostdin", "-i", str(ref_path), "-i", str(test_path),
            "-filter_complex", f"{a}[a];{b}[b];[a][b]psnr=stats_file={psnr_file}",
            "-f", "null", "-",
        ],
        check=True,
        capture_output=True,
        cwd=tmp,
    )
    mse_vals = []
    for line in psnr_log.read_text().splitlines():
        m = re.search(r"mse_avg:([0-9.]+)", line)
        if m:
            mse_vals.append(float(m.group(1)))
    if not mse_vals:
        raise RuntimeError("no PSNR frames")
    mean_mse = sum(mse_vals) / len(mse_vals)
    psnr = 99.0 if mean_mse == 0 else 10.0 * math.log10((255.0 * 255.0) / mean_mse)

    mae_cmd = [
        "ffmpeg", "-v", "error", "-nostdin", "-i", str(ref_path), "-i", str(test_path),
        "-filter_complex",
        f"{a},format=rgb24[a];{b},format=rgb24[b];[a][b]blend=all_mode=difference,format=rgb24[out]",
        "-map", "[out]", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1",
    ]
    frame_bytes = w * h * 3
    total = 0
    got = 0
    proc = subprocess.Popen(mae_cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        while got < frames:
            buf = proc.stdout.read(frame_bytes)
            if len(buf) < frame_bytes:
                break
            total += int(np.frombuffer(buf, dtype=np.uint8).sum(dtype=np.uint64))
            got += 1
    finally:
        proc.stdout.close()
        err = proc.stderr.read()
        proc.stderr.close()
        rc = proc.wait()
    if rc != 0:
        raise RuntimeError(f"ffmpeg MAE failed: {err.decode(errors='replace')[-300:]}")
    if got == 0:
        raise RuntimeError("no MAE frames")
    mae = total / (got * frame_bytes)
    return {
        "frames": got,
        "ref": ref,
        "test": test,
        "mae": mae,
        "psnr": psnr,
        "ssim": sum(ssim_vals) / len(ssim_vals),
        "ssim_min": min(ssim_vals),
    }


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--ref-root", default="/Users/solaren/Projects/hyperframes-launches")
    ap.add_argument("--out", default=str(REPO / "out/render-compare"))
    ap.add_argument("--ref-mode", choices=("hf", "swgl"), default="hf")
    ap.add_argument("--only", action="append", default=[])
    ap.add_argument("--force", action="store_true")
    ap.add_argument("--skip-render", action="store_true")
    ap.add_argument("--timeout", type=int, default=3600)
    args = ap.parse_args()

    ref_root = Path(args.ref_root)
    out = Path(args.out)
    log_dir = out / "logs"
    for sub in ("hf", "oc", "logs", "metrics"):
        (out / sub).mkdir(parents=True, exist_ok=True)
    binary = REPO / "target/release" / BINARY
    if not binary.is_file():
        print(f"missing {binary}; run cargo build --release --bin opencat", file=sys.stderr)
        return 2
    angle_dir = detect_angle_dir()
    if not angle_dir:
        print("warning: no ANGLE directory found; WebGL projects may fail", file=sys.stderr)

    all_projects = find_projects(ref_root)
    projects = all_projects
    if args.only:
        wanted = set(args.only)
        projects = [(n, p) for n, p in projects if n in wanted]
    print(f"projects: {len(projects)}", flush=True)

    swgl = args.ref_mode == "swgl"
    results = []
    for i, (name, proj) in enumerate(projects, 1):
        oc_file = out / "oc" / f"{name}.mp4"
        entry = {"name": name, "project": str(proj)}
        ref_file = find_swgl(proj) if swgl else out / "hf" / f"{name}.mp4"
        if swgl:
            entry["ref"] = (
                {"ok": bool(ref_file), "file": str(ref_file) if ref_file else None, "swgl": True}
            )
        if not args.skip_render:
            if not swgl and (args.force or not ref_file.is_file() or ref_file.stat().st_size == 0):
                print(f"[{i}/{len(projects)}] hf {name}", flush=True)
                entry["ref"] = render_hf(name, proj, out, log_dir, args.timeout)
            elif not swgl:
                entry["ref"] = {"ok": True, "skipped": True, "file": str(ref_file)}
            if args.force or not oc_file.is_file() or oc_file.stat().st_size == 0:
                print(f"[{i}/{len(projects)}] oc {name}", flush=True)
                entry["oc"] = render_oc(name, proj, out, log_dir, binary, args.timeout, swgl)
            else:
                entry["oc"] = {"ok": True, "skipped": True, "file": str(oc_file)}
        else:
            if not swgl:
                entry["ref"] = {"ok": ref_file.is_file(), "file": str(ref_file)}
            entry["oc"] = {"ok": oc_file.is_file(), "file": str(oc_file)}

        entry["ref"]["ok"] = bool(entry["ref"].get("ok") and ref_file and ref_file.is_file() and ref_file.stat().st_size > 0)
        entry["oc"]["ok"] = bool(entry["oc"].get("ok") and oc_file.is_file() and oc_file.stat().st_size > 0)
        if entry["ref"]["ok"] and entry["oc"]["ok"]:
            try:
                if swgl and stale_reference(ref_file, oc_file):
                    entry["stale_ref"] = True
                    raise RuntimeError("composition duration differs from swgl reference")
                metrics = compute_metrics(ref_file, oc_file, out / "metrics")
                entry["metrics"] = metrics
                print(
                    f"    MAE={metrics['mae']:.4f} PSNR={metrics['psnr']:.2f} "
                    f"SSIM={metrics['ssim']:.6f} frames={metrics['frames']}",
                    flush=True,
                )
            except Exception as e:  # noqa: BLE001
                entry["metrics_error"] = str(e)
                print(f"    metrics failed: {e}", flush=True)
        results.append(entry)
        summary_path = out / "summary.json"
        merged = []
        if summary_path.is_file():
            try:
                merged = json.loads(summary_path.read_text())
            except Exception:  # noqa: BLE001
                merged = []
        by_name = {r["name"]: r for r in merged if isinstance(r, dict) and "name" in r}
        for r in results:
            by_name[r["name"]] = r
        order = [n for n, _ in all_projects]
        ordered = [by_name[n] for n in order if n in by_name]
        ordered += [r for n, r in by_name.items() if n not in order]
        summary_path.write_text(json.dumps(ordered, indent=2, ensure_ascii=False))

    ok = [r for r in results if "metrics" in r]
    print("\n--- summary ---")
    print(f"{'project':42} {'MAE':>8} {'PSNR':>8} {'SSIM':>9} {'frames':>7} {'oc_s':>8} {'fps':>7}")
    for r in results:
        if "metrics" in r:
            m = r["metrics"]
            sec = r["oc"].get("seconds") or 0.0
            fps = m["frames"] / sec if sec > 0 else 0.0
            print(
                f"{r['name']:42} {m['mae']:8.4f} {m['psnr']:8.2f} {m['ssim']:9.6f} "
                f"{m['frames']:7d} {sec:8.1f} {fps:7.2f}"
            )
        else:
            why = (
                "stale-ref" if r.get("stale_ref")
                else "ref-fail" if not r["ref"]["ok"]
                else "oc-fail" if not r["oc"]["ok"]
                else "metrics-fail"
            )
            print(f"{r['name']:42} {why}")
    if ok:
        frames = sum(r["metrics"]["frames"] for r in ok)
        seconds = sum(r["oc"].get("seconds") or 0.0 for r in ok)
        print(
            f"mean({len(ok)}): MAE={sum(r['metrics']['mae'] for r in ok)/len(ok):.4f} "
            f"PSNR={sum(r['metrics']['psnr'] for r in ok)/len(ok):.2f} "
            f"SSIM={sum(r['metrics']['ssim'] for r in ok)/len(ok):.6f} "
            f"fps={frames / seconds if seconds > 0 else 0.0:.2f}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
