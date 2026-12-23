# Lean Code Review Skill

用 Lean 4 检查代码的形式化验证 skill，面向 AI agent 使用：先分诊一个模块值不值得证明，再选路线、写规格、过审计门，最后报告“证明了什么、假设了什么、没覆盖什么”。

Lean 不是 lint，也不是 code review 工具。它证明的是人写下的规格对所有输入成立，并由 Lean 的 kernel 复查证明；规格写错或写弱，证明照样能通过。所以这个 skill 的核心不是“怎么证”，而是三件事：**选对对象、写对规格、让“已证明”可机械复查**。

## 路线选择

| 情形 | 路线 |
|---|---|
| 核心逻辑可写在 Lean 里 | 原生 Lean 4，函数与定理同语言 |
| safe Rust 纯核心，要功能正确 | Charon + Aeneas 或 hax 抽取到 Lean 后证明 |
| 设计/协议建模，生产代码在别的语言 | Lean 模型 + 差分随机测试对齐实现（Cedar 路线） |
| Rust 查 panic / 溢出 / unsafe UB | 先 Kani（有界模型检查），再考虑 Verus / Creusot |
| C 代码 | Frama-C Eva/WP 或 CBMC；Lean 只做设计模型 |
| 并发交错、分布式协议 | TLA+ 模型检查，Lean 证单步性质 |
| UI、CRUD、需求快变 | 不上形式化：测试 + fuzzing + 静态分析 |

## 结构

```text
lean_code_review/
├── SKILL.md                        # 分诊流程、原则、审查顺序、红旗清单
├── skill.yaml                      # skill 元数据与触发描述
├── references/
│   ├── tool-selection.md           # 工具矩阵与判据
│   ├── spec-patterns.md            # 性质模式库与规格自查
│   ├── review-gates.md             # 审计门与 CI 顺序
│   ├── cases.md                    # Cedar / SymCrypt / zkEVM / hax 案例
│   └── sources-and-evidence.md     # 资料来源与证据分级
├── cli/                            # lean-review Rust CLI 源码（零依赖）
├── bin/                            # 预编译包：Windows exe / Linux 静态二进制
├── scripts/                        # 语义等价的 Python 参考实现
│   ├── check_toolchain.py          # 工具链检查与路线自动降级
│   ├── triage.py                   # 模块分诊评分与路线推荐
│   └── audit_lean.py               # Lean 项目逃生口扫描
├── examples/tcp-frame/             # 已验证的长度前缀分帧模型
├── templates/                      # 性质清单与审查报告模板
└── tests/                          # 脚本测试
```

## 快速试用

缺 Lean 工具链也能先审查：内置零依赖 Rust CLI `lean-review`（预编译包在 `bin/`（GitHub 仓库只含源码，二进制随 skill zip 分发，也可自行编译），Windows 用 `bin/lean-review-windows-x86_64.exe`，Linux 用 `bin/lean-review-linux-x86_64`；也可 `cd cli && cargo build --release` 自行编译）。`scripts/` 下是语义等价的纯 Python 参考实现。

```bash
# 一键审查：doctor 降级判定 + 词法审计 + 结论与允许宣称（缺 Lean 时明确降级）
bin/lean-review-linux-x86_64 review examples/tcp-frame --report report.md

# 缺 Lean 时一键补齐：官方 elan + 钉死工具链（不加 --yes 只打印计划）
bin/lean-review-linux-x86_64 setup --yes

# 真跑审计门：构建证明 + 公理断言 + 变异查规格 + 抽取 + 差分执行
bin/lean-review-linux-x86_64 gates examples/tcp-frame \
  --diff-a ./model-bin --diff-b ./prod-bin --diff-cases 1000

# 工具链检查：缺 Lean/Charon 时自动降级并提示
bin/lean-review-linux-x86_64 doctor
python3 scripts/check_toolchain.py

# 分诊：这个 Rust 解析器核心值得上 Lean 吗？
python3 scripts/triage.py --language rust --pure --loc 200 \
  --consequence 5 --spec-clarity 4 --stability 4 --parser

# 审计：Lean 项目里有没有 sorry / native_decide / 自加 axiom？
python3 scripts/audit_lean.py examples/tcp-frame --require-axiom-audit

# 跑测试
python3 tests/test_lean_code_review.py
```

真正跑证明需要安装 Lean 4（elan 管理工具链）。Windows 可直接执行的 PowerShell 安装与 `.elan\bin` PATH 修复步骤、缺工具时的自动降级表，见 `INSTALL_local_agent.md`。

```bash
cd examples/tcp-frame
lean TcpFrame.lean
```

## 审计门

“已证明”必须能被 CI 机械复查，缺一不可：

1. `lake build` 在钉死的工具链版本下干净通过
2. `audit_lean.py` 无 fail：无 `sorry` / `admit` / `native_decide` / 自加 `axiom`
3. 关键定理 `#print axioms` 只依赖标准三公理 `propext`、`Classical.choice`、`Quot.sound`
4. 变异检查：改一格边界（`<` 改 `<=`），证明必须失败
5. 差分测试与对齐记录：模型层证明必备，缺记录不得宣称生产代码被证明
6. 抽取一致性：重新抽取后 diff 为空（抽取路线）
7. 覆盖与假设声明：没覆盖的逐项写清靠什么兜底

## 示例验证状态

`examples/tcp-frame/TcpFrame.lean` 已在 Lean 4.36.0 下验证：5 条定理（往返、超限拒绝、不完整等待、空输入、编码长度）全部通过，公理审计只依赖 `propext`；把 `rest.length < n` 变异为 `≤` 后往返定理证明失败且出现 `sorryAx`，说明规格钉住了完整/不完整的边界。这是模型层证明，不是对任何生产实现的证明；接到生产代码的路线见 `references/tool-selection.md`。

## 安装到本地 Agent

把整个 `lean_code_review/` 文件夹放进本地 Agent 的 skills 目录（例如 `~/.claude/skills/` 或 `~/.codex/skills/`），新开会话即可，详见 `INSTALL_local_agent.md`。

## 资料来源

基于 Lean 官方文档、hax/Kani 官方文档与 Aeneas、Cedar、SymCrypt、Rust-to-Lean 流水线、Verus 等论文编写，来源与证据分级见 `references/sources-and-evidence.md`。工具版本演进快，涉及具体版本与子集限制的结论使用前请查官方文档当前版。
