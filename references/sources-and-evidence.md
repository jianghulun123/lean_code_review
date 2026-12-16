# 资料来源与证据分级

本 skill 于 2026-12-15 基于下表资料编写，原文下载保存在研究目录（不随 skill 分发，避免版权与体积问题），skill 内只保留提炼结论与链接。工具版本演进快，凡涉及具体版本、子集限制、命令语法的结论，使用前查官方文档当前版。

## 证据分级

- A：官方文档与同行评审/预印本论文，可作结论依据。
- B：工具官方仓库 README、信任基/健全性文档，可作工具能力与限制依据，但注意自述成分。
- C：工业案例报告与经验总结，可作路线与成本校准，不作普遍保证。
- D：博客、教程、二手综述，只作线索，结论须回 A/B 核对。

## 下载清单（2026-12-15 获取，含 sha256 校验记录于研究目录）

| 资料 | 级别 | 用途 | 链接 |
|---|---|---|---|
| Lean Language Reference：Validating a Lean Proof | A | 审计门分层、#print axioms 标准三公理、lean4checker | https://lean-lang.org/doc/reference/4.28.0-rc1/ValidatingProofs/ |
| Theorem Proving in Lean 4（导论） | A | Lean 定位、依赖类型与证明概念 | https://lean-lang.org/theorem_proving_in_lean4/Introduction/ |
| Functional Programming in Lean（命题与证明章） | A | Lean 作为编程语言、Prop/证明/tactic 基础 | https://lean-lang.org/functional_programming_in_lean/Interlude___-Propositions___-Proofs___-and-Indexing/ |
| Aeneas: Rust Verification by Functional Translation（arXiv:2206.07185） | A | 抽取原理、safe 子集、无内部可变性/unsafe 前提 | https://arxiv.org/abs/2206.07185 |
| How We Built Cedar（arXiv:2407.01688） | A/C | 模型+差分测试路线、成本与 bug 数据 | https://arxiv.org/abs/2407.01688 |
| Scaling Verification of Cryptographic Software with Aeneas, Rust, and Lean（arXiv:2609.15648） | A/C | SymCrypt 抽取路线、AI 写证明、成本量级 | https://arxiv.org/abs/2609.15648 |
| A Rust-to-Lean Verification Pipeline with AI Provers（arXiv:2605.30106） | C | 工具链版本漂移、抽取限制的实证 | https://arxiv.org/abs/2605.30106 |
| Verus 论文（arXiv:2303.05491） | A | Rust 演绎验证的规格/证明模式 | https://arxiv.org/abs/2303.05491 |
| hax 信任基与假设文档 | B | 规格错误、覆盖缩小、证明未跑三类翻车；不在范围清单 | https://hax.cryspen.com/manual/faq/trust/ |
| Kani 健全性文档 | B | 有界检查的保证与不检测清单（数据竞争、别名等） | https://model-checking.github.io/kani/soundness.html |

## 未下载、按需查阅

- Aeneas 仓库 README（目标子集与当前限制以仓库为准）：https://github.com/AeneasVerif/aeneas
- hax 仓库（后端状态、支持子集、版本）：https://github.com/pereq-dev/hax
- Creusot 用户指南（契约与循环不变量）：https://guide.creusot.rs/tutorial.html
- Verus 指南：https://verus-lang.github.io/verus/guide/print.html
- Lean 安装与工具链（elan 管理、lean-toolchain 钉版）：https://lean-lang.org/install/

## 使用注意

- 论文中的行数、bug 数、性能数字是特定项目与时点的报告值，只作量级校准。
- 工具子集限制（Aeneas/hax 支持的 Rust 子集、Kani 不检测项）随版本变化，写进报告前查当前文档。
- 二手综述里出现的版本号与“最新状态”最容易过期，不引用为事实。
