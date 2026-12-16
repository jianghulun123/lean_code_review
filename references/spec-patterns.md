# 规格模式库

写性质清单时从这里挑模式。每条性质都要能回答：反例长什么样、边界在哪、变异检查怎么改。下面的 Lean 陈述是草稿形状，具体定义按项目模型调整。

## 1. 往返性质（round-trip）

编码再解码等于原样；序列化、协议分帧、压缩、持久化格式的头号性质。

```lean
theorem decode_encode (p : Payload) (h : p.length ≤ maxPayload) :
    decode (encode p) = .ok p [] := ...
```

配套必查：超限输入被拒绝（不是截断、不是溢出）、不完整输入返回 needMore 且不消费、尾随字节原样保留在 rest 里。只证往返不证拒绝路径，等于没证解析器安全。

## 2. 不变量保持（invariant preservation）

状态机每一步都保持不变量：队列不满溢、余额不为负、权限不放大、引用计数不下溢。

```lean
theorem step_preserves (s : State) (e : Event)
    (h : Invariant s) : Invariant (step s e) := ...
```

配套必查：初始状态满足不变量；不变量强到能推出真正关心的安全结论，而不是只证了一个弱得没用的不变量。

## 3. 安全性质（坏事永不发生）

forbid 优先于 permit、无权限永不放行、未初始化永不使用、已释放永不访问（模型层）。

```lean
theorem forbid_trumps (ps : List Policy) (r : Request)
    (h : ∃ p ∈ ps, p.effect = .forbid ∧ satisfied p r) :
    decide ps r = .deny := ...
```

安全性质要和完整性配对，否则“永远拒绝”也能满足所有安全性质——这是规格写弱的经典形态。

## 4. 完整性（好事在条件下必发生）

满足条件时必须放行/成功/终止。防止实现用一律拒绝、一律报错来“通过”安全性质。

```lean
theorem permit_allows (ps : List Policy) (r : Request)
    (hpermit : ∃ p ∈ ps, p.effect = .permit ∧ satisfied p r)
    (hforbid : ∀ p ∈ ps, p.effect = .forbid → ¬ satisfied p r) :
    decide ps r = .allow := ...
```

## 5. 精化（refinement）

优化实现与简单规格模型输出一致：快速路径对慢速参考、定点算术对实数规格、增量计算对全量重算。

```lean
theorem impl_refines_spec (x : Input) (h : Precondition x) :
    impl x = spec x := ...
```

规格模型要写得比实现简单得多、能独立审查；如果规格和实现一样复杂，精化证明只是把 bug 搬了个家。

## 6. 单调性与顺序无关性

加一条 forbid 不会让 deny 变 allow；策略顺序不影响判定；去重不改变集合语义。权限、配置合并、规则引擎常用。

```lean
theorem deny_monotone (ps : List Policy) (p : Policy) (r : Request)
    (h : decide ps r = .deny) : decide (p :: ps) r = .deny := ...
```

## 7. 无 panic / 无溢出（对抽取模型）

Aeneas 抽取后函数在 Result monad 里，panic 与不终止是显式构造子；性质是“在前置条件下结果必为 ok”。

```lean
theorem no_panic (x : Input) (h : Precondition x) :
    ∃ y, f x = .ok y := ...
```

前置条件必须对应真实调用方的保证；把前置条件写强到调用方根本满足不了，是另一种规格作弊。

## 8. 终止性

Lean 的普通 def 默认要求终止证明；用 partial def 绕开的定义不在证明范围内，审计时要逐个说明。状态机与解析器还要证“消费进度”：每步要么消费字节、要么明确等待，避免活锁式空转。

## 规格自查清单

- 每个边界（空、满、最大、最大+1、不完整）都有性质表态吗？
- 安全与完整性配对了吗？一律拒绝/一律报错能通过全部性质吗？能，就是规格太弱。
- 前置条件是调用方真能保证的吗？结论是用户真关心的吗？
- 变异检查想好了吗：改哪个 `<`、删哪条前置条件，证明应该失败？
- 规格能脱离实现被独立读懂和审查吗？
