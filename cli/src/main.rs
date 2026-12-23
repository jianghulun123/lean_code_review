//! lean-review: zero-dependency Rust CLI for the lean_code_review skill.
//!
//! Purpose: run the review workflow on machines WITHOUT a Lean toolchain.
//! It never claims a proof it did not run. Missing tools degrade the
//! route explicitly:
//!   no Lean            -> triage + lexical audit + differential prep only
//!   Lean, no Charon    -> model proof + differential tests + alignment
//!   Lean + extraction  -> full route (build/axiom audit still required)
//!
//! Commands: doctor | triage | audit | review | help
//! The Python scripts in ../scripts remain the reference implementation;
//! this binary mirrors their semantics so results agree.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{exit, Command};

mod gates;
mod setup;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const COMMANDS: &[(&str, &str)] = &[
    ("doctor", "检查工具链并给出自动降级路线（缺 Lean/Charon 时明说能宣称什么）"),
    ("triage", "模块分诊：Lean 值不值得上、走哪条路线"),
    ("audit", "词法审计 Lean 项目：sorry/admit/native_decide/自加 axiom 等逃生口"),
    ("review", "一键审查：doctor + audit + 结论与允许宣称，可生成报告骨架"),
    ("gates", "真跑审计门：构建证明、公理审计、变异查规格、抽取、差分执行"),
    ("setup", "一键补齐工具链：自动装官方 elan + 钉死版本 Lean（--yes 才执行）"),
    ("help", "显示帮助；help <命令> 看详情"),
];

// ---------- small helpers ----------

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn jstr(s: &str) -> String {
    format!("\"{}\"", json_escape(s))
}

fn jopt(o: &Option<String>) -> String {
    match o {
        Some(s) => jstr(s),
        None => "null".to_string(),
    }
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur.push((prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost));
        }
        prev = cur;
    }
    prev[b.len()]
}

fn suggest(input: &str) -> Option<&'static str> {
    COMMANDS
        .iter()
        .map(|(name, _)| (*name, edit_distance(input, name)))
        .filter(|(_, d)| *d <= 2)
        .min_by_key(|(_, d)| *d)
        .map(|(name, _)| name)
}

// ---------- toolchain doctor (mirrors scripts/check_toolchain.py) ----------

#[derive(Clone, Default)]
struct ToolInfo {
    path: Option<String>,
    version: Option<String>,
}

