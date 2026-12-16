#!/usr/bin/env python3
"""Tests for audit_lean.py and triage.py. Run: python3 -m pytest tests/
or plain: python3 tests/test_lean_code_review.py"""
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "scripts"))
import audit_lean
import check_toolchain
import triage


def make_project(files: dict) -> Path:
    d = Path(tempfile.mkdtemp())
    for name, content in files.items():
        p = d / name
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(content, encoding="utf-8")
    return d


CLEAN = """
theorem add_zero (n : Nat) : n + 0 = n := by simp
#print axioms add_zero
"""

def test_clean_project_passes():
    d = make_project({"Main.lean": CLEAN,
                      "lean-toolchain": "leanprover/lean4:v4.36.0\n"})
    r = audit_lean.audit(d, require_axiom_audit=True)
    assert r["fail_count"] == 0 and r["warn_count"] == 0, r
    assert r["theorems_and_lemmas"] == 1
    assert r["has_axiom_audit"]


def test_sorry_in_comment_and_string_ignored():
    src = '-- this mentions sorry\n/- admit too -/\ndef s : String := "sorry"\n' + CLEAN
    d = make_project({"Main.lean": src,
                      "lean-toolchain": "leanprover/lean4:v4.36.0\n"})
    r = audit_lean.audit(d)
    assert r["fail_count"] == 0, r["findings"]


def test_escape_hatches_fail():
    src = """
theorem a : True := by sorry
theorem b : 1 = 1 := by native_decide
axiom magic : False
"""
    d = make_project({"Main.lean": src,
                      "lean-toolchain": "leanprover/lean4:v4.36.0\n"})
    r = audit_lean.audit(d)
    kinds = {f["kind"] for f in r["findings"] if f["severity"] == "fail"}
    assert kinds == {"sorry", "native_decide", "axiom"}, kinds


def test_warn_constructs_and_unpinned_toolchain():
    src = "partial def loop : Nat := loop\nunsafe def x : Nat := 1\n"
    d = make_project({"Main.lean": src, "lean-toolchain": "stable\n"})
    r = audit_lean.audit(d, require_axiom_audit=True)
    kinds = {f["kind"] for f in r["findings"]}
    assert {"partial", "unsafe", "toolchain-unpinned",
            "no-axiom-audit"} <= kinds, kinds
    assert r["fail_count"] == 0


def test_example_project_is_clean():
    example = (Path(__file__).resolve().parent.parent
               / "examples" / "tcp-frame")
    r = audit_lean.audit(example, require_axiom_audit=True)
    assert r["fail_count"] == 0, r["findings"]
    assert r["theorems_and_lemmas"] >= 4


def test_triage_routes():
    # small pure high-consequence Rust core -> extraction to Lean
    r = triage.triage("rust", pure=True, loc=200, consequence=5,
                      spec_clarity=4, stability=4, parser=True)
    assert r["route"] == "rust-extract-to-lean", r
    # unsafe Rust -> Kani first
    r = triage.triage("rust", pure=False, loc=800, consequence=4,
                      spec_clarity=3, stability=3, unsafe=True)
    assert r["route"] == "kani-first", r
    # C -> Frama-C/CBMC, never direct Lean
    r = triage.triage("c", pure=True, loc=200, consequence=5,
                      spec_clarity=5, stability=5)
    assert r["route"] == "frama-c-or-cbmc", r
    # concurrency design -> TLA+ first
    r = triage.triage("rust", pure=True, loc=300, consequence=5,
                      spec_clarity=4, stability=4, concurrency=True)
    assert r["route"] == "tla-plus-first", r
    # large unstable low-consequence app code -> no Lean
    r = triage.triage("python", pure=False, loc=20000, consequence=1,
                      spec_clarity=1, stability=1, io=True)
    assert r["route"] == "tests-fuzz-lint", r
    assert r["lean_fit_score"] < 35


def _found(**tools):
    return {t: {"path": (f"/usr/bin/{t}" if tools.get(t) else None),
                "version": None}
            for t in ("elan", "lean", "lake", "charon", "aeneas",
                      "cargo", "cargo-hax")}


def test_toolchain_degradation():
    # full toolchain
    r = check_toolchain.decide(_found(elan=1, lean=1, lake=1,
                                      charon=1, aeneas=1), system="Linux")
    assert r["route"] == "full" and r["degraded"] is None, r
    # lean without extraction -> model + differential, claim restricted
    r = check_toolchain.decide(_found(elan=1, lean=1, lake=1),
                               system="Windows")
    assert r["route"] == "model-plus-differential", r
    assert "不得宣称生产 Rust 代码已被证明" in r["degraded"]
    assert any("WSL" in h for h in r["hints"]), r["hints"]
    # cargo-hax alone also enables extraction
    r = check_toolchain.decide(_found(elan=1, lean=1, lake=1,
                                      **{"cargo-hax": 1}), system="Linux")
    assert r["route"] == "full", r
    # no lean -> no verified claim allowed
    r = check_toolchain.decide(_found(), system="Windows")
    assert r["route"] == "no-lean", r
    assert "不得宣称任何代码已被 Lean 验证" in r["degraded"]
    assert any(".elan" in h for h in r["hints"]), r["hints"]


def test_elan_path_check():
    from pathlib import Path
    win_bin = Path(r"C:\Users\jian\.elan\bin")
    env = {"PATH": r"C:\Windows;C:\Users\jian\.elan\bin",
           "USERPROFILE": r"C:\Users\jian"}
    assert check_toolchain.path_contains(win_bin, env=env, system="Windows")
    env2 = {"PATH": r"C:\Windows", "USERPROFILE": r"C:\Users\jian"}
    assert not check_toolchain.path_contains(win_bin, env=env2,
                                             system="Windows")
    r = check_toolchain.decide(_found(lean=1, lake=1), system="Windows",
                               elan_bin=win_bin, elan_on_path=False)
    assert any("不在 PATH" in h for h in r["hints"]), r["hints"]


if __name__ == "__main__":
    for name, fn in sorted(globals().items()):
        if name.startswith("test_"):
            fn()
            print(f"ok {name}")
    print("all tests passed")
