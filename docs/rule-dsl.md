# JSON 规则语言 v1

[项目首页](../README.md) · [规则引擎设计](rule-engine.md) · [混合 ECS 与存档](hybrid-ecs.md)

**已实现的范围**　配置文件可以定义初始网格、组件、实体，以及每一步怎样检查条件和产生效果。框架用 Rust 提供算子。配置者在已有算子内组合规律，无需重新编译程序。下面的命令面向开发者和配置者，完整文件及调试输出属于服务端数据。

## 从一条规则开始

下面是完整的世界配置。中间格的左右邻居都是 9，满足条件后变成 6。一步结果为 `[9, 6, 9]`。

```json
{
  "width": 3, "height": 1, "cells": [9, 4, 9],
  "program": {
    "version": 1,
    "rules": [{
      "id": "activate",
      "target": { "scope": "cells" },
      "when": [
        { "op": "eq", "args": [{ "op": "cell" }, 4] },
        { "op": "eq", "args": [{ "op": "count4", "args": [9] }, 2] }
      ],
      "effects": [{ "op": "set_cell", "value": 6 }]
    }]
  }
}
```

在仓库根目录运行以下命令。最后两条的路径可换成自己的文件。校验成功返回 0，失败返回非零。单独校验不推进时间，也不会发现所有依赖运行时数据的错误。

```powershell
cargo run --locked -p myworld-core --example hybrid -- --operators
cargo run --locked -p myworld-core --example hybrid -- --check crates/myworld-core/examples/hybrid.json
cargo run --locked -p myworld-core --example hybrid -- crates/myworld-core/examples/oscillator.json 4
```

[hybrid.json](../crates/myworld-core/examples/hybrid.json) 把阈值放到实体的组件字段中。[alternate.json](../crates/myworld-core/examples/alternate.json) 更换组件并增加字段。[oscillator.json](../crates/myworld-core/examples/oscillator.json) 只使用格子，展示三条规则如何组合出[四步周期](rules.md)。

## 世界与规则

- `width`、`height` 是正整数。`cells` 按从上到下、从左到右的顺序铺满网格，左上角为 (0, 0)。每格存一个 0 到 255 的整数。
- 可选的 `schemas` 数组声明组件的 `name`、`version` 和 `fields`。每个字段有 `name` 和 `kind`。可选的 `entities` 数组中，每个实体提供 `components` 和可选的 `position`。组件实例提供名称、版本和完整的 `values`。
- `program.version` 固定为 1。`program.rules` 是规则数组。`conflict` 由整个程序共用，只有选择 `random` 时才需提供 `seed`。

| 每条规则的字段 | 含义 |
| --- | --- |
| `id` | 非空且唯一的字符串，供启停引用和同优先级裁决使用 |
| `target` | `{"scope":"cells"}` 遍历格子。`{"scope":"entities","component":"resonance","version":1}` 遍历拥有指定组件且有位置的实体 |
| `when` | 布尔表达式数组，依次检查，遇到假就停止。空数组表示总是满足 |
| `effects` | 至少一项效果，同一次匹配不能写同一目标两次 |
| `enabled` | 初始是否启用，默认 `true`。停用的规则也要通过校验 |
| `every` | 正整数，默认 1。按即将提交的步号触发，3 表示第 3、6、9 步等 |
| `atomic` | 默认 `true`，一次匹配的所有写入共同参与裁决 |
| `priority` | 有符号 32 位整数，默认 0，仅在优先级策略下使用 |

## 表达式和效果

可直接写入整数 `int`（有符号 64 位）、布尔值 `bool` 和不含空字符的文本 `text`。实体规则可用 `{"field":"threshold"}` 读取当前实体所匹配组件的字段。算子调用写成 `{"op":"lt","args":[{"field":"score"},10]}`，无参数时可省略 `args`。参数先全部求值，类型必须与算子签名一致。

| 算子 | 输入与结果 |
| --- | --- |
| `cell`、`x`、`y`、`tick` | 无参数，返回当前位置的格子编号、坐标分量或即将提交的步号。时间只读 |
| `count4`、`count8` | 输入状态编号，返回上下左右或包含对角方向的同状态邻居数。忽略中心和越界位置 |
| `eq`、`lt` | 前者比较两个同类型的值是否相等，后者判断第一个整数是否小于第二个整数 |
| `not`、`and`、`or` | 分别对一个、两个、两个布尔值运算 |
| `add`、`sub` | 两个整数相加或相减，超出范围时报错 |