fn which(tool: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) {
        env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".to_string())
            .split(';')
            .map(|s| s.to_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in env::split_paths(&path_var) {
        for ext in &exts {
            let cand = dir.join(format!("{tool}{ext}"));
            if cand.is_file() {
                return Some(cand);
            }
        }
        let plain = dir.join(tool);
        if plain.is_file() {
            return Some(plain);
        }
    }
    None
}

fn tool_version(exe: &Path) -> Option<String> {
    let out = Command::new(exe).arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let text = if text.trim().is_empty() {
        String::from_utf8_lossy(&out.stderr).to_string()
    } else {
        text.to_string()
    };
    text.lines().next().map(|l| l.trim().to_string())
}

fn detect_tools() -> Vec<(&'static str, ToolInfo)> {
    ["elan", "lean", "lake", "charon", "aeneas", "cargo", "cargo-hax"]
        .iter()
        .map(|name| {
            let p = which(name);
            let version = p.as_deref().and_then(tool_version);
            (
                *name,
                ToolInfo {
                    path: p.map(|x| x.display().to_string()),
                    version,
                },
            )
        })
        .collect()
}

fn elan_bin_dir() -> PathBuf {
    if let Ok(home) = env::var("ELAN_HOME") {
        return PathBuf::from(home).join("bin");
    }
    if cfg!(windows) {
        let profile = env::var("USERPROFILE").unwrap_or_else(|_| "~".into());
        PathBuf::from(profile).join(".elan").join("bin")
    } else {
        let home = env::var("HOME").unwrap_or_else(|_| "~".into());
        PathBuf::from(home).join(".elan").join("bin")
    }
}

fn path_contains(dir: &Path) -> bool {
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    let norm = |p: &Path| -> String {
        let s = p.display().to_string();
        if cfg!(windows) {
            s.replace('\\', "/").trim_end_matches('/').to_lowercase()
        } else {
            s.trim_end_matches('/').to_string()
        }
    };
    let target = norm(dir);
    env::split_paths(&path_var).any(|e| norm(&e) == target)
}

struct DoctorReport {
    tools: Vec<(&'static str, ToolInfo)>,
    elan_bin: String,
    elan_on_path: bool,
    route: &'static str,
    allowed_claim: &'static str,
    degraded: Option<String>,
    hints: Vec<String>,
}

fn has(tools: &[(&str, ToolInfo)], name: &str) -> bool {
    tools.iter().any(|(n, t)| *n == name && t.path.is_some())
}

/// Pure route decision, mirrors check_toolchain.decide.
fn decide(tools: &[(&'static str, ToolInfo)], windows: bool, elan_bin: &Path, on_path: bool) -> DoctorReport {
    let has_lean = has(tools, "lean");
    let has_lake = has(tools, "lake");
    let has_elan = has(tools, "elan");
    let has_extraction = (has(tools, "charon") && has(tools, "aeneas")) || has(tools, "cargo-hax");
    let mut hints = Vec::new();
    if !on_path {
        hints.push(format!(
            "elan bin 目录不在 PATH 中：{}。新终端会找不到 lean/lake；把该目录加入用户 PATH 后重开终端，见 INSTALL_local_agent.md 的 Windows 一节。",
            elan_bin.display()
        ));
    }
    let (route, allowed_claim, degraded) = if has_lean && has_extraction {
        ("full", "原生 Lean、模型证明、Rust 抽取证明均可运行", None)
    } else if has_lean {
        if windows {
            hints.push("hax 不支持原生 Windows，抽取路线请在 WSL 里跑；Charon/Aeneas 也建议先在 WSL 验证版本对齐。".into());
        }
        (
            "model-plus-differential",
            "原生 Lean 与模型证明可运行；生产代码靠差分测试对齐",
            Some("缺少 Charon/Aeneas（或 cargo-hax）：Rust 抽取路线不可用，自动降级为模型层证明 + 差分测试 + 对齐记录；不得宣称生产 Rust 代码已被证明。".into()),
        )
    } else {
        if windows {
            hints.push("按 INSTALL_local_agent.md 的 Windows 一节装 elan，并确认 %USERPROFILE%\\.elan\\bin 进入 PATH。".into());
        } else {
            hints.push("按 INSTALL_local_agent.md 装 elan，并确认 ~/.elan/bin 进入 PATH（source ~/.elan/env）。".into());
        }
        (
            "no-lean",
            "只能做分诊、词法审计、property/fuzz/差分测试准备",
            Some("缺少 Lean：不能运行任何证明，自动降级为差分测试路线；在装好 elan 并验证 lean --version 之前，不得宣称任何代码已被 Lean 验证。".into()),
        )
    };
    if has_lean && !has_lake {
        hints.push("有 lean 但缺 lake：单文件可查，项目构建与依赖管理不可用。".into());
    }
    if has_lean && !has_elan {
        hints.push("有 lean 但缺 elan：工具链版本无法按 lean-toolchain 自动切换，记录实际 lean --version 并钉死。".into());
    }
    DoctorReport {
        tools: tools.to_vec(),
        elan_bin: elan_bin.display().to_string(),
        elan_on_path: on_path,
        route,
        allowed_claim,
        degraded,
        hints,
    }
}

fn run_doctor() -> DoctorReport {
    let tools = detect_tools();
    let ebin = elan_bin_dir();
    let on_path = path_contains(&ebin);
    decide(&tools, cfg!(windows), &ebin, on_path)
}

fn doctor_json(r: &DoctorReport) -> String {
    let tools: Vec<String> = r
        .tools
        .iter()
        .map(|(name, t)| {
            format!(
                "{}: {{\"path\": {}, \"version\": {}}}",
                jstr(name),
                jopt(&t.path),
                jopt(&t.version)
            )
        })
        .collect();
    let hints: Vec<String> = r.hints.iter().map(|h| jstr(h)).collect();
    format!(
        "{{\n  \"tools\": {{{}}},\n  \"elan_bin\": {},\n  \"elan_on_path\": {},\n  \"route\": {},\n  \"allowed_claim\": {},\n  \"degraded\": {},\n  \"hints\": [{}]\n}}",
        tools.join(", "),
        jstr(&r.elan_bin),
        r.elan_on_path,
        jstr(r.route),
        jstr(r.allowed_claim),
        jopt(&r.degraded),
        hints.join(", ")
    )
}

fn print_doctor(r: &DoctorReport) {
    for (name, t) in &r.tools {
        match &t.path {
            Some(p) => println!(
                "[ok ] {name}: {p}{}",
                t.version.as_ref().map(|v| format!(" ({v})")).unwrap_or_default()
            ),
            None => println!("[缺失] {name}: -"),
        }
    }
    println!("elan bin: {} (在 PATH 中: {})", r.elan_bin, r.elan_on_path);
    println!("可用路线: {} - {}", r.route, r.allowed_claim);
    if let Some(d) = &r.degraded {
        println!("降级提示: {d}");
    }
    for h in &r.hints {
        println!("提示: {h}");
    }
}

// ---------- triage (mirrors scripts/triage.py) ----------

struct TriageInput {
    language: String,
    pure: bool,
    loc: i64,
    consequence: i64,
    spec_clarity: i64,
    stability: i64,
    unsafe_: bool,
    io: bool,
    concurrency: bool,
    parser: bool,
}

struct TriageResult {
    score: i64,
    route: &'static str,
    route_why: &'static str,
    reasons: Vec<String>,
}

fn triage(inp: &TriageInput) -> TriageResult {
    let mut score: i64 = 40;
    let mut reasons = Vec::new();
    if inp.pure {
        score += 15;
        reasons.push("pure logic: models cleanly as functions".into());
    } else {
        score -= 15;
        reasons.push("side effects present: model must abstract them away".into());
    }
    if inp.loc <= 300 {
        score += 10;
        reasons.push(format!("small ({} LOC): proof effort stays bounded", inp.loc));
    } else if inp.loc <= 1500 {
        reasons.push(format!("medium ({} LOC): verify a core slice, not all of it", inp.loc));
    } else {
        score -= 15;
        reasons.push(format!("large ({} LOC): whole-module proof rarely pays", inp.loc));
    }
    score += (inp.consequence - 3) * 8;
    reasons.push(format!("failure consequence {}/5", inp.consequence));
    score += (inp.spec_clarity - 3) * 6;
    if inp.spec_clarity <= 2 {
        reasons.push("spec unclear: writing the spec is the real work; proof before spec clarity is wasted".into());
    }
    score += (inp.stability - 3) * 4;
    if inp.stability <= 2 {
        reasons.push("interface unstable: proofs will churn with the code".into());
    }
    if inp.unsafe_ {
        score -= 20;
        reasons.push("unsafe present: outside Aeneas/hax extraction subset".into());
    }
    if inp.io {
        score -= 10;
        reasons.push("I/O present: verify the pure core behind the I/O shell".into());
    }
    if inp.concurrency {
        score -= 15;
        reasons.push("concurrency: interleavings need model checking (TLA+), Lean proves single-step properties".into());
    }
    if inp.parser {
        score += 5;
        reasons.push("parser of untrusted input: high value, but fuzz first - cheaper bugs live there".into());
    }
    let score = score.clamp(0, 100);
    let lang = inp.language.as_str();
    let (route, route_why) = if inp.concurrency && inp.consequence >= 3 {
        ("tla-plus-first", "check protocol/interleaving design with TLA+; use Lean only for single-transition properties")
    } else if lang == "c" || lang == "cpp" {
        ("frama-c-or-cbmc", "Lean does not ingest C: Frama-C Eva/WP or CBMC for the C itself, Lean only as a design model + differential tests")
    } else if lang == "rust" && inp.unsafe_ {
        ("kani-first", "Kani checks panic/overflow/UB in unsafe Rust with test-like harnesses; Lean extraction excludes unsafe")
    } else if score >= 65 && (lang == "lean" || lang == "rust") {
        if lang == "rust" {
            ("rust-extract-to-lean", "small, pure, clear spec, high consequence: Charon+Aeneas or hax extraction, then prove in Lean")
        } else {
            ("lean", "write model and theorems natively in Lean")
        }
    } else if score >= 65 {
        ("lean-model-plus-differential", "worth a Lean model of the design; production code aligned by differential random testing (Cedar route)")
    } else if lang == "rust" {
        ("kani-or-property-tests", "bounded checking / property tests first; revisit Lean if a small pure core emerges")
    } else {
        ("tests-fuzz-lint", "Lean not worth it here: unit/property tests, fuzzing, sanitizers and static analysis first")
    };
    TriageResult { score, route, route_why, reasons }
}

// ---------- audit (mirrors scripts/audit_lean.py) ----------

#[derive(Clone)]
struct Finding {
    severity: &'static str,
    kind: &'static str,
    file: String,
    line: usize,
    why: String,
}

struct AuditReport {
    root: String,
    files_scanned: usize,
    theorems: usize,
    toolchain: Option<String>,
    has_axiom_audit: bool,
    findings: Vec<Finding>,
}

impl AuditReport {
    fn fail_count(&self) -> usize {
        self.findings.iter().filter(|f| f.severity == "fail").count()
    }
    fn warn_count(&self) -> usize {
        self.findings.iter().filter(|f| f.severity == "warn").count()
    }
}

/// Blank out -- line comments, /- -/ block comments (nested) and string
/// literals, preserving line positions. Char-based like the Python version.
fn strip_comments_and_strings(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out: Vec<char> = Vec::with_capacity(n);
    let mut i = 0;
    let mut depth = 0usize;
    let two = |i: usize| -> (char, char) {
        (
            chars.get(i).copied().unwrap_or('\0'),
            chars.get(i + 1).copied().unwrap_or('\0'),
        )
    };
    while i < n {
        if depth > 0 {
            if two(i) == ('/', '-') {
                depth += 1;
                out.extend([' ', ' ']);
                i += 2;
            } else if two(i) == ('-', '/') {
                depth -= 1;
                out.extend([' ', ' ']);
                i += 2;
            } else {
                out.push(if chars[i] == '\n' { '\n' } else { ' ' });
                i += 1;
            }
        } else if two(i) == ('/', '-') {
            depth = 1;
            out.extend([' ', ' ']);
            i += 2;
        } else if two(i) == ('-', '-') {
            while i < n && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
        } else if chars[i] == '"' {
            out.push(' ');
            i += 1;
            while i < n && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < n {
                    out.extend([' ', ' ']);
                    i += 2;
                } else {
                    out.push(if chars[i] == '\n' { '\n' } else { ' ' });
                    i += 1;
                }
            }
            if i < n {
                out.push(' ');
                i += 1;
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out.into_iter().collect()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Byte positions of whole-word occurrences of `word` in `code`.
fn word_positions(code: &str, word: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    let bytes = code.as_bytes();
    let w = word.as_bytes();
    if w.is_empty() || bytes.len() < w.len() {
        return hits;
    }
    for i in 0..=bytes.len() - w.len() {
        if &bytes[i..i + w.len()] == w {
            let before_ok = i == 0 || !is_word(code[..i].chars().next_back().unwrap_or(' '));
            let after = i + w.len();
            let after_ok = after >= bytes.len()
                || !is_word(code[after..].chars().next().unwrap_or(' '));
            if before_ok && after_ok {
                hits.push(i);
            }
        }
    }
    hits
}

/// Positions where a line (after optional indent) starts with `word`.
fn line_start_positions(code: &str, word: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    let mut offset = 0;
    for line in code.split('\n') {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.starts_with(word) {
            let after = trimmed[word.len()..].chars().next().unwrap_or(' ');
            if !is_word(after) {
                hits.push(offset + indent);
            }
        }
        offset += line.len() + 1;
    }
    hits
}

fn collect_lean_files(root: &Path, out: &mut Vec<PathBuf>) {
    if root.is_file() {
        out.push(root.to_path_buf());
        return;
    }
    if let Ok(entries) = fs::read_dir(root) {
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                collect_lean_files(&p, out);
            } else if p.extension().map(|e| e == "lean").unwrap_or(false) {
                out.push(p);
            }
        }
    }
}

fn audit(root: &Path, require_axiom_audit: bool) -> AuditReport {
    let mut files = Vec::new();
    collect_lean_files(root, &mut files);
    files.sort();
    let mut findings: Vec<Finding> = Vec::new();
    let mut theorems = 0usize;
    let mut has_axiom_audit = false;
    // (severity, kind, finder, why)
    for f in &files {
        let raw = fs::read_to_string(f).unwrap_or_else(|_| {
            String::from_utf8_lossy(&fs::read(f).unwrap_or_default()).to_string()
        });
        if raw.contains("#print axioms") {
            has_axiom_audit = true;
        }
        let code = strip_comments_and_strings(&raw);
        theorems += line_start_positions(&code, "theorem").len()
            + line_start_positions(&code, "lemma").len();
        let line_of = |pos: usize| code[..pos].matches('\n').count() + 1;
        let mut push = |severity, kind, positions: Vec<usize>, why: &str| {
            for pos in positions {
                findings.push(Finding {
                    severity,
                    kind,
                    file: f.display().to_string(),
                    line: line_of(pos),
                    why: why.to_string(),
                });
            }
        };
        push("fail", "sorry", word_positions(&code, "sorry"), "incomplete proof placeholder");
        push("fail", "admit", word_positions(&code, "admit"), "incomplete proof placeholder");
        push("fail", "native_decide", word_positions(&code, "native_decide"), "trusts compiled code instead of kernel checking");
        push("fail", "axiom", line_start_positions(&code, "axiom"), "custom axiom: assumed, not proved");
        push("warn", "unsafe", word_positions(&code, "unsafe"), "unsafe code is outside kernel guarantees; needs written justification");
        // partial def: word "partial" followed by whitespace + "def"
        let partial_defs: Vec<usize> = word_positions(&code, "partial")
            .into_iter()
            .filter(|&pos| {
                code[pos + "partial".len()..]
                    .trim_start_matches([' ', '\t'])
                    .starts_with("def")
                    && !code[pos + "partial".len()..]
                        .trim_start_matches([' ', '\t'])["def".len()..]
                        .chars()
                        .next()
                        .map(is_word)
                        .unwrap_or(false)
            })
            .collect();
        push("warn", "partial", partial_defs, "partial def: termination not proved, excluded from equational reasoning");
        push("warn", "opaque", line_start_positions(&code, "opaque"), "opaque definition: behaviour assumed, not inspectable");
        let externs: Vec<usize> = code.match_indices("@[extern").map(|(i, _)| i).collect();
        push("warn", "extern", externs, "extern implementation: Lean model may not match linked code");
        let impls: Vec<usize> = code.match_indices("@[implemented_by").map(|(i, _)| i).collect();
        push("warn", "implemented_by", impls, "implemented_by: runtime code differs from proved definition");
    }
    let base = if root.is_dir() {
        root.to_path_buf()
    } else {
        root.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."))
    };
    let tc = base.join("lean-toolchain");
    let toolchain = if tc.exists() {
        let t = fs::read_to_string(&tc).unwrap_or_default().trim().to_string();
        if !has_pinned_version(&t) {
            findings.push(Finding {
                severity: "warn",
                kind: "toolchain-unpinned",
                file: tc.display().to_string(),
                line: 1,
                why: format!("lean-toolchain '{t}' is not a pinned version"),
            });
        }
        Some(t)
    } else {
        findings.push(Finding {
            severity: "warn",
            kind: "toolchain-missing",
            file: base.display().to_string(),
            line: 0,
            why: "no lean-toolchain file: proof reproducibility not pinned".into(),
        });
        None
    };
    if require_axiom_audit && !has_axiom_audit {
        findings.push(Finding {
            severity: "warn",
            kind: "no-axiom-audit",
            file: base.display().to_string(),
            line: 0,
            why: "no #print axioms found: axiom dependence not audited".into(),
        });
    }
    findings.sort_by(|a, b| {
        (a.severity != "fail", &a.file, a.line).cmp(&(b.severity != "fail", &b.file, b.line))
    });
    AuditReport {
        root: root.display().to_string(),
        files_scanned: files.len(),
        theorems,
        toolchain,
        has_axiom_audit,
        findings,
    }
}

fn has_pinned_version(t: &str) -> bool {
    // v<digits>.<digits>.<digits>
    let bytes: Vec<char> = t.chars().collect();
    for i in 0..bytes.len() {
        if bytes[i] == 'v' {
            let rest: String = bytes[i + 1..].iter().collect();
            let parts: Vec<&str> = rest.splitn(4, '.').collect();
            if parts.len() >= 3
                && parts[..3].iter().all(|p| {
                    let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
                    !digits.is_empty() && digits.len() == p.len().min(digits.len())
                })
                && parts[0].chars().all(|c| c.is_ascii_digit())
                && parts[1].chars().all(|c| c.is_ascii_digit())
            {
                return true;
            }
        }
    }
    false
}

fn audit_json(r: &AuditReport) -> String {
    let findings: Vec<String> = r
        .findings
        .iter()
        .map(|f| {
            format!(
                "{{\"severity\": {}, \"kind\": {}, \"file\": {}, \"line\": {}, \"why\": {}}}",
                jstr(f.severity),
                jstr(f.kind),
                jstr(&f.file),
                f.line,
                jstr(&f.why)
            )
        })
        .collect();
    format!(
        "{{\n  \"root\": {},\n  \"files_scanned\": {},\n  \"theorems_and_lemmas\": {},\n  \"lean_toolchain\": {},\n  \"has_axiom_audit\": {},\n  \"fail_count\": {},\n  \"warn_count\": {},\n  \"findings\": [{}]\n}}",
        jstr(&r.root),
        r.files_scanned,
        r.theorems,
        jopt(&r.toolchain),
        r.has_axiom_audit,
        r.fail_count(),
        r.warn_count(),
        findings.join(", ")
    )
}

fn print_audit(r: &AuditReport) {
    println!(
        "scanned {} .lean file(s), {} theorem/lemma, toolchain: {}",
        r.files_scanned,
        r.theorems,
        r.toolchain.as_deref().unwrap_or("None")
    );
    for f in &r.findings {
        println!(
            "[{}] {} {}:{} - {}",
            f.severity.to_uppercase(),
            f.kind,
            f.file,
            f.line,
            f.why
        );
    }
    println!("result: {} fail, {} warn", r.fail_count(), r.warn_count());
}

// ---------- review: doctor + audit + verdict ----------

struct ReviewVerdict {
    verdict: &'static str,
    allowed_claim: String,
    next_steps: Vec<String>,
}

fn review_verdict(doctor: &DoctorReport, audit: &AuditReport) -> ReviewVerdict {
    if audit.fail_count() > 0 {
        return ReviewVerdict {
            verdict: "FAIL",
            allowed_claim: "存在逃生口（sorry/admit/native_decide/自加 axiom）：不得宣称已验证，先清零再谈证明。".into(),
            next_steps: vec![
                "逐条处理 fail 发现：补完证明或把假设写进覆盖声明".into(),
                "重跑 lean-review audit 直到 0 fail".into(),
            ],
        };
    }
    match doctor.route {
        "no-lean" => ReviewVerdict {
            verdict: "DEGRADED-LEXICAL-ONLY",
            allowed_claim: "无 Lean 工具链：本次只有词法审计结论。只能宣称“未发现逃生口字样”，不得宣称任何代码已被 Lean 验证。".into(),
            next_steps: vec![
                "按 INSTALL_local_agent.md 装 elan（Windows 确认 .elan\\bin 进 PATH 后重开终端）".into(),
                "装好后跑 lake build + #print axioms 公理审计 + 变异检查".into(),
                "等待期间先做差分/property/fuzz 准备：生成器覆盖空/满/超限/畸形".into(),
            ],
        },
        "model-plus-differential" => ReviewVerdict {
            verdict: "READY-MODEL-ROUTE",
            allowed_claim: "词法审计通过且 Lean 可用，但无抽取工具：只能走模型层证明 + 差分测试 + 对齐记录，不得宣称生产代码已被证明。".into(),
            next_steps: vec![
                "lake build 干净通过后做 #print axioms 公理审计".into(),
                "变异检查：改一格边界，证明必须失败".into(),
                "填 templates/alignment-record.md 对齐记录再交付".into(),
            ],
        },
        _ => ReviewVerdict {
            verdict: "READY-FULL-ROUTE",
            allowed_claim: "词法审计通过且工具链齐全；但“已证明”仍须等 lake build、公理审计、变异检查与抽取一致性全部通过后才能宣称。".into(),
            next_steps: vec![
                "lake build + #print axioms 只依赖标准三公理".into(),
                "抽取一致性：CI 重新抽取后 diff 为空".into(),
                "变异检查并记录结果".into(),
            ],
        },
    }
}

fn review_report_md(doctor: &DoctorReport, audit: &AuditReport, v: &ReviewVerdict) -> String {
    let mut s = String::new();
    s.push_str("# Lean Review 报告（lean-review 生成骨架）\n\n");
    s.push_str(&format!("- 审查对象：`{}`\n", audit.root));
    s.push_str(&format!(
        "- 扫描：{} 个 .lean 文件，{} 条定理/引理，lean-toolchain：{}\n",
        audit.files_scanned,
        audit.theorems,
        audit.toolchain.as_deref().unwrap_or("（缺失）")
    ));
    s.push_str(&format!("- 工具链路线：{}（{}）\n", doctor.route, doctor.allowed_claim));
    s.push_str(&format!("- 结论：**{}**\n\n", v.verdict));
    s.push_str("## 允许的宣称\n\n");
    s.push_str(&format!("{}\n\n", v.allowed_claim));
    s.push_str("## 审计发现\n\n");
    if audit.findings.is_empty() {
        s.push_str("无发现。\n\n");
    } else {
        for f in &audit.findings {
            s.push_str(&format!(
                "- [{}] {} `{}:{}` - {}\n",
                f.severity.to_uppercase(),
                f.kind,
                f.file,
                f.line,
                f.why
            ));
        }
        s.push('\n');
    }
    s.push_str("## 审计门清单（未跑的不要打勾）\n\n");
    let lexical = audit.fail_count() == 0;
    s.push_str(&format!("- [{}] 逃生口扫描（lean-review audit）\n", if lexical { "x" } else { " " }));
    s.push_str("- [ ] lake build 干净通过（钉死工具链）\n");
    s.push_str(&format!(
        "- [{}] #print axioms 存在（只查存在性，输出内容需人工/CI 断言只依赖标准三公理）\n",
        if audit.has_axiom_audit { "x" } else { " " }
    ));
    s.push_str("- [ ] 变异检查：改一格边界证明失败\n");
    s.push_str("- [ ] 差分测试与对齐记录（模型层证明必备）\n");
    s.push_str("- [ ] 抽取一致性（抽取路线必备）\n");
    s.push_str("- [ ] 覆盖与假设声明\n\n");
    s.push_str("## 下一步\n\n");
    for step in &v.next_steps {
        s.push_str(&format!("- {step}\n"));
    }
    s
}

// ---------- CLI ----------

fn print_help() {
    println!("lean-review {VERSION} - lean_code_review skill 的零依赖 Rust CLI");
    println!("缺 Lean 工具链也能跑：doctor 降级判定、triage 分诊、audit 词法审计、review 一键审查。");
    println!();
    println!("用法: lean-review <命令> [选项]");
    println!();
    for (name, desc) in COMMANDS {
        println!("  {name:<8} {desc}");
    }
    println!();
    println!("lean-review help <命令> 看详情；--json 输出机器可读结果（给 agent 用）。");
}

fn print_command_help(cmd: &str) {
    match cmd {
        "doctor" => println!(
            "lean-review doctor [--need any|lean|extraction] [--strict] [--json]\n\
             检测 elan/lean/lake/Charon/Aeneas/cargo-hax 与 .elan bin 是否在 PATH，\n\
             给出可用路线与降级提示。--strict 时所需路线不可用则退出码 1（CI 门）。"
        ),
        "triage" => println!(
            "lean-review triage --language <lean|rust|c|cpp|python|other> [--pure] [--loc N]\n\
             [--consequence 1-5] [--spec-clarity 1-5] [--stability 1-5]\n\
             [--unsafe] [--io] [--concurrency] [--parser] [--json]\n\
             给模块打 Lean 适配分并推荐路线。启发式起点，理由比分数重要。"
        ),
        "audit" => println!(
            "lean-review audit <路径> [--strict] [--require-axiom-audit] [--json]\n\
             词法扫描 .lean 文件（注释与字符串已剥离）：sorry/admit/native_decide/\n\
             自加 axiom 为 fail；unsafe/partial/opaque/extern/未钉工具链为 warn。\n\
             它是第一道筛子，不替代 lake build 与 #print axioms。"
        ),
        "review" => println!(
            "lean-review review <路径> [--report <文件.md>] [--json]\n\
             一键审查：doctor 降级判定 + audit 词法审计 + 结论与允许宣称。\n\
             缺 Lean 时结论为 DEGRADED-LEXICAL-ONLY，明确禁止宣称已验证。\n\
             --report 生成 Markdown 报告骨架（未跑的审计门不打勾）。\n\
             有 fail 发现时退出码 1。"
        ),
        "gates" => println!(
            "lean-review gates <路径> [--timeout 秒] [--mutations N] [--json]\n\
             [--extract-cmd <命令>] [--diff-a <命令> --diff-b <命令>]\n\
             [--diff-cmd <命令>] [--diff-cases N] [--diff-seed S]\n\
             真跑五道审计门：1) lake build 或逐文件 lean 编译（查 sorry warning）\n\
             2) 公理审计真内容：生成 #print axioms 探针并断言只依赖标准三公理\n\
             3) 规格强度：空真启发式 + 边界变异（改一格运算符证明必须死）\n\
             4) 抽取：--extract-cmd 指定命令，或 cargo-hax 自动 cargo hax into lean\n\
             5) 差分执行：--diff-a/--diff-b 两命令读 stdin 一行 hex、比 stdout，\n\
                种子随机加边界输入；或 --diff-cmd 指定现成 harness。\n\
             缺 Lean 时核心门 skip 且结论降级，绝不冒充跑过证明。有 fail 门退出码 1。"
        ),
        "setup" => println!(
            "lean-review setup [--toolchain leanprover/lean4:v4.36.0] [--yes] [--timeout 秒] [--json]\n\
             缺 Lean 时一键补齐：下载官方 elan 安装器（elan.lean-lang.org）并运行，\n\
             安装钉死工具链并设为默认，Windows 自动把 .elan\\bin 加入用户 PATH，\n\
             最后验证 lean --version。不加 --yes 只打印计划，不下载不执行。\n\
             已装 Lean 时直接报告版本，不重复安装。"
        ),
        "help" => println!("lean-review help [命令]"),
        _ => {
            eprintln!("未知命令: {cmd}");
            if let Some(s) = suggest(cmd) {
                eprintln!("你是不是想敲: lean-review {s}");
            }
            exit(2);
        }
    }
}

struct Args {
    positional: Vec<String>,
    flags: Vec<String>,
    opts: Vec<(String, String)>,
}

fn parse_args(rest: &[String], value_opts: &[&str]) -> Args {
    let mut a = Args { positional: vec![], flags: vec![], opts: vec![] };
    let mut i = 0;
    while i < rest.len() {
        let arg = &rest[i];
        if let Some((k, v)) = arg.split_once('=') {
            if k.starts_with("--") {
                a.opts.push((k.trim_start_matches('-').to_string(), v.to_string()));
                i += 1;
                continue;
            }
        }
        if arg.starts_with("--") {
            let name = arg.trim_start_matches('-');
            if value_opts.contains(&name) && i + 1 < rest.len() {
                a.opts.push((name.to_string(), rest[i + 1].clone()));
                i += 2;
            } else {
                a.flags.push(name.to_string());
                i += 1;
            }
        } else {
            a.positional.push(arg.clone());
            i += 1;
        }
    }
    a
}

impl Args {
    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }
    fn opt(&self, name: &str) -> Option<&str> {
        self.opts.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    fn opt_i64(&self, name: &str, default: i64) -> i64 {
        self.opt(name).and_then(|v| v.parse().ok()).unwrap_or(default)
    }
}

fn main() {
    let argv: Vec<String> = env::args().skip(1).collect();
    if argv.is_empty() {
        print_help();
        return;
    }
    let cmd = argv[0].as_str();
    let rest = &argv[1..];
    match cmd {
        "--help" | "-h" => print_help(),
        "--version" | "-V" | "version" => println!("lean-review {VERSION}"),
        "help" => {
            if rest.is_empty() {
                print_help();
            } else {
                print_command_help(&rest[0]);
            }
        }
        "doctor" => {
            let a = parse_args(rest, &["need"]);
            if a.flag("help") {
                print_command_help("doctor");
                return;
            }
            let report = run_doctor();
            if a.flag("json") {
                println!("{}", doctor_json(&report));
            } else {
                print_doctor(&report);
            }
            let need = a.opt("need").unwrap_or("any");
            let ok = match need {
                "any" => true,
                "lean" => report.route != "no-lean",
                "extraction" => report.route == "full",
                other => {
                    eprintln!("--need 只接受 any|lean|extraction，收到: {other}");
                    exit(2);
                }
            };
            if a.flag("strict") && !ok {
                exit(1);
            }
        }
        "triage" => {
            let a = parse_args(rest, &["language", "loc", "consequence", "spec-clarity", "stability"]);
            if a.flag("help") {
                print_command_help("triage");
                return;
            }
            let language = match a.opt("language") {
                Some(l) if ["lean", "rust", "c", "cpp", "python", "other"].contains(&l) => l.to_string(),
                _ => {
                    eprintln!("triage 需要 --language <lean|rust|c|cpp|python|other>");
                    exit(2);
                }
            };
            for (name, v) in [
                ("consequence", a.opt_i64("consequence", 3)),
                ("spec-clarity", a.opt_i64("spec-clarity", 3)),
                ("stability", a.opt_i64("stability", 3)),
            ] {
                if !(1..=5).contains(&v) {
                    eprintln!("--{name} 须在 1-5，收到 {v}");
                    exit(2);
                }
            }
            let r = triage(&TriageInput {
                language,
                pure: a.flag("pure"),
                loc: a.opt_i64("loc", 500),
                consequence: a.opt_i64("consequence", 3),
                spec_clarity: a.opt_i64("spec-clarity", 3),
                stability: a.opt_i64("stability", 3),
                unsafe_: a.flag("unsafe"),
                io: a.flag("io"),
                concurrency: a.flag("concurrency"),
                parser: a.flag("parser"),
            });
            if a.flag("json") {
                let reasons: Vec<String> = r.reasons.iter().map(|x| jstr(x)).collect();
                println!(
                    "{{\n  \"lean_fit_score\": {},\n  \"route\": {},\n  \"route_why\": {},\n  \"reasons\": [{}],\n  \"next_steps\": [\"write the property list before any proof\", \"fuzz/property-test first to remove cheap bugs\", \"pin toolchain versions before proving\", \"plan the audit gates: no sorry, #print axioms, mutation check\"]\n}}",
                    r.score,
                    jstr(r.route),
                    jstr(r.route_why),
                    reasons.join(", ")
                );
            } else {
                println!("Lean fit: {}/100", r.score);
                println!("route: {} - {}", r.route, r.route_why);
                for reason in &r.reasons {
                    println!("  - {reason}");
                }
            }
        }
        "audit" => {
            let a = parse_args(rest, &[]);
            if a.flag("help") || a.positional.is_empty() {
                print_command_help("audit");
                if a.positional.is_empty() && !a.flag("help") {
                    exit(2);
                }
                return;
            }
            let path = PathBuf::from(&a.positional[0]);
            if !path.exists() {
                eprintln!("error: {} does not exist", path.display());
                exit(2);
            }
            let report = audit(&path, a.flag("require-axiom-audit"));
            if a.flag("json") {
                println!("{}", audit_json(&report));
            } else {
                print_audit(&report);
            }
            if report.fail_count() > 0 || (a.flag("strict") && report.warn_count() > 0) {
                exit(1);
            }
        }
        "gates" => {
            let a = parse_args(rest, &["timeout", "mutations", "extract-cmd", "diff-a", "diff-b", "diff-cmd", "diff-cases", "diff-seed"]);
            if a.flag("help") || a.positional.is_empty() {
                print_command_help("gates");
                if a.positional.is_empty() && !a.flag("help") {
                    exit(2);
                }
                return;
            }
            let path = PathBuf::from(&a.positional[0]);
            if !path.exists() {
                eprintln!("error: {} does not exist", path.display());
                exit(2);
            }
            let report = gates::run_gates(&path, &gates::GatesOptions {
                timeout: a.opt_i64("timeout", 300).max(1) as u64,
                mutations: a.opt_i64("mutations", 8).max(0) as usize,
                extract_cmd: a.opt("extract-cmd").map(|s| s.to_string()),
                diff_a: a.opt("diff-a").map(|s| s.to_string()),
                diff_b: a.opt("diff-b").map(|s| s.to_string()),
                diff_cmd: a.opt("diff-cmd").map(|s| s.to_string()),
                diff_cases: a.opt_i64("diff-cases", 200).max(1) as usize,
                diff_seed: a.opt_i64("diff-seed", 42) as u64,
            });
            if a.flag("json") {
                println!("{}", gates::gates_json(&report));
            } else {
                gates::print_gates(&report);
            }
            if report.gates.iter().any(|g| g.status == "fail") {
                exit(1);
            }
        }
        "setup" => {
            let a = parse_args(rest, &["toolchain", "timeout"]);
            if a.flag("help") {
                print_command_help("setup");
                return;
            }
            let toolchain = a.opt("toolchain").unwrap_or(setup::DEFAULT_TOOLCHAIN);
            let report = setup::run_setup(toolchain, a.flag("yes"), a.opt_i64("timeout", 900).max(1) as u64);
            if a.flag("json") {
                println!("{}", setup::setup_json(&report));
            } else {
                setup::print_setup(&report);
            }
            if a.flag("yes") && !report.success {
                exit(1);
            }
        }
        "review" => {
            let a = parse_args(rest, &["report"]);
            if a.flag("help") || a.positional.is_empty() {
                print_command_help("review");
                if a.positional.is_empty() && !a.flag("help") {
                    exit(2);
                }
                return;
            }
            let path = PathBuf::from(&a.positional[0]);
            if !path.exists() {
                eprintln!("error: {} does not exist", path.display());
                exit(2);
            }
            let doctor = run_doctor();
            let audit_report = audit(&path, true);
            let verdict = review_verdict(&doctor, &audit_report);
            if let Some(report_path) = a.opt("report") {
                let md = review_report_md(&doctor, &audit_report, &verdict);
                match fs::write(report_path, md) {
                    Ok(()) => eprintln!("报告已写入 {report_path}"),
                    Err(e) => {
                        eprintln!("写报告失败 {report_path}: {e}");
                        exit(2);
                    }
                }
            }
            if a.flag("json") {
                let steps: Vec<String> = verdict.next_steps.iter().map(|s| jstr(s)).collect();
                println!(
                    "{{\n  \"verdict\": {},\n  \"allowed_claim\": {},\n  \"next_steps\": [{}],\n  \"doctor\": {},\n  \"audit\": {}\n}}",
                    jstr(verdict.verdict),
                    jstr(&verdict.allowed_claim),
                    steps.join(", "),
                    doctor_json(&doctor),
                    audit_json(&audit_report)
                );
            } else {
                print_doctor(&doctor);
                println!();
                print_audit(&audit_report);
                println!();
                println!("结论: {}", verdict.verdict);
                println!("允许的宣称: {}", verdict.allowed_claim);
                println!("下一步:");
                for step in &verdict.next_steps {
                    println!("  - {step}");
                }
            }
            if audit_report.fail_count() > 0 {
                exit(1);
            }
        }
        other => {
            eprintln!("未知命令: {other}");
            if let Some(s) = suggest(other) {
                eprintln!("你是不是想敲: lean-review {s}");
            }
            eprintln!("lean-review help 看全部命令");
            exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools(spec: &[&str]) -> Vec<(&'static str, ToolInfo)> {
        ["elan", "lean", "lake", "charon", "aeneas", "cargo", "cargo-hax"]
            .iter()
            .map(|name| {
                (
                    *name,
                    ToolInfo {
                        path: if spec.contains(name) {
                            Some(format!("/usr/bin/{name}"))
                        } else {
                            None
                        },
                        version: None,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn degradation_matrix() {
        let bin = Path::new("/home/x/.elan/bin");
        let r = decide(&tools(&["elan", "lean", "lake", "charon", "aeneas"]), false, bin, true);
        assert_eq!(r.route, "full");
        assert!(r.degraded.is_none());
        let r = decide(&tools(&["elan", "lean", "lake"]), true, bin, true);
        assert_eq!(r.route, "model-plus-differential");
        assert!(r.degraded.unwrap().contains("不得宣称生产 Rust 代码已被证明"));
        assert!(r.hints.iter().any(|h| h.contains("WSL")));
        let r = decide(&tools(&["elan", "lean", "lake", "cargo-hax"]), false, bin, true);
        assert_eq!(r.route, "full");
        let r = decide(&tools(&[]), true, bin, false);
        assert_eq!(r.route, "no-lean");
        assert!(r.degraded.unwrap().contains("不得宣称任何代码已被 Lean 验证"));
        assert!(r.hints.iter().any(|h| h.contains("不在 PATH")));
    }

    #[test]
    fn triage_routes() {
        let base = TriageInput {
            language: "rust".into(),
            pure: true,
            loc: 200,
            consequence: 5,
            spec_clarity: 4,
            stability: 4,
            unsafe_: false,
            io: false,
            concurrency: false,
            parser: true,
        };
        assert_eq!(triage(&base).route, "rust-extract-to-lean");
        let unsafe_rust = TriageInput { unsafe_: true, ..TriageInput {
            language: "rust".into(), pure: true, loc: 200, consequence: 5,
            spec_clarity: 4, stability: 4, unsafe_: false, io: false,
            concurrency: false, parser: false } };
        assert_eq!(triage(&unsafe_rust).route, "kani-first");
        let c = TriageInput {
            language: "c".into(), pure: true, loc: 200, consequence: 5,
            spec_clarity: 4, stability: 4, unsafe_: false, io: false,
            concurrency: false, parser: false };
        assert_eq!(triage(&c).route, "frama-c-or-cbmc");
        let conc = TriageInput {
            language: "rust".into(), pure: false, loc: 800, consequence: 4,
            spec_clarity: 3, stability: 3, unsafe_: false, io: true,
            concurrency: true, parser: false };
        assert_eq!(triage(&conc).route, "tla-plus-first");
    }

    #[test]
    fn strip_ignores_comments_and_strings() {
        let code = "-- sorry\n/- admit /- nested -/ sorry -/\ndef x := \"native_decide\"\ntheorem t : True := by sorry\n";
        let stripped = strip_comments_and_strings(code);
        assert_eq!(word_positions(&stripped, "sorry").len(), 1);
        assert!(word_positions(&stripped, "admit").is_empty());
        assert!(word_positions(&stripped, "native_decide").is_empty());
        assert_eq!(line_start_positions(&stripped, "theorem").len(), 1);
    }

    #[test]
    fn pinned_version_check() {
        assert!(has_pinned_version("leanprover/lean4:v4.36.0"));
        assert!(!has_pinned_version("leanprover/lean4:stable"));
        assert!(!has_pinned_version("nightly"));
    }

    #[test]
    fn suggestion() {
        assert_eq!(suggest("doktor"), Some("doctor"));
        assert_eq!(suggest("reveiw"), Some("review"));
        assert_eq!(suggest("xyzzy"), None);
    }
}
