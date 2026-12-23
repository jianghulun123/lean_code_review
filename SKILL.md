---
name: lean_code_review
description: Use Lean 4 to review and formally verify code. Triage whether Lean is worth the cost, choose native Lean vs Rust extraction (Charon/Aeneas/hax) vs model-only verification vs Kani/Verus/Creusot/Frama-C/CBMC/TLA+, write specifications and property plans, audit proofs for sorry/native_decide/extra axioms/weak specs, and report what is proved, assumed, and not covered. Use for Lean 代码检查, Lean review, 形式化验证, 用 Lean 证明代码, spec 或定理审查, Aeneas, hax, or checking AI-generated code with machine-checked proofs.
---

# Lean Code Review（用 Lean 检查代码）

Lean 不是 lint，也不是 code review 工具。它不扫描现有代码列 bug 清单。它的工作方式是：先把“正确是什么意思”写成形式规格（spec），再证明代码对**所有**输入满足规格，最后由 Lean 的小 kernel 复查证明。审查一个 Lean 验证时，审的对象有三层，缺一不可：规格是否说对了事、证明是否真的完整、被证明的对象是否就是要上线的代码。

## 不可违反的原则

- 先分诊，再证明。动手前先判断这个模块值不值得 Lean：纯函数、小、规格清楚、错一次代价高、接口稳定，五条占得越多越值得。UI、CRUD、I/O 密集、需求天天变的代码不要上 Lean，用测试、fuzzing 和静态分析。
- 规格先于证明，且规格由人负责。AI 可以写证明，但规格写错或写弱，证明照样通过。规格必须能被独立审查：读规格的人不需要看实现，就能判断它是不是想要的行为。
- 证明的对象必须说清。原生 Lean 代码、从 Rust 抽取的模型、手工翻译的模型、纯设计模型，四者的保证强度完全不同。报告里必须写明证明的是哪一层，以及它和生产代码之间靠什么连接（抽取工具、差分测试、还是什么都没有）。
- 不许用逃生口冒充完成。`sorry`、`admit`、`native_decide`、自加 `axiom`、把定理陈述改弱，都等于没证完。CI 必须能机械地抓住它们，见 `lean-review audit`（或等价的 `scripts/audit_lean.py`）和 `#print axioms` 审计。
- 边界条件是规格的试金石。`<` 与 `<=`、空输入、最大值、溢出、不完整输入，规格必须逐个表态。做变异检查：把实现或规格的边界改一格，证明必须失败；不失败说明规格是空的。
- 工具链钉版本。Lean、Mathlib、Charon、Aeneas、hax 各自演进，版本漂移是真实故障源。`lean-toolchain` 和各工具版本必须锁定并记录，升级要重跑全部证明。
- 结论只说到证据为止。“已证明”后面必须跟：证明了什么性质、在什么假设下、对哪一层代码、没覆盖什么。禁止把“模型被证明”说成“产品被证明”，禁止把有界检查说成全称证明。

## 分诊流程

第零步查工具链并自动降级。优先跑 skill 内置的 Rust CLI `bin/lean-review-windows-x86_64.exe doctor`（Linux 用 `bin/lean-review-linux-x86_64`，零依赖、缺 Lean 也能跑；源码在 `cli/`，`cargo build --release` 自行编译），没有预编译包时用等价的 `scripts/check_toolchain.py`，按检测结果定路线，不要靠人工判断：缺 Lean 时只能做分诊、词法审计与差分/property/fuzz 准备，不得宣称任何代码已被 Lean 验证，并给出 elan 安装提示（Windows 见 `INSTALL_local_agent.md`，重点是确认 `.elan\bin` 进入 PATH 后重开终端）；有 Lean 缺 Charon/Aeneas 时抽取路线不可用，自动降级为模型层证明加差分测试与对齐记录，不得宣称生产代码被证明；hax 不支持原生 Windows，抽取路线在 WSL 里跑。

第一步确认输入：目标代码语言与规模、要查的性质（功能正确、无 panic/溢出、内存安全、协议/状态机、并发、权限）、错一次的代价、规格是否已经存在。用 `lean-review triage`（或等价的 `scripts/triage.py`）做初步评分和路线推荐，再人工修正。

