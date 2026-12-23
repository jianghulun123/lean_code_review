//! One-command toolchain bootstrap: install elan + pinned Lean.
//!
//! Safety contract: without `--yes` this only prints the plan.
//! With `--yes` it downloads the official elan installer from
//! elan.lean-lang.org and runs it, installs the pinned toolchain,
//! fixes the user PATH on Windows, and verifies `lean --version`.
//! The proof work is then done by real Lean, not by this CLI.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::gates::{run_cmd, run_shell};
use crate::{elan_bin_dir, jstr, path_contains, which};

pub const DEFAULT_TOOLCHAIN: &str = "leanprover/lean4:v4.36.0";

pub struct SetupReport {
    pub already_installed: bool,
    pub executed: bool,
    pub success: bool,
    pub plan: Vec<String>,
    pub detail: String,
}

pub fn plan_steps(toolchain: &str, windows: bool) -> Vec<String> {
    if windows {
        vec![
            "curl.exe -O --location https://elan.lean-lang.org/elan-init.ps1".into(),
            "powershell -ExecutionPolicy Bypass -File .\\elan-init.ps1 -y --default-toolchain none".into(),
            format!("%USERPROFILE%\\.elan\\bin\\elan.exe toolchain install {toolchain}"),
            format!("%USERPROFILE%\\.elan\\bin\\elan.exe default {toolchain}"),
            "把 %USERPROFILE%\\.elan\\bin 加入用户 PATH（幂等，已存在不重复加）".into(),
            "验证 lean --version / lake --version（重开终端后 PATH 生效）".into(),
        ]
    } else {
        vec![
            "curl https://elan.lean-lang.org/elan-init.sh -sSf -o elan-init.sh".into(),
            "sh elan-init.sh -y --default-toolchain none".into(),
            format!("~/.elan/bin/elan toolchain install {toolchain}"),
            format!("~/.elan/bin/elan default {toolchain}"),
            "确认 ~/.elan/bin 进入 PATH（安装器写 shell 配置；当前终端 source ~/.elan/env）".into(),
            "验证 lean --version / lake --version".into(),
        ]
    }
}

fn lean_version_at(bin_dir: &Path) -> Option<String> {
    let exe = if cfg!(windows) { "lean.exe" } else { "lean" };
    let path = bin_dir.join(exe);
    if !path.exists() {
        return None;
    }
    let out = run_cmd(&path, &["--version"], Path::new("."), None, 30);
    if out.success {
        out.stdout.lines().next().map(|l| l.trim().to_string())
    } else {
        None
    }
}

