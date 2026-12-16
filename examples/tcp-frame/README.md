# 示例：长度前缀分帧模型

`TcpFrame.lean` 是一个纯 Lean 模型，演示小核心验证的形状：纯函数、清楚规格、四条定理（往返、超限拒绝、不完整等待、空输入）加编码长度。

运行（需要 Lean 4，elan 管理工具链，版本钉在 `lean-toolchain`）：

```bash
lean TcpFrame.lean
```

预期输出三行公理审计，每条定理只依赖 `propext`（标准三公理之一），无 `sorryAx`。

变异检查（已验证）：把 `decode` 里的 `rest.length < n` 改成 `rest.length ≤ n` 后重新运行，往返定理证明失败（unsolved goals），公理审计出现 `sorryAx`。这说明规格钉住了完整/不完整的边界；如果变异后仍能通过，规格就是空的。

注意这是模型层证明：它证明的是这个 Lean 模型，不是任何 C/Rust 生产实现。要把保证接到生产代码上，Rust 走 Charon+Aeneas/hax 抽取，其他语言走差分测试对齐，见 skill 的 `references/tool-selection.md`。
