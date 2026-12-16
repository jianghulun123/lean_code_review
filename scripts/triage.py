#!/usr/bin/env python3
"""Triage a module: is Lean verification worth it, and which route?

Scores Lean fit from module shape and recommends a verification route.
This is a heuristic starting point for a human decision, not a verdict:
the reasons list matters more than the number.

Usage:
  triage.py --language rust --pure --loc 200 --consequence 5 \
            --spec-clarity 4 --stability 4 [--unsafe] [--io] \
            [--concurrency] [--parser] [--json]

Scales: consequence/spec-clarity/stability are 1 (low) to 5 (high).
"""
import argparse
import json

LANGUAGES = ("lean", "rust", "c", "cpp", "python", "other")


def triage(language, pure, loc, consequence, spec_clarity, stability,
           unsafe=False, io=False, concurrency=False, parser=False):
    score = 40
    reasons = []
    if pure:
        score += 15
        reasons.append("pure logic: models cleanly as functions")
    else:
        score -= 15
        reasons.append("side effects present: model must abstract them away")
    if loc <= 300:
        score += 10
        reasons.append(f"small ({loc} LOC): proof effort stays bounded")
    elif loc <= 1500:
        reasons.append(f"medium ({loc} LOC): verify a core slice, not all of it")
    else:
        score -= 15
        reasons.append(f"large ({loc} LOC): whole-module proof rarely pays")
    score += (consequence - 3) * 8
    reasons.append(f"failure consequence {consequence}/5")
    score += (spec_clarity - 3) * 6
    if spec_clarity <= 2:
        reasons.append("spec unclear: writing the spec is the real work; "
                       "proof before spec clarity is wasted")
    score += (stability - 3) * 4
    if stability <= 2:
        reasons.append("interface unstable: proofs will churn with the code")
    if unsafe:
        score -= 20
        reasons.append("unsafe present: outside Aeneas/hax extraction subset")
    if io:
        score -= 10
        reasons.append("I/O present: verify the pure core behind the I/O shell")
    if concurrency:
        score -= 15
        reasons.append("concurrency: interleavings need model checking "
                       "(TLA+), Lean proves single-step properties")
    if parser:
        score += 5
        reasons.append("parser of untrusted input: high value, "
                       "but fuzz first - cheaper bugs live there")
    score = max(0, min(100, score))

    if concurrency and consequence >= 3:
        route = "tla-plus-first"
        route_why = ("check protocol/interleaving design with TLA+; "
                     "use Lean only for single-transition properties")
    elif language == "c" or language == "cpp":
        route = "frama-c-or-cbmc"
        route_why = ("Lean does not ingest C: Frama-C Eva/WP or CBMC for "
                     "the C itself, Lean only as a design model + "
                     "differential tests")
    elif language == "rust" and unsafe:
        route = "kani-first"
        route_why = ("Kani checks panic/overflow/UB in unsafe Rust with "
                     "test-like harnesses; Lean extraction excludes unsafe")
    elif score >= 65 and language in ("lean", "rust"):
        route = "lean" if language == "lean" else "rust-extract-to-lean"
        route_why = ("small, pure, clear spec, high consequence: "
                     "Charon+Aeneas or hax extraction, then prove in Lean"
                     if language == "rust" else
                     "write model and theorems natively in Lean")
    elif score >= 65:
        route = "lean-model-plus-differential"
        route_why = ("worth a Lean model of the design; production code "
                     "aligned by differential random testing (Cedar route)")
    elif language == "rust":
        route = "kani-or-property-tests"
        route_why = ("bounded checking / property tests first; revisit "
                     "Lean if a small pure core emerges")
    else:
        route = "tests-fuzz-lint"
        route_why = ("Lean not worth it here: unit/property tests, "
                     "fuzzing, sanitizers and static analysis first")
    return {
        "lean_fit_score": score,
        "route": route,
        "route_why": route_why,
        "reasons": reasons,
        "next_steps": [
            "write the property list before any proof",
            "fuzz/property-test first to remove cheap bugs",
            "pin toolchain versions before proving",
            "plan the audit gates: no sorry, #print axioms, mutation check",
        ],
    }


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--language", choices=LANGUAGES, required=True)
    ap.add_argument("--pure", action="store_true")
    ap.add_argument("--loc", type=int, default=500)
    ap.add_argument("--consequence", type=int, choices=range(1, 6), default=3)
    ap.add_argument("--spec-clarity", type=int, choices=range(1, 6), default=3)
    ap.add_argument("--stability", type=int, choices=range(1, 6), default=3)
    ap.add_argument("--unsafe", action="store_true")
    ap.add_argument("--io", action="store_true")
    ap.add_argument("--concurrency", action="store_true")
    ap.add_argument("--parser", action="store_true")
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args(argv)
    result = triage(args.language, args.pure, args.loc, args.consequence,
                    args.spec_clarity, args.stability, args.unsafe,
                    args.io, args.concurrency, args.parser)
    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        print(f"Lean fit: {result['lean_fit_score']}/100")
        print(f"route: {result['route']} - {result['route_why']}")
        for r in result["reasons"]:
            print(f"  - {r}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