pub fn run_setup(toolchain: &str, yes: bool, timeout: u64) -> SetupReport {
    let windows = cfg!(windows);
    let plan = plan_steps(toolchain, windows);
    // Already have a working lean on PATH?
    if let Some(lean) = which("lean") {
        let out = run_cmd(&lean, &["--version"], Path::new("."), None, 30);
        if out.success {
            return SetupReport {
                already_installed: true,
                executed: false,
                success: true,
                plan,
                detail: format!(
                    "Lean 已可用: {} ({})。如需钉版本，在项目里写 lean-toolchain 并跑 elan toolchain install {toolchain}",
                    lean.display(),
                    out.stdout.lines().next().unwrap_or("").trim()
                ),
            };
        }
    }
    if !yes {
        return SetupReport {
            already_installed: false,
            executed: false,
            success: false,
            plan,
            detail: "未执行：加 --yes 后才会下载官方 elan 安装器并运行。".into(),
        };
    }
    // Execute.
    let tmp = env::temp_dir().join(format!("lean-review-setup-{}", std::process::id()));
    if fs::create_dir_all(&tmp).is_err() {
        return SetupReport {
            already_installed: false,
            executed: true,
            success: false,
            plan,
            detail: format!("无法创建临时目录 {}", tmp.display()),
        };
    }
    let mut log: Vec<String> = Vec::new();
    let install_result: Result<(), String> = (|| {
        if windows {
            let dl = run_shell(
                "curl.exe -O --location https://elan.lean-lang.org/elan-init.ps1",
                &tmp, None, timeout,
            );
            if !dl.success {
                return Err(format!("下载 elan-init.ps1 失败: {}", dl.stderr));
            }
            log.push("已下载 elan-init.ps1".into());
            let inst = run_shell(
                "powershell -ExecutionPolicy Bypass -File .\\elan-init.ps1 -y --default-toolchain none",
                &tmp, None, timeout,
            );
            if !inst.success {
                return Err(format!("elan 安装器失败:\n{}{}", inst.stdout, inst.stderr));
            }
            log.push("elan 安装完成".into());
        } else {
            let dl = run_shell(
                "curl https://elan.lean-lang.org/elan-init.sh -sSf -o elan-init.sh",
                &tmp, None, timeout,
            );
            if !dl.success {
                return Err(format!("下载 elan-init.sh 失败: {}", dl.stderr));
            }
            log.push("已下载 elan-init.sh".into());
            let inst = run_shell(
                "sh elan-init.sh -y --default-toolchain none",
                &tmp, None, timeout,
            );
            if !inst.success {
                return Err(format!("elan 安装器失败:\n{}{}", inst.stdout, inst.stderr));
            }
            log.push("elan 安装完成".into());
        }
        let ebin = elan_bin_dir();
        let elan = ebin.join(if windows { "elan.exe" } else { "elan" });
        if !elan.exists() {
            return Err(format!("安装后找不到 {}", elan.display()));
        }
        let tc = run_cmd(&elan, &["toolchain", "install", toolchain], &tmp, None, timeout);
        if !tc.success {
            return Err(format!("elan toolchain install {toolchain} 失败:\n{}{}", tc.stdout, tc.stderr));
        }
        log.push(format!("工具链 {toolchain} 安装完成"));
        let def = run_cmd(&elan, &["default", toolchain], &tmp, None, 60);
        if !def.success {
            return Err(format!("elan default 失败:\n{}{}", def.stdout, def.stderr));
        }
        log.push("已设为默认工具链".into());
        if windows && !path_contains(&ebin) {
            let ps = format!(
                "$elanBin = '{}'; $userPath = [Environment]::GetEnvironmentVariable('Path','User'); \
                 if (($userPath -split ';') -notcontains $elanBin) {{ \
                 [Environment]::SetEnvironmentVariable('Path', \"$userPath;$elanBin\", 'User') }}",
                ebin.display()
            );
            let out = run_shell(&format!("powershell -Command \"{ps}\""), &tmp, None, 60);
            if out.success {
                log.push("已把 .elan\\bin 加入用户 PATH（重开终端生效）".into());
            } else {
                log.push(format!("PATH 自动修复失败，请手动加入 {}: {}", ebin.display(), out.stderr));
            }
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&tmp);
    match install_result {
        Err(e) => SetupReport {
            already_installed: false,
            executed: true,
            success: false,
            plan,
            detail: format!("{}\n失败: {e}", log.join("\n")),
        },
        Ok(()) => {
            let ebin = elan_bin_dir();
            match lean_version_at(&ebin) {
                Some(v) => SetupReport {
                    already_installed: false,
                    executed: true,
                    success: true,
                    plan,
                    detail: format!(
                        "{}\n验证通过: {} ({v})。{}",
                        log.join("\n"),
                        ebin.join(if windows { "lean.exe" } else { "lean" }).display(),
                        if path_contains(&ebin) {
                            "PATH 已包含 .elan bin，可直接跑 lean-review gates。"
                        } else if windows {
                            "重开终端后 PATH 生效，再跑 lean-review gates。"
                        } else {
                            "当前终端先 source ~/.elan/env，或重开终端，再跑 lean-review gates。"
                        }
                    ),
                },
                None => SetupReport {
                    already_installed: false,
                    executed: true,
                    success: false,
                    plan,
                    detail: format!("{}\n安装步骤完成但 lean --version 验证失败，请跑 lean-review doctor 排查。", log.join("\n")),
                },
            }
        }
    }
}

pub fn setup_json(r: &SetupReport) -> String {
    let plan: Vec<String> = r.plan.iter().map(|p| jstr(p)).collect();
    format!(
        "{{\n  \"already_installed\": {},\n  \"executed\": {},\n  \"success\": {},\n  \"plan\": [{}],\n  \"detail\": {}\n}}",
        r.already_installed,
        r.executed,
        r.success,
        plan.join(", "),
        jstr(&r.detail)
    )
}

pub fn print_setup(r: &SetupReport) {
    if r.already_installed {
        println!("{}", r.detail);
        return;
    }
    println!("安装计划（官方 elan + 钉死工具链）:");
    for (i, step) in r.plan.iter().enumerate() {
        println!("  {}. {step}", i + 1);
    }
    println!();
    println!("{}", r.detail);
}

pub fn temp_home_hint() -> PathBuf {
    env::temp_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_mentions_official_source_and_toolchain() {
        let win = plan_steps(DEFAULT_TOOLCHAIN, true);
        assert!(win[0].contains("elan.lean-lang.org/elan-init.ps1"));
        assert!(win.iter().any(|s| s.contains(DEFAULT_TOOLCHAIN)));
        let unix = plan_steps(DEFAULT_TOOLCHAIN, false);
        assert!(unix[0].contains("elan.lean-lang.org/elan-init.sh"));
    }
}
