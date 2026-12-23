//! Audit-gate execution: actually run the proof toolchain when present.
//!
//! Gates: build (lake build / lean per file), axiom audit (real
//! #print axioms output parsed, standard-three assertion), spec
//! strength (vacuity heuristics + boundary mutation: mutate one
//! operator, the proof must die), extraction (cargo-hax or a
//! user-supplied command), differential execution (two commands fed
//! identical seeded inputs, outputs compared).
//!
//! Honest boundary: this orchestrates Lean/Charon/Aeneas and parses
//! their verdicts; it does not replace the kernel, and spec *intent*
//! remains human-owned. Mutation survival is evidence the spec is
//! weak, not proof the spec is right.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::{collect_lean_files, jopt, jstr, strip_comments_and_strings, which};

#[derive(Clone)]
pub struct Gate {
    pub name: &'static str,
    pub status: &'static str, // pass | fail | warn | skip
    pub detail: String,
}

pub struct GatesReport {
    pub root: String,
    pub gates: Vec<Gate>,
    pub verdict: &'static str,
    pub allowed_claim: String,
}

pub struct CmdOut {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

pub fn run_cmd(program: &Path, args: &[&str], cwd: &Path, stdin_data: Option<&str>, timeout_secs: u64) -> CmdOut {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return CmdOut { success: false, stdout: String::new(), stderr: format!("spawn failed: {e}"), timed_out: false };
        }
    };
    if let Some(data) = stdin_data {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(data.as_bytes());
        }
    }
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() > Duration::from_secs(timeout_secs) {
                    let _ = child.kill();
                    let out = child.wait_with_output().ok();
                    return CmdOut {
                        success: false,
                        stdout: out.as_ref().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default(),
                        stderr: format!("timed out after {timeout_secs}s"),
                        timed_out: true,
                    };
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                return CmdOut { success: false, stdout: String::new(), stderr: format!("wait failed: {e}"), timed_out: false };
            }
        }
    }
    match child.wait_with_output() {
        Ok(out) => CmdOut {
            success: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
            timed_out: false,
        },
        Err(e) => CmdOut { success: false, stdout: String::new(), stderr: format!("output failed: {e}"), timed_out: false },
    }
}

pub fn run_shell(command: &str, cwd: &Path, stdin_data: Option<&str>, timeout_secs: u64) -> CmdOut {
    if cfg!(windows) {
        run_cmd(Path::new("cmd"), &["/C", command], cwd, stdin_data, timeout_secs)
    } else {
        run_cmd(Path::new("sh"), &["-c", command], cwd, stdin_data, timeout_secs)
    }
}

fn tail(s: &str, lines: usize) -> String {
    let all: Vec<&str> = s.lines().collect();
    let start = all.len().saturating_sub(lines);
    all[start..].join("\n")
}

fn project_base(root: &Path) -> PathBuf {
    if root.is_dir() {
        root.to_path_buf()
    } else {
        root.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."))
    }
}

fn is_lake_project(base: &Path) -> bool {
    base.join("lakefile.lean").exists() || base.join("lakefile.toml").exists()
}

/// Run lean on one file, via `lake env lean` inside a lake project.
fn lean_on_file(base: &Path, file: &Path, timeout: u64) -> CmdOut {
    // Absolute path: cwd is the project base, a relative file would double.
    let file_buf = fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let file = &file_buf;
    if is_lake_project(base) {
        if let Some(lake) = which("lake") {
            return run_cmd(&lake, &["env", "lean", &file.display().to_string()], base, None, timeout);
        }
    }
    match which("lean") {
        Some(lean) => run_cmd(&lean, &[&file.display().to_string()], base, None, timeout),
        None => CmdOut { success: false, stdout: String::new(), stderr: "lean not found".into(), timed_out: false },
    }
}

// ---------- gate 1: build ----------