第二步选路线，判据见 `references/tool-selection.md`：

- 核心逻辑能写在 Lean 里，或已有 Lean 模型：原生 Lean，函数与定理同语言。
- 生产代码是 safe Rust 且在抽取子集内：Charon + Aeneas 或 hax 抽取到 Lean 后证明。注意 unsafe、I/O、并发、内部可变性不在子集内，依赖要么一起抽取要么成为显式假设。
- 生产代码在别的语言、只想验证设计：Lean 建模 + 差分随机测试对齐实现（Cedar 的 verification-guided development 路线），未建模部分用 property-based testing。
- Rust 只想查 panic、溢出、unsafe 的 UB：先 Kani（有界模型检查，harness 像测试），不够再考虑 Verus/Creusot 的演绎验证或 Lean 抽取。
- C 代码：Lean 不是入口。查运行时错误用 Frama-C Eva 或 CBMC，证契约用 Frama-C WP + ACSL；Lean 最多做设计模型。
- 并发与协议交错：先 TLA+ 一类模型检查，Lean 证明单个状态转移的性质，两者分工。

第三步写性质清单，不要一上来写证明。每条性质写清：自然语言陈述、形式陈述草稿、为什么重要、反例长什么样。优先顺序：安全性质（坏事永不发生）→ 往返/精化性质（encode∘decode = id、实现精化规格）→ 完整性（好事在条件下必发生）→ 等价性（两种实现一致）。模板见 `templates/property-plan.md`，模式库见 `references/spec-patterns.md`。

第四步实现与证明。小步推进：先让模型可执行并用 `#eval` 和例子测试规格本身，再逐条证明。证明卡住时先怀疑规格或模型定义，而不是硬堆 tactic。AI 生成的证明必须过 kernel，AI 生成的规格必须过人。

第五步过审计门，全部机械可查，见 `references/review-gates.md`；优先用 `lean-review gates <路径>` 真跑（构建、公理审计、变异、抽取、差分五门，`--extract-cmd`/`--diff-a`/`--diff-b` 指定项目命令）：

- `lake build` 在钉死的工具链下干净通过，无 warning 掩盖的 sorry。
- `lean-review audit`（或 `scripts/audit_lean.py`）扫描无 `sorry`/`admit`/`native_decide`/自加 axiom；`unsafe`、`partial`、`opaque`、`@[extern]` 逐个有书面理由。
- 每个关键定理 `#print axioms` 只依赖标准三公理 `propext`、`Classical.choice`、`Quot.sound`（或无公理）。
- 变异检查：改一格边界、删一条前置条件、把结论改弱，至少一种变异应让证明失败，并记录结果。
- 差分测试与对齐记录：模型层证明必备。模型与生产实现喂同一批随机输入，输出必须一致；不一致即 bug 在某一边。每次运行填对齐记录（模型/实现版本、生成分布、规模与种子、不一致归因、未覆盖面），缺记录不得宣称生产代码被证明，模板见 `references/review-gates.md` 门 5。
- 覆盖声明：列出没被抽取、没被建模、被假设掉的部分，逐项说明靠什么兜底（测试、fuzz、人工审查、还是没人兜底）。

第六步写报告，用 `templates/review-report.md`。结论先行：证明了什么、假设了什么、没覆盖什么、残余风险、建议下一步。审查别人的 Lean 验证时，同样按这四格输出，并指出规格强度问题优先于证明技巧问题。

## 审查已有 Lean 验证时的检查顺序

1. 读规格，不读证明。规格是否可独立判断对错？前置条件是否强到把有趣输入都排除在外？结论是否弱到平凡成立（例如只证了输出非空、没证输出正确）？
2. 查逃生口。跑 `lean-review audit <路径>`（或 `scripts/audit_lean.py`），缺 Lean 工具链时用 `lean-review review <路径> --report 报告.md` 一键得到降级结论与报告骨架，查 sorry、native_decide、axiom、unsafe、partial def 是否混进被证明的定义。
3. 查公理。关键定理 `#print axioms`，多出标准三公理之外的任何东西都要解释；出现 `sorryAx` 即未完成。
4. 查对象。被证明的定义和生产代码是什么关系？抽取生成的代码有没有被手改？生成代码与源代码是否在 CI 里做一致性检查（重新抽取后 diff 为空）？
5. 查假设。外部函数、依赖库、硬件行为是怎么建模的？假设清单是否完整，假设本身是否被测试或审查过？
6. 查变异。亲手改一格边界重跑，证明是否如期失败？
7. 最后才看证明本身的可维护性：lemma 划分、命名、构建时间、升级工具链的成本。

