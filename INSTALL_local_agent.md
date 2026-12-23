# 安装到本地 Agent

把整个 `lean_code_review/` 文件夹放进本地 Agent 的 skills 目录（例如 `~/.claude/skills/` 或 `~/.codex/skills/`；Windows 上是 `%USERPROFILE%\.claude\skills\` 一类路径），新开会话即可。skill 本体是 Markdown 方法论加内置 Rust CLI 与纯 Python 参考脚本，无需 pip 安装。

先跑工具链检查，它会告诉你这台机器实际能走哪条路线，缺工具时自动给出降级路线与提示。优先用内置的零依赖 Rust CLI `lean-review`（缺 Lean、缺 Python 都能跑；预编译包随 skill zip 分发，GitHub 仓库只含 `cli/` 源码）：

```powershell
# Windows
.\lean_code_review\bin\lean-review-windows-x86_64.exe doctor
.\lean_code_review\bin\lean-review-windows-x86_64.exe review <项目路径> --report report.md
```

```bash
# Linux（macOS 或其他平台：cd lean_code_review/cli && cargo build --release）
./lean_code_review/bin/lean-review-linux-x86_64 doctor
# 或等价的 Python 参考实现
python3 lean_code_review/scripts/check_toolchain.py
```

`lean-review` 命令：`doctor` 降级判定、`triage` 分诊、`audit` 词法审计、`review` 一键审查并生成报告骨架、`gates` 真跑审计门、`help <命令>` 看详情；全部支持 `--json` 给 agent 用。`gates` 在工具链齐全时真执行：lake build/逐文件 lean 编译、生成 `#print axioms` 探针并断言只依赖标准三公理、边界变异查规格强度（存活即警告规格太弱）、抽取（`--extract-cmd` 或 cargo-hax 自动）、种子差分执行（`--diff-a/--diff-b` 两命令读 stdin hex 比 stdout，或 `--diff-cmd` harness）。缺工具的门 skip 并降级结论，绝不冒充跑过证明；规格意图本身仍归人审查，变异全杀只证明规格钉住了被变异的边界。

## 装 Lean（elan）

最省事：`lean-review setup --yes` 一键完成下面全部步骤（下载官方 elan 安装器、装钉死工具链 `leanprover/lean4:v4.36.0`、Windows 自动修用户 PATH、验证版本）；不加 `--yes` 只打印计划。手动步骤如下，供排查或离线环境参考。

不要直接装 lean/lake，先装 elan（Lean 的版本管理器，类似 rustup）：它把 `lean`/`lake` 放进 `.elan\bin`（Windows）或 `~/.elan/bin`，并按项目里的 `lean-toolchain` 自动选择、必要时下载对应 Lean 版本。前提是机器上有 git。

### Windows（PowerShell）

在 PowerShell 里逐行执行（官方要求 Command Prompt 或 PowerShell ≥ 7.4.1；注意用 `curl.exe`，避免 Windows PowerShell 5.1 里 `curl` 是 `Invoke-WebRequest` 别名的问题）：

```powershell
curl.exe -O --location https://elan.lean-lang.org/elan-init.ps1
powershell -ExecutionPolicy Bypass -File .\elan-init.ps1
Remove-Item .\elan-init.ps1
```

安装器问安装方式时选默认（把 elan 装到 `%USERPROFILE%\.elan`）。`-ExecutionPolicy Bypass` 只对这一次运行这个脚本生效，不改系统策略。

装完**关掉并重开终端**，然后验证——这一步不能省，`.elan\bin` 没进 PATH 时新终端找不到 `lean`：

```powershell
elan --version
lean --version
lake --version
where.exe lean
```

`where.exe lean` 应指向 `%USERPROFILE%\.elan\bin\lean.exe`。如果报“无法识别 lean”，说明 `%USERPROFILE%\.elan\bin` 不在 PATH 里，用下面这段幂等脚本把它加进**用户** PATH（已存在则不重复加），然后重开终端再验证：

```powershell
$elanBin = Join-Path $env:USERPROFILE ".elan\bin"
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (($userPath -split ";") -notcontains $elanBin) {
    [Environment]::SetEnvironmentVariable("Path", "$userPath;$elanBin", "User")
    Write-Host "已加入用户 PATH: $elanBin，请重开终端"
} else {
    Write-Host "已在用户 PATH 中: $elanBin"
}
# 当前终端立即生效（不等重开）：
$env:Path = "$elanBin;$env:Path"
lean --version
```

### Linux / macOS

```bash
curl https://elan.lean-lang.org/elan-init.sh -sSf | sh
source "$HOME/.elan/env"
lean --version && lake --version
```

`source ~/.elan/env` 让当前终端立即找到 lean；新终端靠安装器写入 shell 配置的 PATH。若新终端仍找不到，把 `export PATH="$HOME/.elan/bin:$PATH"` 加进 shell 配置文件。

### 钉版本并验证示例

项目用 `lean-toolchain` 钉 Lean 版本（本 skill 示例钉 `leanprover/lean4:v4.36.0`），elan 会在该目录自动下载对应工具链。验证整条链：

```bash
cd lean_code_review/examples/tcp-frame
lean TcpFrame.lean
```

预期输出三行公理审计，每条定理只依赖 `propext`。

## 缺少工具时的自动降级

跑 `lean-review doctor` 或 `scripts/check_toolchain.py`（可加 `--need lean` 或 `--need extraction --strict` 做 CI 门），按检测结果降级，不要靠人工判断：

| 检测结果 | 可用路线 | 允许的宣称 |
|---|---|---|
| lean + Charon/Aeneas（或 cargo-hax）齐全 | 原生 Lean / 模型证明 / Rust 抽取证明 | 按审计门逐项宣称 |
| 有 lean，缺 Charon/Aeneas | 模型层证明 + 差分测试 + 对齐记录 | 只能宣称模型被证明；**不得宣称生产代码被证明** |
| 缺 lean | 分诊、词法审计、property/fuzz/差分测试准备 | **不得宣称任何代码已被 Lean 验证**；先装 elan |

注意平台限制：hax 不支持原生 Windows，抽取路线请在 WSL 里跑；Charon/Aeneas 也建议先在 WSL 验证与 Lean 工具链的版本对齐，再决定是否折腾原生 Windows。版本必须与 Lean 工具链对齐并锁定，见 `references/tool-selection.md`。

替代路线按需安装：Kani、Verus、Creusot、Frama-C、CBMC、TLA+。

## 验证安装

```bash
python3 lean_code_review/scripts/check_toolchain.py
python3 lean_code_review/tests/test_lean_code_review.py
python3 lean_code_review/scripts/audit_lean.py lean_code_review/examples/tcp-frame --require-axiom-audit
```