fn gate_build(root: &Path, timeout: u64) -> Gate {
    let base = project_base(root);
    if which("lean").is_none() {
        return Gate { name: "build", status: "skip", detail: "缺 Lean：证明未运行，不得宣称已验证".into() };
    }
    if is_lake_project(&base) {
        if let Some(lake) = which("lake") {
            let out = run_cmd(&lake, &["build"], &base, None, timeout);
            let sorry_warn = out.stdout.contains("declaration uses 'sorry'")
                || out.stderr.contains("declaration uses 'sorry'");
            if out.success && !sorry_warn {
                return Gate { name: "build", status: "pass", detail: "lake build 干净通过，无 sorry warning".into() };
            }
            if out.success && sorry_warn {
                return Gate { name: "build", status: "fail", detail: "lake build 通过但含 sorry warning：证明未完成".into() };
            }
            return Gate { name: "build", status: "fail", detail: format!("lake build 失败:\n{}", tail(&format!("{}{}", out.stdout, out.stderr), 15)) };
        }
    }
    let mut files = Vec::new();
    collect_lean_files(root, &mut files);
    if files.is_empty() {
        return Gate { name: "build", status: "skip", detail: "没有 .lean 文件".into() };
    }
    for f in &files {
        let out = lean_on_file(&base, f, timeout);
        let combined = format!("{}{}", out.stdout, out.stderr);
        if !out.success {
            return Gate { name: "build", status: "fail", detail: format!("lean {} 失败:\n{}", f.display(), tail(&combined, 15)) };
        }
        if combined.contains("declaration uses 'sorry'") {
            return Gate { name: "build", status: "fail", detail: format!("{} 含 sorry warning：证明未完成", f.display()) };
        }
    }
    Gate { name: "build", status: "pass", detail: format!("lean 逐文件编译 {} 个文件全部通过，无 sorry warning", files.len()) }
}

// ---------- gate 2: real axiom audit ----------

/// Theorem names with simple namespace tracking.
pub fn theorem_names(code: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut ns: Vec<String> = Vec::new();
    for line in code.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("namespace ") {
            ns.push(rest.trim().split_whitespace().next().unwrap_or("").to_string());
        } else if t == "end" || t.starts_with("end ") {
            ns.pop();
        } else {
            for kw in ["theorem ", "lemma "] {
                if let Some(rest) = t.strip_prefix(kw) {
                    let name = rest
                        .split(|c: char| c.is_whitespace() || c == ':' || c == '(' || c == '{')
                        .next()
                        .unwrap_or("");
                    if !name.is_empty() {
                        if ns.is_empty() || name.contains('.') {
                            names.push(name.to_string());
                        } else {
                            names.push(format!("{}.{}", ns.join("."), name));
                        }
                    }
                }
            }
        }
    }
    names
}

/// Parse `#print axioms` output: (theorem, axioms) pairs.
pub fn parse_axiom_output(out: &str) -> Vec<(String, Vec<String>)> {
    let mut results = Vec::new();
    for line in out.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix('\'') {
            if let Some((name, tail_part)) = rest.split_once('\'') {
                if tail_part.contains("does not depend on any axioms") {
                    results.push((name.to_string(), Vec::new()));
                } else if let Some(idx) = tail_part.find("depends on axioms:") {
                    let list = tail_part[idx + "depends on axioms:".len()..]
                        .trim()
                        .trim_start_matches('[')
                        .trim_end_matches(']');
                    let axioms: Vec<String> = list
                        .split(',')
                        .map(|a| a.trim().to_string())
                        .filter(|a| !a.is_empty())
                        .collect();
                    results.push((name.to_string(), axioms));
                }
            }
        }
    }
    results
}

const STANDARD_AXIOMS: &[&str] = &["propext", "Classical.choice", "Quot.sound"];

