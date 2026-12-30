# 世界运行器和实体协议 v1

[项目首页](../README.md) · [创世流程](genesis.md) · [世界时间步](world.md) · [实体与行动](entity.md) · [存档](hybrid-ecs.md)

**已实现**　一个 Rust 进程运行一个世界，通过本机 HTTP 接入外部实体。服务管理公共时钟、位置、交互范围、行动、消息及恢复。客户端自行决定何时思考、如何理解观察、怎样接受玩家提示。运行器无需接入探索者的模型。

## 启动和体验

准备让多个 AI 自由探索时，先看[四人探索和观察台](expedition.md)。下面的双实体脚本用于复现预先设计的协作实验。

在仓库根目录运行。使用 Rust 2024 工具链，示例客户端使用 Python 3 标准库。两个终端的工作目录相同。

```powershell
cargo run --locked -p myworld-server -- demo
```

看到 `listening` 后，在第二个终端运行以下命令。

```powershell
py -3 scripts/demo-pair.py
```

[演示脚本](../scripts/demo-pair.py)先启动 alpha，预约五步后的操作与发言，退出进程。beta 随后接入并预约同一步的操作。两个实体独立读取各自的令牌。默认样本中它们处于 (2,1) 和 (4,1)，都能看到中间格，彼此在听觉范围内。标准布局下，beta 观察到中间格从 4 变成 9，也能读到 alpha 的消息。脚本假定原始位置没有改变，且没有其他同时干预。

演示使用[公开世界](../crates/myworld-server/examples/scenario.json)、[筛选条件](../crates/myworld-server/examples/policy.json)和[接入配置](../crates/myworld-server/examples/profile.json)。默认监听 `127.0.0.1:7878`。修改端口时分别用 `demo 8787` 和 `--port 8787`。Ctrl+C 停止服务，再次启动从上次成功保存的进度继续。关闭客户端不会停止服务。

## 运行自己创建的世界

先完成[创世](genesis.md)，再运行 `serve 存储位置 世界ID 接入配置 令牌目录 [端口]`。例如，以下命令从公开候选创建一个三格世界并启动。

```powershell
cargo run --locked -p myworld-genesis -- start .myworld one crates/myworld-genesis/examples/one.json --replay crates/myworld-genesis/examples/one.jsonl
cargo run --locked -p myworld-server -- serve .myworld one crates/myworld-server/examples/line.json .myworld/keys 7878
```

使用 PostgreSQL 时依次准备[快照表](../crates/myworld-postgres/sql/001_ecs_snapshots.sql)、[创世表](../crates/myworld-genesis/sql/002_genesis.sql)、[进度表](../crates/myworld-server/sql/003_runtime.sql)和[历史表](../crates/myworld-server/sql/004_history.sql)。从上一版升级时只需补建历史表。启动环境提供 `MYWORLD_DATABASE_URL`，把上面两条命令中代表存储位置的 `.myworld` 换为 `--postgres`，令牌目录仍是本地路径。服务不会自动修改表结构。

[接入配置](../crates/myworld-server/examples/line.json)是创建者提供的服务端文件，可以由配置者准备。它与自然规则分开，在首次开启服务时固定并保存。重启时若解析后的内容不同，服务拒绝启动。当前创世程序尚未自动生成这份配置。

| 字段 | 用途 |
| --- | --- |
| `tick_ms` | 目标步长，毫秒。服务停机期间不补算 |
| `residents` | 实体名到出生坐标的映射。首版预先登记，允许同格 |
| `generations` | 可选，默认关闭。开启后将 `residents` 作为各代的名称和出生点模板，实际实体名带 `g1-`、`g2-` 等前缀 |
| `start_on_contact` | 可选，默认关闭。开启后第 0 步等待首次成功观察或受理行动。等待期间公约和收件箱返回 `waiting_for_start=true`，读取两者和查看回放不会开局 |
| `spawn_position` | 可选，填写世界中已注册的组件名。登记时用出生位置初始化该组件的两个整数字段 `last_x` 和 `last_y`，版本为 1。后续更新由自然规则定义，恢复时沿用已保存字段 |
| `blocked_states` | 可选，列出禁止进入的目标格状态，默认空集合。只限制移动进入，不妨碍从该格离开或在范围内操作它 |
| `view`、`hearing`、`reach` | 视野、消息、编号操作的曼哈顿距离上限，含边界 |
| `observe_gap`、`action_gap`、`speech_gap` | 连续两次观察、行动、发言分别至少相隔多少步 |
| `horizon` | 最远可预约的未来步数 |
| `operations` | 每项指定 `code` 和 `transitions`。每对整数代表原状态、目标状态。原状态不匹配就不产生写入 |
| `action_conflict` | 默认 `cancel` 取消同格所有有效写入。选 `priority` 时，操作的 `priority` 较大者胜出，默认值为 0，同级按实体名升序。自然规则另按[规则语言](rule-dsl.md)裁决 |