## 红旗清单

- 规格和实现是同一个人（或同一个 AI）一次写完、互相迁就，没有独立审查。
- 定理陈述里前置条件多到结论几乎空真，或结论只说“不崩溃”却宣传成功能正确。
- 证明里有 sorry 还标称已验证；或用 native_decide 把计算信任转移给编译器却不声明。
- 把 LLM 翻译出的 Lean 模型当成原代码证明，中间没有差分测试。
- 抽取范围悄悄缩小：难抽的函数被排除、被 stub、被 axiom 掉，覆盖声明里不提。
- 工具链不钉版本，证明在某台机器上过、在 CI 上不过，或反过来。
- 用 Lean 证明性能、时序、侧信道、并发交错——这些不在它的保证范围内，需要别的工具或测量。
- 为证明方便把生产代码改成不可读的样子，且没有性能与可维护性的复测。

出现红旗时先停下来，把保证强度降到证据能支撑的说法，再继续。

## 成本预期

给用户估成本时说清三笔账：规格成本（把需求说到数学精度，通常是最被低估的一笔）、证明成本（随性质难度和代码形状变化，循环不变量和归纳是主要开销）、维护成本（代码每次改动都要重跑抽取与证明，工具链升级要修证明）。工业案例的量级感：Cedar 的 Lean 模型约 1.7k 行、证明约 5.7k 行，生产 Rust 靠差分测试对齐；SymCrypt 的 Aeneas+Lean 验证是 237 KLOC Lean 对 16.7 KLOC Rust。个人项目只应挑小核心，目标是几百行模型加几条关键定理。

## 参考文件

- `references/tool-selection.md`：按语言、性质、保证强度选工具的矩阵与判据。
- `references/spec-patterns.md`：常用性质模式（往返、不变量保持、解析器安全、状态机、权限单调性、精化）与 Lean 陈述草稿。
- `references/review-gates.md`：审计门细节、公理审计、变异检查、差分测试、CI 配置要点。
- `references/cases.md`：Cedar、SymCrypt、zkEVM Rust-to-Lean 流水线等工业案例的路线与教训。
- `references/sources-and-evidence.md`：资料来源、证据分级、下载清单与版本注意事项。
- `examples/tcp-frame/TcpFrame.lean`：长度前缀分帧模型加四条定理，已在 Lean 4.36.0 下验证，公理审计只依赖 propext；含变异检查说明。
- `templates/property-plan.md`、`templates/review-report.md`、`templates/alignment-record.md`：性质清单、审查报告与模型—生产代码对齐记录模板。模型层证明必须配差分测试和对齐记录，见 `references/review-gates.md` 门 5。

## Available connectors

- 本 skill 不需要任何 connector。内置零依赖 Rust CLI `lean-review`（源码 `cli/`，预编译包 `bin/`：Windows exe 与 Linux 静态二进制），命令 doctor/triage/audit/review/gates/setup/help，缺 Lean 时 `setup --yes` 一键下载官方 elan 并装钉死工具链（不加 --yes 只打印计划），全部支持 `--json`，缺 Lean 工具链时也能做降级审查；`gates` 在工具链齐全时真跑五道审计门（构建证明、#print axioms 公理断言、变异查规格强度、抽取命令、种子差分执行），缺工具的门 skip 并降级结论，规格意图仍归人负责；`scripts/` 下三个纯 Python 标准库脚本是语义等价的参考实现。真正跑证明需要本地安装 Lean 4（elan 管理工具链，Windows 可直接执行的安装与 PATH 修复步骤见 `INSTALL_local_agent.md`）；Rust 抽取路线另外需要 Charon/Aeneas 或 hax，版本必须与 Lean 工具链对齐并锁定，缺失时按第零步自动降级。
