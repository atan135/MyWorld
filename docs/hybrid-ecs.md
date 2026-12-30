# 混合 ECS 与 PostgreSQL 快照

[项目首页](../README.md) · [系统架构](architecture.md) · [规则引擎](rule-engine.md)

**已确认的架构。** 固定的引擎能力由 Rust 类型表示。具体世界的组件由运行时描述定义。高频读取使用连续存储，PostgreSQL 以普通列与 JSONB 组合保存状态。两者通过版本化的逻辑快照衔接。

## 用同一程序运行两个世界样本

[示例系统](../crates/myworld-core/examples/hybrid.rs)创建三个格子，状态为 `[9, 4, 9]`。中间格有一个实体，具备原生位置和按输入定义的组件。实体启用时，若左右两个邻居中状态为 9 的个数等于阈值，中心就从 4 变为 9。原本处于 9 的两格同时变为 2。

| 运行时配置 | 组件与字段 | 结果 |
| --- | --- | --- |
| [hybrid.json](../crates/myworld-core/examples/hybrid.json) | resonance 版本 1，阈值 2 | `[2, 9, 2]` |
| [alternate.json](../crates/myworld-core/examples/alternate.json) | alternate 版本 1，阈值 1，额外注册整数 score | `[2, 4, 2]` |

按[首页命令](../README.md)运行，或把自己的 JSON 文件路径传给同一可执行文件。两个样本只用于验证配置边界。`threshold` 和 `enabled` 是配置中的字段名。[规则解释器](rule-dsl.md)加载时按组件版本和字段类型绑定数据列，配置可以直接引用新增字段。

## 组件存放在哪里

| 数据 | 当前实现 | 取舍 |
| --- | --- | --- |
| 实体 | 世界内单调分配正整数 ID，保留下一可用 ID | 删除后不复用，跨世界引用还需世界标识 |
| 位置 | 原生 Position 组件，连续坐标数组和对应的实体 ID 数组 | 无位置的实体不占坐标槽位，允许位置重叠 |
| 网格 | 按行连续的 u8 缓冲区，规则读取同一份旧状态，裁决完成后统一写回 | 当前每格支持 256 个状态编号，含义由世界配置决定 |
| 动态组件 | 每个组件一张内存表，同一字段使用连续的 i64、bool 或 String 数组 | 可按列扫描。文本列连续保存字符串描述，正文独立分配 |
| 索引 | 每张表维护实体 ID 到物理行号的 BTreeMap | 单个 ID 查找为对数成本，遍历同一列无需逐行按字段名取值 |

删除一行时，把最后一行移到空位，并同步修正该表的索引和所有字段。不同组件表的物理顺序可以不同，跨表查询必须通过实体 ID 关联。裁决冲突时不要依赖物理顺序。快照按组件名称与实体 ID 排序，恢复时重建索引。

[内核入口](../crates/myworld-core/src/lib.rs)提供实体生命周期、位置、网格和组件访问。[动态组件实现](../crates/myworld-core/src/components.rs)提供运行时类型校验及列存储。运行时允许注册新名称，包括空字段的标签组件。已有名称不能直接覆盖，新版本迁移尚未实现。通过 `World::write` 写入需携带匹配的版本和完整字段，校验失败时保留原行。

规则引擎持有世界，按 `IndexMap` 中的表和列下标访问字段。它支持多个实体竞争同一格子，也能让一次匹配的写入一起生效或一起取消。一次匹配绑定多个实体仍待实现。

## 存取边界

[快照格式](../crates/myworld-core/src/snapshot.rs)独立于数据库。恢复时检查格式、尺寸、ID、位置、组件定义、字段类型和引用。恢复失败时不会向调用方交付一半重建的世界。

[PostgreSQL 适配器](../crates/myworld-postgres/src/lib.rs)使用 SQLx，把一个世界某一步的 ECS 快照保存为[表](../crates/myworld-postgres/sql/001_ecs_snapshots.sql)中的一行。

- 以 `(world_id, tick)` 为主键。格式版本、下一个实体 ID 和地图尺寸用普通列保存，重复保存同一世界同一步会报错。
- 网格以 `bytea` 存储，避免逐格编码。实体与位置记录、组件描述和各行值分别放在 `entities` 和 `components` 两个 JSONB 列中。
- `load` 读取指定时间步或之前最近的一份快照。比如请求第 120 步，最近一份存档在第 100 步，返回对象的时间仍为 100。恢复到 120 还需要重放剩余的事件。
- 已安装规则的世界把规则原文和启停状态保存在动态组件中。`load` 内部调用 `World::restore` 重建索引，调用方将读回的世界交给 `RuleEngine::resume` 重新绑定规则。
- 这是服务端完整状态，不能直接作为用户 AI 的局部观察。存档也没有提供加密封存、历史一致性证明或公投。

## 复现测试

仓库根目录使用 Rust 2024。以下测试与检查不要求运行数据库。

```powershell
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

[内核测试](../crates/myworld-core/tests/hybrid.rs)包含 300 个实体的稀疏挂载与删除实验。第 1 步之后注册新组件，按逆序给 150 个实体挂载，删除 100 个实体，检查剩余的 200 个实体和 100 条动态记录在恢复前后仍能按 ID 正确关联。这是数据正确性测试，不能用来推断 300 个客户端的实际吞吐量。

PostgreSQL 测试默认跳过。Windows 上可以运行[隔离测试脚本](../scripts/test-postgres.ps1)，通过 `-PgBin` 指定其他 PostgreSQL 安装目录。

```powershell
.\scripts\test-postgres.ps1
```

脚本使用本地 PostgreSQL 16 工具，在 `target` 下创建临时集群，绑定本机回环地址的临时端口，使用随机凭据并在测试后关闭清理。它不使用日常数据库连接。[集成测试](../crates/myworld-postgres/tests/postgres.rs)只建立临时表，检查跨世界隔离、重复主键、事务回滚、按时间查询、中文和整数边界值，以及未知快照版本拒绝恢复。它还会保存已停用规则的世界，读回后比较下一步的结算结果和完整快照。

脚本同时运行[创世存储测试](../crates/myworld-genesis/src/store/tests.rs)。[创世程序](genesis.md)会核对第 0 步快照、最新快照中的规则原文和已采用的候选配置。

另有[运行器事务测试](../crates/myworld-server/src/persist/tests.rs)，检查第 0 步登记的实体和预约、首步提交与恢复，并在更新进度时强制制造失败，确认同一步的 ECS 快照也会回滚。

测试还在第 40 步的[历史归档](expedition.md)边界制造失败，检查历史段、进度和快照能一起回滚，再重试并读取较早的记录。