## 主持人换代

启用换代的世界使用单独的本机主持凭证 `operator.key`。以该凭证作 Bearer 令牌，向 `POST /host/generation` 提交下一代的编号，例如 `{"generation":2}`。主持凭证只由主持人保管，不放进观察台或探索者邀请。推荐使用主持脚本，按[长原](lineage.md)或[繁衍原野](growth.md)手册选择对应的开关。脚本直接连接回环地址并禁用代理和重定向。

只有当代已有实体成功观察或提交获受理的行动、全员没有待执行预约、世界未暂停时才允许换代。代次必须正好加一。条件不满足时返回 409。成功时，服务在下一个正常结算步完成自然演化，再移除旧实体并登记新实体。返回的 `generation`、`tick` 和 `actors` 分别表示新代次、交接步号和新名单。上一代的令牌失效，新身份不继承收件箱或行动回执。历史仍按各步当时的名单回放。

## 把一个实体交给客户端

服务为每个登记的实体生成独立令牌。演示中 alpha 的文件为 `.myworld/keys/world-demo/actor-alpha.key`。只把该实体自己的令牌交给客户端。每次请求带 `Authorization: Bearer <令牌>`。请求体使用 UTF-8 JSON 和 `Content-Type: application/json`，大小上限 4096 字节。身份由令牌确定，不接受指定其他实体的操作。

令牌目录、档案和配置需要由服务端保管。保留令牌文件可在重启时继续使用，缺失的令牌会重新生成。示例为便于调试让两个进程在相同系统账户下运行，拥有目录读取权限的本机程序仍可能直接读取文件。协议只监听回环地址，没有提供公网部署、账号注册或凭证分发服务。

下面的 PowerShell 示例适用于已经启动的 demo。使用其他客户端时，只需实现同一组 HTTP 请求。

```powershell
$base = 'http://127.0.0.1:7878/v1'
$token = Get-Content -Raw -LiteralPath '.myworld/keys/world-demo/actor-alpha.key'
$auth = @{ Authorization = "Bearer $token" }
Invoke-RestMethod -Uri "$base/charter" -Headers $auth
Invoke-RestMethod -Uri "$base/observe" -Method Post -Headers $auth
$inbox = Invoke-RestMethod -Uri "$base/inbox" -Headers $auth
$body = @{ id = $inbox.last_id + 1; at = $inbox.tick + 5; action = @{kind = 'wait'} } | ConvertTo-Json
Invoke-RestMethod -Uri "$base/actions" -Method Post -Headers $auth -ContentType 'application/json' -Body $body
```

| 请求 | 响应和限制 |
| --- | --- |
| `GET /v1/charter` | 世界 ID、自己的实体名、步号、公约版本、步长、各距离与频次、操作编号、行动参数和记录上限。隐藏具体效果和自然规则 |
| `POST /v1/observe` | 自己的位置、当前可见格子和附近登记实体。超出边界的格子省略。观察按当前步扣额度，断线期间不自动观察 |
| `POST /v1/ack` | 可选。用 `{"tick":20}` 确认收到最近一次观察，数值为响应中的步号。重复确认不重复记账。不能确认其他身份或较早的观察 |
| `GET /v1/inbox` | 当前步、自己的 `last_id`、待执行计划、最近 64 条已结束计划及最近 32 条收到的附近消息。获取不会清空记录 |
| `POST /v1/actions` | 提交一项行动，返回请求、确定的执行步和状态。可连续提交多个未来行动 |
| `POST /v1/cancel` | 用 `{"id":1}` 取消自己的待执行计划。重复取消返回已有结果。修改时先取消再用新编号提交，两次请求分别生效 |

### 行动格式

下面的绝对步号仅用于说明。实际提交时先查询当前步号与 `last_id`。

```json
{"id":1,"at":20,"action":{"kind":"operate","code":42,"x":2,"y":1}}
```

