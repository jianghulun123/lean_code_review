# 安装到本地 Agent

把整个 `lean_code_review/` 文件夹放进本地 Agent 的 skills 目录（例如 `~/.claude/skills/` 或 `~/.codex/skills/`），新开会话即可。skill 本体是 Markdown 方法论加两个纯 Python 标准库脚本，无需 pip 安装。

可选依赖（真正跑证明时才需要）：

- Lean 4：通过 elan 安装，https://lean-lang.org/install/ ；项目里用 `lean-toolchain` 钉版本。
- Rust 抽取路线：Charon + Aeneas 或 hax，版本必须与 Lean 工具链对齐并锁定，见 `references/tool-selection.md`。
- 替代路线按需：Kani、Verus、Creusot、Frama-C、CBMC、TLA+。

验证安装：

```bash
python3 lean_code_review/tests/test_lean_code_review.py
python3 lean_code_review/scripts/audit_lean.py lean_code_review/examples/tcp-frame --require-axiom-audit
```
