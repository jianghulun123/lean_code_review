#!/usr/bin/env python3
"""Check the verification toolchain and degrade the route automatically.

Detects lean/lake/elan, Charon, Aeneas and cargo-hax, checks whether
the elan bin directory is on PATH, and states which verification
routes are actually available on this machine. Missing tools never
silently pass: the output names the degraded route and what claim is
no longer allowed (e.g. without Lean nothing may be called verified;
without Charon/Aeneas only the model + differential route remains).

Usage:
  check_toolchain.py [--need any|lean|extraction] [--json] [--strict]

Exit code is 0 unless --strict and the needed route is unavailable.
"""
import argparse
import json
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path

TOOLS = ("elan", "lean", "lake", "charon", "aeneas", "cargo")


def elan_bin_dir(env=None, system=None) -> Path:
    env = os.environ if env is None else env
    system = platform.system() if system is None else system
    home = env.get("ELAN_HOME")
    if home:
        return Path(home) / "bin"
    if system == "Windows":
        return Path(env.get("USERPROFILE", "~")).expanduser() / ".elan" / "bin"
    return Path(env.get("HOME", "~")).expanduser() / ".elan" / "bin"


def path_contains(directory: Path, env=None, system=None) -> bool:
    env = os.environ if env is None else env
    system = platform.system() if system is None else system
    sep = ";" if system == "Windows" else os.pathsep
    entries = env.get("PATH", "").split(sep)
    def norm(p):
        p = os.path.expandvars(os.path.expanduser(p.strip().strip('"')))
        if system == "Windows":
            return p.replace("\\", "/").rstrip("/").lower()
        return os.path.normpath(p)
    return norm(str(directory)) in {norm(e) for e in entries if e}


def detect(which=shutil.which, run=subprocess.run) -> dict:
    found = {}
    for tool in TOOLS:
        exe = which(tool)
        version = None
        if exe:
            try:
                out = run([exe, "--version"], capture_output=True,
                          text=True, timeout=10)
                text = (out.stdout or out.stderr or "").strip().splitlines()
                version = text[0] if text else None
            except Exception:
                version = None
        found[tool] = {"path": exe, "version": version}
    # cargo-hax is a cargo subcommand, not always a PATH binary
    found["cargo-hax"] = {"path": which("cargo-hax"), "version": None}
    return found


def decide(found: dict, system=None, elan_bin=None, elan_on_path=None) -> dict:
    """Pure route decision from detected tools. Testable without a machine."""
    system = platform.system() if system is None else system
    has_lean = bool(found.get("lean", {}).get("path"))
    has_lake = bool(found.get("lake", {}).get("path"))
    has_elan = bool(found.get("elan", {}).get("path"))
    has_extraction = bool(
        (found.get("charon", {}).get("path")
         and found.get("aeneas", {}).get("path"))
        or found.get("cargo-hax", {}).get("path"))
    hints = []
    if elan_bin is not None and elan_on_path is False:
        hints.append(
            f"elan bin 目录不在 PATH 中：{elan_bin}。"
            "新终端会找不到 lean/lake；把该目录加入用户 PATH 后重开终端，"
            "见 INSTALL_local_agent.md 的 Windows 一节。")
    if has_lean and has_extraction:
        route = "full"
        allowed = "原生 Lean、模型证明、Rust 抽取证明均可运行"
        degraded = None
    elif has_lean:
        route = "model-plus-differential"
        allowed = "原生 Lean 与模型证明可运行；生产代码靠差分测试对齐"
        degraded = ("缺少 Charon/Aeneas（或 cargo-hax）：Rust 抽取路线不可用，"
                    "自动降级为模型层证明 + 差分测试 + 对齐记录；"
                    "不得宣称生产 Rust 代码已被证明。")
        if system == "Windows":
            hints.append("hax 不支持原生 Windows，抽取路线请在 WSL 里跑；"
                         "Charon/Aeneas 也建议先在 WSL 验证版本对齐。")
    else:
        route = "no-lean"
        allowed = "只能做分诊、词法审计、property/fuzz/差分测试准备"
        degraded = ("缺少 Lean：不能运行任何证明，自动降级为差分测试路线；"
                    "在装好 elan 并验证 lean --version 之前，"
                    "不得宣称任何代码已被 Lean 验证。")
        if system == "Windows":
            hints.append("按 INSTALL_local_agent.md 的 Windows 一节装 elan，"
                         "并确认 %USERPROFILE%\\.elan\\bin 进入 PATH。")
        else:
            hints.append("按 INSTALL_local_agent.md 装 elan，并确认 "
                         "~/.elan/bin 进入 PATH（source ~/.elan/env）。")
    if has_lean and not has_lake:
        hints.append("有 lean 但缺 lake：单文件可查，项目构建与依赖管理不可用。")
    if has_lean and not has_elan:
        hints.append("有 lean 但缺 elan：工具链版本无法按 lean-toolchain 自动切换，"
                     "记录实际 lean --version 并钉死。")
    return {
        "system": system,
        "tools": found,
        "elan_bin": str(elan_bin) if elan_bin else None,
        "elan_on_path": elan_on_path,
        "route": route,
        "allowed_claim": allowed,
        "degraded": degraded,
        "hints": hints,
    }


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--need", choices=("any", "lean", "extraction"),
                    default="any")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--strict", action="store_true",
                    help="exit 1 when the needed route is unavailable")
    args = ap.parse_args(argv)
    found = detect()
    ebin = elan_bin_dir()
    report = decide(found, elan_bin=ebin,
                    elan_on_path=path_contains(ebin))
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        for name, info in report["tools"].items():
            mark = "ok " if info["path"] else "缺失"
            print(f"[{mark}] {name}: {info['path'] or '-'}"
                  + (f" ({info['version']})" if info["version"] else ""))
        print(f"elan bin: {report['elan_bin']} "
              f"(在 PATH 中: {report['elan_on_path']})")
        print(f"可用路线: {report['route']} - {report['allowed_claim']}")
        if report["degraded"]:
            print(f"降级提示: {report['degraded']}")
        for h in report["hints"]:
            print(f"提示: {h}")
    need_ok = {"any": True,
               "lean": report["route"] != "no-lean",
               "extraction": report["route"] == "full"}[args.need]
    return 1 if (args.strict and not need_ok) else 0


if __name__ == "__main__":
    raise SystemExit(main())