fn gate_axioms(root: &Path, timeout: u64) -> Gate {
    if which("lean").is_none() {
        return Gate { name: "axiom-audit", status: "skip", detail: "缺 Lean：公理依赖未审计".into() };
    }
    let base = project_base(root);
    let mut files = Vec::new();
    collect_lean_files(root, &mut files);
    let mut checked = 0usize;
    let mut violations: Vec<String> = Vec::new();
    for f in &files {
        let raw = fs::read_to_string(f).unwrap_or_default();
        let code = strip_comments_and_strings(&raw);
        let names = theorem_names(&code);
        if names.is_empty() {
            continue;
        }
        let mut probe = raw.clone();
        probe.push_str("\n-- lean-review axiom probe\n");
        for n in &names {
            probe.push_str(&format!("#print axioms {n}\n"));
        }
        let tmp = base.join(format!(".lean-review-axiom-probe-{}.lean", std::process::id()));
        if fs::write(&tmp, &probe).is_err() {
            return Gate { name: "axiom-audit", status: "fail", detail: "无法写临时探针文件".into() };
        }
        let out = lean_on_file(&base, &tmp, timeout);
        let _ = fs::remove_file(&tmp);
        let combined = format!("{}{}", out.stdout, out.stderr);
        let parsed = parse_axiom_output(&combined);
        if parsed.is_empty() {
            return Gate {
                name: "axiom-audit",
                status: "fail",
                detail: format!("{} 公理探针无输出（编译失败？）:\n{}", f.display(), tail(&combined, 10)),
            };
        }
        for (name, axioms) in parsed {
            checked += 1;
            let extra: Vec<&String> = axioms.iter().filter(|a| !STANDARD_AXIOMS.contains(&a.as_str())).collect();
            if !extra.is_empty() {
                violations.push(format!("{name} 依赖非标准公理 {extra:?}"));
            }
        }
    }
    if checked == 0 {
        return Gate { name: "axiom-audit", status: "warn", detail: "没有定理可审计".into() };
    }
    if violations.is_empty() {
        Gate { name: "axiom-audit", status: "pass", detail: format!("{checked} 条定理公理审计通过：只依赖标准三公理或无公理") }
    } else {
        Gate { name: "axiom-audit", status: "fail", detail: violations.join("; ") }
    }
}

// ---------- gate 3: spec strength (vacuity + mutation) ----------

pub fn vacuity_warnings(code: &str) -> Vec<String> {
    let mut warnings = Vec::new();
    for line in code.lines() {
        let t = line.trim();
        if (t.starts_with("theorem ") || t.starts_with("lemma ")) && t.contains(": True") {
            warnings.push(format!("结论为 True 的定理（空真嫌疑）: {}", tail(t, 1)));
        }
        if t.contains("(h : False)") || t.contains(": False →") || t.contains(": False ->") {
            warnings.push(format!("前置条件含 False（空真嫌疑）: {}", tail(t, 1)));
        }
    }
    warnings
}

const MUTATIONS: &[(&str, &str)] = &[
    (" <= ", " < "),
    (" < ", " <= "),
    (" >= ", " > "),
    (" > ", " >= "),
    (" + 1", " + 2"),
    (" - 1", " - 2"),
];

/// Generate single-site mutants: (description, mutated source).
pub fn mutants(source: &str, limit: usize) -> Vec<(String, String)> {
    let stripped = strip_comments_and_strings(source);
    let mut out = Vec::new();
    for (from, to) in MUTATIONS {
        let mut start = 0;
        while let Some(pos) = stripped[start..].find(from) {
            let abs = start + pos;
            // Only mutate where stripped code has it (not in comments/strings);
            // positions align because stripping preserves length in chars,
            // and these operators are ASCII.
            if source.get(abs..abs + from.len()) == Some(from) {
                let mut mutated = source.to_string();
                mutated.replace_range(abs..abs + from.len(), to);
                let line = source[..abs].matches('\n').count() + 1;
                out.push((format!("line {line}: `{}` -> `{}`", from.trim(), to.trim()), mutated));
                if out.len() >= limit {
                    return out;
                }
            }
            start = abs + from.len();
        }
    }
    out
}