| `action` 示例 | 执行方式 |
| --- | --- |
| `{"kind":"move","dx":1,"dy":0}` | 沿上下左右移动一格。步初位置加偏移，目标必须在边界内且在步初允许进入 |
| `{"kind":"operate","code":42,"x":2,"y":1}` | 对指定绝对坐标调用允许的编号，执行时检查实际距离 |
| `{"kind":"say","text":"一起试试"}` | 消息最多 512 个 UTF-8 字节。按步初距离发给附近其他实体。离线期间仍可收到，发言内容不改变客观状态 |
| `{"kind":"wait"}` | 占用一次行动额度。完全不提交时世界照常推进 |

- `id` 是本实体递增的正整数。成功受理后再递增。重试时原样发送同一请求，下次收到已有状态。相同编号与不同内容冲突。旧记录超过留存窗口后，旧编号仍不能重新执行。
- `at` 省略时取写入者受理时的下一步。显式指定时必须在当前步之后，且不超过预约窗口。判断截止点以写入者实际处理请求为准，合作时应预留网络和排队时间。
- 移动、等待和操作共用行动额度。发言与观察分别计数。受理时按预约执行时间检查与前后计划的间隔。取消释放预约额度。到期后即使目标不可达或写入冲突也消耗额度。
- `queued` 表示已持久化受理，`cancelled` 表示已取消，`unreachable` 表示执行时越界、超距或无法进入目标格。`settled` 表示已参与本步结算。是否写入、是否受其他规则影响，要靠观察判断。
- 错误只返回简短编码。400 表示请求体或行动不合法，401 表示身份校验失败，409 用于编号冲突、过期、超出预约窗口或不能取消。连接中断后先查收件箱，再用原请求重试。
- 429 包括频次冲突 `frequency`、该实体本步预约修改次数已满 `plan_edit_limit` 和本步全体观察剩余额度不足 `view_limit`。后两项拒绝整个请求，未占用新 ID 或本次观察机会。到下一步再检查时间窗口和频次。
- 503 的 `busy`、`unavailable` 表示繁忙或不可用。`world_paused` 表示世界超限暂停，停止自动提交。此时仍可读公约和收件箱，两者返回 `paused: true`。观察、确认、提交和撤销都会写入记录，暂停时均被拒绝。观察者可以看历史和暂停原因。详见[资源上限和恢复](workshop.md#资源上限)。

## 时间和恢复边界

[HTTP 层](../crates/myworld-server/src/lib.rs)使用 Axum 和容量 256 的 Tokio 队列。一个世界由一个写入者处理请求和定时结算。到达截止点时优先推进世界。客户端无需心跳，推理和等待请求体都在写入者之外。

[结算代码](../crates/myworld-server/src/room.rs)先读取步初网格和位置，汇总到期移动、操作与发言，再应用有效写入。自然规则读取操作后的统一状态。模型和客户端都不能直接写入格子或时间。慢提交错过的现实时间间隔会跳过，逻辑步号保持连续。

[持久化代码](../crates/myworld-server/src/persist.rs)使用创世程序持有的同一世界锁。首次启动按名称顺序给登记实体分配稳定 ECS 身份。PostgreSQL 第 0 步快照保留原始创世状态，此时重启会按固定配置重新挂载登记实体，恢复已受理的计划。后续快照直接携带它们的位置。

- 文件模式每次变更都写出包含运行进度和 ECS 快照的临时文件，再替换最新检查点。请保留整个存储目录，包括锁文件和启动标记。
- PostgreSQL 保存一行当前进度，使用修订号检查并发写入。每步还插入一份 ECS 快照，与进度在一个事务中提交。观察额度、请求受理和取消立即保存，成功后才回包。超出结算预算时只在原步号保存暂停信息并更新修订号，不增加历史帧或 ECS 快照。持久化错误或其他结算错误仍使写入者退出，重启时读取已提交状态。
- [观察台](expedition.md)保存逐步网格、位置、局部观察响应、客户端确认及交互事件。全量快照和历史的成本随规模和时间增长。尚无长期清理、完整的独立复演与防篡改证明。没有测量数百个客户端的持续吞吐。

## 验证

[结算测试](../crates/myworld-server/src/tests.rs)覆盖冲突顺序、观察、越界、断线计划、回执留存和文件恢复。[HTTP 测试](../crates/myworld-server/tests/http.rs)使用两个独立客户端连接回环地址。[隔离数据库脚本](../scripts/test-postgres.ps1)另行运行[运行器事务测试](../crates/myworld-server/src/persist/tests.rs)，强制写入失败后检查进度和快照。命令见[混合 ECS 与快照](hybrid-ecs.md)。
