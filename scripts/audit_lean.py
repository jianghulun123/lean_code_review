#!/usr/bin/env python3
"""Audit a Lean 4 project for proof escape hatches.

Scans .lean files (comments and strings stripped) for constructs that
weaken or void a verification claim, and checks that the toolchain is
pinned. This is a lexical audit, not a proof: it catches the common
ways a "verified" claim is quietly hollow, it does not replace
`lake build` or `#print axioms`.

Fail findings (exit 1):
  sorry, admit, native_decide, axiom declarations
Warn findings (exit 0 unless --strict):
  unsafe, partial def, opaque, @[extern], implemented_by,
  missing/unpinned lean-toolchain, no #print axioms anywhere
  (only with --require-axiom-audit)

Usage:
  audit_lean.py PATH [--json] [--strict] [--require-axiom-audit]
"""
import argparse
import json
import re
import sys
from pathlib import Path

FAIL_PATTERNS = [
    ("sorry", re.compile(r"\bsorry\b"), "incomplete proof placeholder"),
    ("admit", re.compile(r"\badmit\b"), "incomplete proof placeholder"),
    ("native_decide", re.compile(r"\bnative_decide\b"),
     "trusts compiled code instead of kernel checking"),
    ("axiom", re.compile(r"^[ \t]*axiom\b", re.M),
     "custom axiom: assumed, not proved"),
]
WARN_PATTERNS = [
    ("unsafe", re.compile(r"\bunsafe\b"),
     "unsafe code is outside kernel guarantees; needs written justification"),
    ("partial", re.compile(r"\bpartial\s+def\b"),
     "partial def: termination not proved, excluded from equational reasoning"),
    ("opaque", re.compile(r"^[ \t]*opaque\b", re.M),
     "opaque definition: behaviour assumed, not inspectable"),
    ("extern", re.compile(r"@\[extern"),
     "extern implementation: Lean model may not match linked code"),
    ("implemented_by", re.compile(r"@\[implemented_by"),
     "implemented_by: runtime code differs from proved definition"),
]


def strip_comments_and_strings(text: str) -> str:
    """Blank out -- line comments, /- -/ block comments (nested), and
    string literals, preserving line/column positions."""
    out = []
    i, n = 0, len(text)
    depth = 0
    while i < n:
        two = text[i:i + 2]
        if depth > 0:
            if two == "/-":
                depth += 1
                out.append("  ")
                i += 2
            elif two == "-/":
                depth -= 1
                out.append("  ")
                i += 2
            else:
                out.append("\n" if text[i] == "\n" else " ")
                i += 1
        elif two == "/-":
            depth = 1
            out.append("  ")
            i += 2
        elif two == "--":
            while i < n and text[i] != "\n":
                out.append(" ")
                i += 1
        elif text[i] == '"':
            out.append(" ")
            i += 1
            while i < n and text[i] != '"':
                if text[i] == "\\" and i + 1 < n:
                    out.append("  ")
                    i += 2
                else:
                    out.append("\n" if text[i] == "\n" else " ")
                    i += 1
            if i < n:
                out.append(" ")
                i += 1
        else:
            out.append(text[i])
            i += 1
    return "".join(out)


def audit(root: Path, require_axiom_audit: bool = False) -> dict:
    files = sorted(root.rglob("*.lean")) if root.is_dir() else [root]
    findings = []
    theorems = 0
    has_axiom_audit = False
    for f in files:
        raw = f.read_text(encoding="utf-8", errors="replace")
        if "#print axioms" in raw:
            has_axiom_audit = True
        code = strip_comments_and_strings(raw)
        theorems += len(re.findall(r"^[ \t]*(theorem|lemma)\b", code, re.M))
        for severity, patterns in (("fail", FAIL_PATTERNS),
                                   ("warn", WARN_PATTERNS)):
            for name, pat, why in patterns:
                for m in pat.finditer(code):
                    line = code.count("\n", 0, m.start()) + 1
                    findings.append({
                        "severity": severity, "kind": name,
                        "file": str(f), "line": line, "why": why,
                    })
    toolchain = None
    base = root if root.is_dir() else root.parent
    tc = base / "lean-toolchain"
    if tc.exists():
        toolchain = tc.read_text(encoding="utf-8").strip()
        if not re.search(r"v\d+\.\d+\.\d+", toolchain):
            findings.append({
                "severity": "warn", "kind": "toolchain-unpinned",
                "file": str(tc), "line": 1,
                "why": f"lean-toolchain '{toolchain}' is not a pinned version",
            })
    else:
        findings.append({
            "severity": "warn", "kind": "toolchain-missing",
            "file": str(base), "line": 0,
            "why": "no lean-toolchain file: proof reproducibility not pinned",
        })
    if require_axiom_audit and not has_axiom_audit:
        findings.append({
            "severity": "warn", "kind": "no-axiom-audit",
            "file": str(base), "line": 0,
            "why": "no #print axioms found: axiom dependence not audited",
        })
    findings.sort(key=lambda x: (x["severity"] != "fail", x["file"], x["line"]))
    return {
        "root": str(root),
        "files_scanned": len(files),
        "theorems_and_lemmas": theorems,
        "lean_toolchain": toolchain,
        "has_axiom_audit": has_axiom_audit,
        "fail_count": sum(1 for f in findings if f["severity"] == "fail"),
        "warn_count": sum(1 for f in findings if f["severity"] == "warn"),
        "findings": findings,
    }


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("path", type=Path)
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--strict", action="store_true",
                    help="warnings also fail the audit")
    ap.add_argument("--require-axiom-audit", action="store_true")
    args = ap.parse_args(argv)
    if not args.path.exists():
        print(f"error: {args.path} does not exist", file=sys.stderr)
        return 2
    report = audit(args.path, args.require_axiom_audit)
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(f"scanned {report['files_scanned']} .lean file(s), "
              f"{report['theorems_and_lemmas']} theorem/lemma, "
              f"toolchain: {report['lean_toolchain']}")
        for f in report["findings"]:
            print(f"[{f['severity'].upper()}] {f['kind']} "
                  f"{f['file']}:{f['line']} - {f['why']}")
        print(f"result: {report['fail_count']} fail, "
              f"{report['warn_count']} warn")
    if report["fail_count"] or (args.strict and report["warn_count"]):
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