fn gate_spec(root: &Path, timeout: u64, mutation_limit: usize) -> Gate {
    let base = project_base(root);
    let mut files = Vec::new();
    collect_lean_files(root, &mut files);
    let mut warnings: Vec<String> = Vec::new();
    for f in &files {
        let raw = fs::read_to_string(f).unwrap_or_default();
        warnings.extend(vacuity_warnings(&strip_comments_and_strings(&raw)));
    }
    if which("lean").is_none() {
        let detail = if warnings.is_empty() {
            "缺 Lean：变异检查未运行；空真启发式无发现。规格意图仍需人工审查".into()
        } else {
            format!("缺 Lean：变异检查未运行。空真嫌疑: {}", warnings.join("; "))
        };
        return Gate { name: "spec-strength", status: if warnings.is_empty() { "skip" } else { "warn" }, detail };
    }
    if mutation_limit == 0 {
        return Gate { name: "spec-strength", status: "skip", detail: "变异检查被 --mutations 0 关闭".into() };
    }
    let mut killed = 0usize;
    let mut survived: Vec<String> = Vec::new();
    let mut total = 0usize;
    for f in &files {
        if total >= mutation_limit {
            break;
        }
        let raw = fs::read_to_string(f).unwrap_or_default();
        for (desc, mutated) in mutants(&raw, mutation_limit - total) {
            total += 1;
            let tmp = base.join(format!(".lean-review-mutant-{}.lean", std::process::id()));
            if fs::write(&tmp, &mutated).is_err() {
                continue;
            }
            let out = lean_on_file(&base, &tmp, timeout);
            let _ = fs::remove_file(&tmp);
            let combined = format!("{}{}", out.stdout, out.stderr);
            if out.success && !combined.contains("declaration uses 'sorry'") {
                survived.push(format!("{} {desc}", f.display()));
            } else {
                killed += 1;
            }
        }
    }
    if total == 0 {
        let detail = if warnings.is_empty() {
            "没有可变异的边界运算符；规格强度未被变异检查覆盖，意图仍需人工审查".into()
        } else {
            format!("无可变异位点。空真嫌疑: {}", warnings.join("; "))
        };
        return Gate { name: "spec-strength", status: "warn", detail };
    }
    if survived.is_empty() && warnings.is_empty() {
        Gate {
            name: "spec-strength",
            status: "pass",
            detail: format!("变异检查 {killed}/{total} 全部被杀：规格钉住了这些边界（规格意图本身仍需人工审查）"),
        }
    } else {
        let mut parts = vec![format!("变异检查 {killed}/{total} 被杀")];
        if !survived.is_empty() {
            parts.push(format!("存活变异（规格可能太弱）: {}", survived.join("; ")));
        }
        if !warnings.is_empty() {
            parts.push(format!("空真嫌疑: {}", warnings.join("; ")));
        }
        Gate { name: "spec-strength", status: "warn", detail: parts.join("。") }
    }
}

// ---------- gate 4: extraction ----------

fn gate_extraction(root: &Path, extract_cmd: Option<&str>, timeout: u64) -> Gate {
    let base = project_base(root);
    if let Some(cmd) = extract_cmd {
        let out = run_shell(cmd, &base, None, timeout);
        if out.success {
            return Gate { name: "extraction", status: "pass", detail: format!("抽取命令成功: {cmd}") };
        }
        return Gate {
            name: "extraction",
            status: "fail",
            detail: format!("抽取命令失败: {cmd}\n{}", tail(&format!("{}{}", out.stdout, out.stderr), 15)),
        };
    }
    if which("cargo-hax").is_some() && base.join("Cargo.toml").exists() {
        if let Some(cargo) = which("cargo") {
            let out = run_cmd(&cargo, &["hax", "into", "lean"], &base, None, timeout);
            if out.success {
                return Gate { name: "extraction", status: "pass", detail: "cargo hax into lean 成功".into() };
            }
            return Gate {
                name: "extraction",
                status: "fail",
                detail: format!("cargo hax into lean 失败:\n{}", tail(&format!("{}{}", out.stdout, out.stderr), 15)),
            };
        }
    }
    if which("charon").is_some() && which("aeneas").is_some() {
        return Gate {
            name: "extraction",
            status: "skip",
            detail: "Charon/Aeneas 已装但调用方式因项目而异：用 --extract-cmd 指定确切命令（如 charon cargo --preset=aeneas ... && aeneas -backend lean ...）".into(),
        };
    }
    Gate {
        name: "extraction",
        status: "skip",
        detail: "缺 Charon/Aeneas/cargo-hax：抽取未运行，降级为模型层证明 + 差分测试，不得宣称生产代码被证明".into(),
    }
}