| 效果示例 | 目标与类型 |
| --- | --- |
| `{"op":"set_cell","value":9}` | 当前格子，结果必须在 0 到 255 之间 |
| `{"op":"set_field","field":"label","value":"已激发"}` | 当前实体匹配组件的字段，类型须相同 |
| `{"op":"add_field","field":"score","value":1}` | 当前实体匹配组件的整数字段，值为增量 |
| `{"op":"set_enabled","rule":"activate","value":false}` | 已声明规则的启用标记，布尔值。从下一步起影响执行 |

所有 `value` 都可用表达式。加载时会检查组件版本、字段、算子签名、效果类型、规则引用和状态编号字面量。若把示例的 `threshold` 引用改成 `typo`，错误路径 `rule[activate].when[2].args[1]` 指向第三个条件的第二个参数。

## 结算和错误处理

单次 `step()` 只推进自然演化阶段。所有条件和效果都读取进入这一步时的状态。框架收集写入请求，处理冲突，检查最终数值，再统一提交并推进时钟。同一格、同一实体的同一组件字段、同一规则的启用标记分别构成独立写入目标。即使赋值相同，重复写入仍参与冲突裁决。

| `conflict` | 同一目标收到多个请求时 |
| --- | --- |
| `cancel`（默认） | 按全部原始请求判定，所有竞争该目标的请求都取消 |
| `merge` | 同一目标全部是 `add_field` 时合并增量，以 128 位整数累加后检查最终结果。其他冲突按取消处理 |
| `priority` | 从高到低依次占用目标。同级按规则 ID 字典序，再按格子行序或实体 ID 升序处理 |
| `random` | 必须给出无符号 64 位 `seed`。以该种子初始化 ChaCha8，按步号选择随机流，打乱候选组后依次占用目标 |

默认一次匹配只要有一个目标冲突，整组就不能提交。设置 `atomic: false` 后各效果独立裁决。例子是两个同格实体各自想改格子并给自己加一分。使用 `cancel` 时，默认两者都不加分，关闭原子性后两者都加一分，格子仍不变。

运行时发生整数溢出、非法状态、算子报错或超出预算时，整个自然演化阶段失败。格子、组件、启用标记和时间步均保持在调用 `step()` 前的状态。宿主在调用前已执行的操作不在该范围内。`StepReport` 返回步号、条件满足次数、候选写入数及合并增量之前的获准写入数。

当前实现限制 `program` 为 1 MiB 以内、1 至 256 条规则、表达式最多 32 层，所有表达式共用 4096 条指令额度。`step()` 默认每步最多提出 100000 次写入，求值预算为 8000000 个单位，按访问目标、执行指令和复制的文本字节计费。宿主可用 `step_with_budget(StepBudget { work, writes })` 分别调整。超限返回 `RuleError::Budget`，标明步号和预算类型。HTTP 运行器还会回滚该步的实体操作并[暂停等待恢复](workshop.md#暂停与恢复)。这些限制无法约束任意 Rust 扩展的成本，也没有给整个初始世界文件设定同等大小的限制。

## Rust 接口与恢复

1. 使用 `RuleEngine::from_json` 读取完整文件，或通过 `RuleEngine::install` 为现有 `World` 安装单独的 `program`。[加载器](../crates/myworld-core/src/rules/compile.rs)将表达式编译为压入常量、按列读取、调用算子三类栈指令。[执行器](../crates/myworld-core/src/rules/run.rs)直接按下标和函数指针求值。
2. [算子注册表](../crates/myworld-core/src/rules/operators.rs)通过 `Operators::register` 添加可信 Rust 函数。函数读取只读上下文和参数，返回指定类型的值或错误。扩展应保持确定性，语义变化时使用新名称。配置文件不能加载任意代码。
3. [引擎](../crates/myworld-core/src/rules/mod.rs)以保留组件 `myworld.program` 保存规则原文，以每条规则的 `myworld.rule` 实体保存 ID 和当前启用状态。规则不能直接匹配这两类组件。完整快照含隐藏规则和可能的随机种子，只供服务端使用。
4. 从 JSON 快照用 `World::restore` 重建世界，或由 PostgreSQL 的 `load` 直接取得世界。调用 `RuleEngine::resume` 重新校验规则并绑定当前表、列和启用记录。恢复时必须提供相同的算子实现。快照未封存实现版本或变更历史，跨版本复演与独立验真仍需[后续工作](verification.md)。

[规则回归测试](../crates/myworld-core/tests/rules.rs)覆盖加载失败、同步演化、冲突、错误回滚、扩展算子和恢复。数据库复现步骤见[混合 ECS 与存档](hybrid-ecs.md)。
