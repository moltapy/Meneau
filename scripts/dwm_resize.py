"""Resize both live GPU Studio windows and sample their composited client edges."""
import ctypes as c
import os
import subprocess
import time
from ctypes import wintypes as w
from pathlib import Path

from workspace_common import ROOT, require


def check():
    user = c.windll.user32
    dwm = c.windll.dwmapi
    gdi = c.windll.gdi32
    user.SetProcessDPIAware()
    user.SetWindowPos.argtypes = [w.HWND, w.HWND, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT]
    user.GetDC.restype = w.HDC
    user.ReleaseDC.argtypes = [w.HWND, w.HDC]
    user.WindowFromPoint.argtypes = [w.POINT]
    user.WindowFromPoint.restype = w.HWND
    gdi.GetPixel.argtypes = [w.HDC, c.c_int, c.c_int]
    gdi.GetPixel.restype = w.DWORD
    enabled = w.BOOL()
    require(dwm.DwmIsCompositionEnabled(c.byref(enabled)) == 0 and enabled.value, "DWM disabled")
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    subprocess.run(["cargo", "build", "--offline", "--locked", "--release",
                    "-p", "meneau", "--example", "gpu_studio"], cwd=ROOT, check=True)
    proc = subprocess.Popen([target / "release/examples/gpu_studio.exe", "--profile",
                             "--positions=100,90;1180,140"], stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, encoding="utf8")
    handles = set()

    @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    def visit(hwnd, _):
        pid = w.DWORD()
        user.GetWindowThreadProcessId(hwnd, c.byref(pid))
        if pid.value == proc.pid and user.IsWindowVisible(hwnd):
            title = c.create_unicode_buffer(160)
            user.GetWindowTextW(hwnd, title, len(title))
            if title.value.startswith("GPU Studio"):
                handles.add(hwnd)
        return True

    try:
        for _ in range(160):
            user.EnumWindows(visit, 0)
            if len(handles) == 2:
                break
            time.sleep(.1)
        require(len(handles) == 2, "two live windows required")
        time.sleep(.35)
        def left(hwnd):
            bounds = w.RECT()
            user.GetWindowRect(hwnd, c.byref(bounds))
            return bounds.left

        for index, hwnd in enumerate(sorted(handles, key=left)):
            colors = []
            for step in range(48):
                offset = abs((step % 16) - 8)
                width, height = 690 + 36 * offset, 430 + 22 * offset
                require(user.SetWindowPos(hwnd, -1, 80 + 1050 * index, 90, width, height, 0x10),
                        f"SetWindowPos {c.windll.kernel32.GetLastError()}")
                require(dwm.DwmFlush() == 0, "DwmFlush")
                rect, origin = w.RECT(), w.POINT()
                require(user.GetClientRect(hwnd, c.byref(rect)) and
                        user.ClientToScreen(hwnd, c.byref(origin)), "client rect")
                require(0 <= width - rect.right < 50 and 0 <= height - rect.bottom < 90,
                        "client size did not follow resize")
                dc = user.GetDC(None)
                try:
                    for dx, dy in [(5, 18), (20, 4), (6, 120)]:
                        point = w.POINT(origin.x + rect.right - dx, origin.y + rect.bottom - dy)
                        require(user.WindowFromPoint(point) == hwnd, f"window {index} obscured at {point.x},{point.y} step {step}")
                        rgb = gdi.GetPixel(dc, point.x, point.y)
                        require(rgb != 0xffffffff, "GetPixel")
                        colors.append(tuple(rgb >> bit & 255 for bit in (0, 8, 16)))
                finally:
                    user.ReleaseDC(None, dc)
            bright = sum(min(rgb) > 225 for rgb in colors)
            panel = sum(all(abs(a - b) <= 8 for a, b in zip(rgb, (28, 37, 51))) for rgb in colors)
            print(f"Window {index + 1}, 48 resizes, {len(colors)} pixels, {bright} white, {panel} panel")
            require(bright == 0 and panel >= len(colors) * .90, "unexpected client border")
    finally:
        for hwnd in handles:
            user.PostMessageW(hwnd, 0x10, 0, 0)
        try:
            output, _ = proc.communicate(timeout=8)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
            raise
        print(output[:1500])
    require(proc.returncode == 0 and " Dx12 DiscreteGpu" in output, "DX12 session")


if __name__ == "__main__":
    check()