// ---------- gate 5: differential execution ----------

fn xorshift(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

/// Seeded differential inputs: boundary cases first, then random hex.
pub fn diff_inputs(cases: usize, seed: u64) -> Vec<String> {
    let mut inputs: Vec<String> = vec![
        "".into(),
        "00".into(),
        "ff".into(),
        "00000000".into(),
        "ffffffff".into(),
        "00000001".into(),
        "7fffffff".into(),
        "80000000".into(),
    ];
    let mut state = if seed == 0 { 0x9e3779b97f4a7c15 } else { seed };
    while inputs.len() < cases {
        let len = (xorshift(&mut state) % 65) as usize;
        let mut s = String::with_capacity(len * 2);
        for _ in 0..len {
            s.push_str(&format!("{:02x}", (xorshift(&mut state) % 256) as u8));
        }
        inputs.push(s);
    }
    inputs.truncate(cases.max(1));
    inputs
}

fn gate_differential(
    root: &Path,
    diff_a: Option<&str>,
    diff_b: Option<&str>,
    diff_cmd: Option<&str>,
    cases: usize,
    seed: u64,
    timeout: u64,
) -> Gate {
    let base = project_base(root);
    if let Some(cmd) = diff_cmd {
        let out = run_shell(cmd, &base, None, timeout);
        if out.success {
            return Gate { name: "differential", status: "pass", detail: format!("差分 harness 成功: {cmd}\n{}", tail(&out.stdout, 5)) };
        }
        return Gate {
            name: "differential",
            status: "fail",
            detail: format!("差分 harness 失败: {cmd}\n{}", tail(&format!("{}{}", out.stdout, out.stderr), 15)),
        };
    }
    let (Some(a), Some(b)) = (diff_a, diff_b) else {
        return Gate {
            name: "differential",
            status: "skip",
            detail: "未指定差分命令：用 --diff-a/--diff-b（两命令从 stdin 读一行 hex 输入、向 stdout 写结果）或 --diff-cmd 指定 harness。模型层证明缺差分记录不得宣称生产代码被证明".into(),
        };
    };
    let inputs = diff_inputs(cases, seed);
    let per_case_timeout = timeout.min(30);
    for (i, input) in inputs.iter().enumerate() {
        let stdin = format!("{input}\n");
        let out_a = run_shell(a, &base, Some(&stdin), per_case_timeout);
        let out_b = run_shell(b, &base, Some(&stdin), per_case_timeout);
        if out_a.stdout.trim() != out_b.stdout.trim() || out_a.success != out_b.success {
            return Gate {
                name: "differential",
                status: "fail",
                detail: format!(
                    "第 {} 个用例不一致（种子 {seed}）: 输入 hex={input:?} A 输出={:?} B 输出={:?}。不一致即 bug 在某一边，归因后填对齐记录",
                    i + 1,
                    out_a.stdout.trim(),
                    out_b.stdout.trim()
                ),
            };
        }
    }
    Gate {
        name: "differential",
        status: "pass",
        detail: format!(
            "差分执行 {} 个用例全部一致（种子 {seed}，含空/边界/随机 hex 输入）。这是采样证据，不是全称证明；填 templates/alignment-record.md",
            inputs.len()
        ),
    }
}

// ---------- orchestration ----------

pub struct GatesOptions {
    pub timeout: u64,
    pub mutations: usize,
    pub extract_cmd: Option<String>,
    pub diff_a: Option<String>,
    pub diff_b: Option<String>,
    pub diff_cmd: Option<String>,
    pub diff_cases: usize,
    pub diff_seed: u64,
}

pub fn run_gates(root: &Path, opts: &GatesOptions) -> GatesReport {
    let has_lean = which("lean").is_some();
    let gates = vec![
        gate_build(root, opts.timeout),
        gate_axioms(root, opts.timeout),
        gate_spec(root, opts.timeout, opts.mutations),
        gate_extraction(root, opts.extract_cmd.as_deref(), opts.timeout),
        gate_differential(
            root,
            opts.diff_a.as_deref(),
            opts.diff_b.as_deref(),
            opts.diff_cmd.as_deref(),
            opts.diff_cases,
            opts.diff_seed,
            opts.timeout,
        ),
    ];
    let any_fail = gates.iter().any(|g| g.status == "fail");
    let core_pass = gates[0].status == "pass" && gates[1].status == "pass";
    let (verdict, allowed_claim) = if any_fail {
        ("FAIL", "存在失败的审计门：不得宣称已验证，先修失败项。".to_string())
    } else if !has_lean {
        (
            "DEGRADED-NO-LEAN",
            "缺 Lean：证明、公理审计、变异检查均未运行。只能宣称词法/差分层面的结论，不得宣称任何代码已被 Lean 验证。跑 lean-review setup --yes 一键装官方 elan + 钉死工具链后再跑 gates。".to_string(),
        )
    } else if core_pass {
        (
            "PROOF-GATES-PASS",
            "构建与公理审计真跑通过：可宣称所列定理在钉死工具链下成立、只依赖标准三公理。规格意图、未覆盖面与生产代码对齐仍按各门结果逐项声明；抽取/差分未跑的门不得宣称。".to_string(),
        )
    } else {
        (
            "INCOMPLETE",
            "核心门未全部通过：结论只能写到已通过的门为止。".to_string(),
        )
    };
    GatesReport { root: root.display().to_string(), gates, verdict, allowed_claim }
}

pub fn gates_json(r: &GatesReport) -> String {
    let gates: Vec<String> = r
        .gates
        .iter()
        .map(|g| {
            format!(
                "{{\"name\": {}, \"status\": {}, \"detail\": {}}}",
                jstr(g.name),
                jstr(g.status),
                jstr(&g.detail)
            )
        })
        .collect();
    format!(
        "{{\n  \"root\": {},\n  \"verdict\": {},\n  \"allowed_claim\": {},\n  \"gates\": [{}]\n}}",
        jstr(&r.root),
        jstr(r.verdict),
        jstr(&r.allowed_claim),
        gates.join(", ")
    )
}

pub fn print_gates(r: &GatesReport) {
    for g in &r.gates {
        println!("[{}] {}: {}", g.status.to_uppercase(), g.name, g.detail);
    }
    println!();
    println!("结论: {}", r.verdict);
    println!("允许的宣称: {}", r.allowed_claim);
    let _ = jopt(&None); // keep helper referenced for JSON parity
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axiom_output_parsing() {
        let out = "'TcpFrame.decode_encode' depends on axioms: [propext]\n\
                   'foo' does not depend on any axioms\n\
                   'bar' depends on axioms: [propext, sorryAx, Classical.choice]\n";
        let parsed = parse_axiom_output(out);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].1, vec!["propext"]);
        assert!(parsed[1].1.is_empty());
        assert!(parsed[2].1.contains(&"sorryAx".to_string()));
    }

    #[test]
    fn theorem_names_with_namespace() {
        let code = "namespace TcpFrame\ntheorem decode_encode : True := trivial\nend TcpFrame\nlemma helper : True := trivial\n";
        assert_eq!(theorem_names(code), vec!["TcpFrame.decode_encode", "helper"]);
    }

    #[test]
    fn mutant_generation_skips_comments() {
        let src = "-- a < b comment\ndef f (n : Nat) : Bool := n < 10\n";
        let ms = mutants(src, 8);
        assert_eq!(ms.len(), 1);
        assert!(ms[0].1.contains("n <= 10"));
    }

    #[test]
    fn diff_inputs_seeded_and_boundary_first() {
        let a = diff_inputs(20, 42);
        let b = diff_inputs(20, 42);
        assert_eq!(a, b);
        assert_eq!(a[0], "");
        assert_eq!(a.len(), 20);
    }

    #[test]
    fn vacuity_detection() {
        let code = "theorem trivial_spec : True := trivial\ntheorem real : 1 = 1 := rfl\n";
        assert_eq!(vacuity_warnings(code).len(), 1);
    }
}
