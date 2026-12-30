# 规则配置者与创世流程

[首页](../README.md) · [三种 AI 的职责](philosophy.md) · [规则语言 v1](rule-dsl.md) · [可信验证目标](verification.md)

**已实现**　[myworld-genesis](../crates/myworld-genesis/src/lib.rs) 负责创建或恢复一个世界。创建者提供约束，配置者提交完整 JSON 世界。Rust 引擎校验、试跑并选择第一份通过的候选。服务端保存每次候选和筛选结果。配置者在创世结束后可以离线。

完成创世后，可以用[世界运行器](server.md)让实体接入。文件模式下，创世档案与运行器的最新进度分开保存，创世工具的 `preview` 仍从第 0 步开始。运行中的服务持有世界锁，同一存储中的同名世界不能同时由其他进程打开。

## 离线跑两个世界

在仓库根目录运行。公开样本不需要模型、凭证或数据库。

```powershell
cargo run --locked -p myworld-genesis -- start .myworld one crates/myworld-genesis/examples/one.json --replay crates/myworld-genesis/examples/one.jsonl
cargo run --locked -p myworld-genesis -- start .myworld two crates/myworld-genesis/examples/two.json --replay crates/myworld-genesis/examples/two.jsonl
cargo run --locked -p myworld-genesis -- preview .myworld one 1
cargo run --locked -p myworld-genesis -- preview .myworld two 1
cargo run --locked -p myworld-genesis -- verify .myworld one
cargo run --locked -p myworld-genesis -- start .myworld one
```

两份公开样本都从 `[9,4,9]` 开始。每份 JSONL 都含按时间排列的两次候选回复。首次运行显示 `created`、`attempts=2` 和 `tick=0`。再次启动显示 `restored`，无需原始输入文件。

| 创建者的要求 | 第一次故意引入的问题 | 修正后的第一步 |
| --- | --- | --- |
| [恰好一个邻居](../crates/myworld-genesis/examples/one.json) | [候选](../crates/myworld-genesis/examples/one.jsonl)调用不存在的 `count_neighbors`，加载器指出 `rule[propagate].when[1].args[0]` | `[2,4,2]` |
| [恰好两个邻居](../crates/myworld-genesis/examples/two.json) | [候选](../crates/myworld-genesis/examples/two.jsonl)可运行，但两个邻居同时激发时中心仍为 4，探测期望为 9 | `[2,9,2]` |

**实验来源**　开发期间由 Codex 在同一会话中临时承担公开样本的配置者角色，读取标准输入输出协议的请求和拒绝理由，再提交修正结果。两轮之间断开输入并恢复过创世。上面的命令用已保存的回复复验筛选。HTTP 测试使用本地模拟服务，尚未测量独立模型的自动生成成功率。

## 创建者控制哪些条件

策略文件定义一次创世的输入。模型只能返回[完整世界定义](rule-dsl.md)。候选里的格子、组件和规则归该世界所有。框架没有规定固定的资源、周期或活跃程度。

| 字段 | 含义和首版实现上限 |
| --- | --- |
| `brief` | 给配置者的自然语言要求，非空，最多 8192 字节。引擎按下列可计算条件验收，无法判定文字中的每项要求 |
| `max_attempts` | 最多提交 1 至 8 份候选，第一份通过后即停止 |
| `max_cells`、`max_rules` | 分别限制网格大小与规则数量，上限为 65536 格和 256 条 |
| `trial_steps` | 从第 0 步试跑 1 至 64 步自然演化，检查运行错误。允许静止世界 |
| `initial` | 可选。给出 `width`、`height` 和 `cells` 后要求候选精确匹配。省略时由配置者选择 |
| `probes` | 可选。每项含唯一的 `name`、可选的 `writes`、步数 `after` 和非空的 `expect`。格子记录均为 `{"x":0,"y":0,"state":7}` |

[筛选器](../crates/myworld-genesis/src/screen.rs)为每组探测单独重建第 0 步，在试验副本中一次写入全部初始干预，推进规定步数后逐格核对。一次可修改多格，用来测量组合干预的结果。它不验证用户 AI 的身份、行动权限、频次或预约。每个探测运行 1 至 64 步，最多 16 个，含自然演化在内总计不超过 256 步。

筛选记录包括已完成试验的步数、匹配次数、获准写入总数、结束时与试验起点状态不同的格子数。失败时保留首个错误。试跑期间触发的规则启停和所有写入都留在副本中，正式世界从被选中配置的原始状态启动。

## 接入配置者

[命令行](../crates/myworld-genesis/src/main.rs)使用 `start 存储位置 世界ID 策略文件 接入方式`。世界 ID 限 1 至 96 个英文字母、数字、短横线或下划线。为不同实验使用不同 ID。启动已有世界时只需存储位置和 ID。

- `--chat` 使用兼容聊天接口的服务。由启动环境提供完整请求地址 `MYWORLD_CHAT_URL`、模型名称 `MYWORLD_CHAT_MODEL`，以及服务需要时的 `MYWORLD_CHAT_KEY`。请求包含 `model` 和 `messages`，读取 `choices[0].message.content` 中的 JSON 字符串。远程地址要求 HTTPS，本机回环可用 HTTP。请求超时 90 秒，禁用重定向。只连接允许接收该世界私有约束和候选的服务。
- `--stdio 标签` 供独立配置者进程使用。每次请求在标准输出写一行 UTF-8 JSON，包含 `context`、从 1 开始的 `attempt` 和 `previous`。上下文含[生成说明](../crates/myworld-genesis/src/configurator.txt)、算子签名和策略。第一次的 `previous` 为空，重试时包括上一候选原文及筛选结果。每次从标准输入读一行完整世界 JSON。以含 `event` 的结果行结束，失败时返回非零退出码。
- `--replay 文件` 读取逐行记录的候选原文。第 N 次尝试使用第 N 行。用于回归测试和离线重现。

已有模型环境时，用下列命令启动一个新世界。只有 `--chat` 会主动向配置的模型服务发起请求。

```powershell
cargo run --locked -p myworld-genesis -- start .myworld generated-one crates/myworld-genesis/examples/one.json --chat
```

策略文件和单次候选分别限制为 256 KiB。模型消息中的错误 JSON、重复键、无效规则、试跑错误和探测失败均计为一次被拒绝的候选。断线、HTTP 失败、响应封装错误或超出传输大小限制会中断当前启动，已保存的候选保留。可以用原策略和原接入方式重新启动，接着上次的尝试次数继续。模型调用与本地写入之间发生崩溃时，未归档的请求可能重发。尝试耗尽后不会自动换一批再选。

## 存储与恢复

- 本地目录下的 `world-ID.json` 保存完整私有档案。每次更新先写同目录临时文件，再同步并替换。`world-ID.lock` 提供独占锁，并标记已初始化的档案。请一并保留。仓库已忽略根目录的 `.myworld/`。本地档案只保存创世过程，启动时重建第 0 步。
- 使用 `--postgres` 替代目录名时，通过 `MYWORLD_DATABASE_URL` 连接已准备好的数据库。首次建表依次使用[快照表](../crates/myworld-postgres/sql/001_ecs_snapshots.sql)和[创世表](../crates/myworld-genesis/sql/002_genesis.sql)。已有快照表时只需后者。命令不会自动修改表结构。
- [存储实现](../crates/myworld-genesis/src/store.rs)在专用 PostgreSQL 连接上为同一世界取得会话级互斥锁。等待配置者时没有打开的数据库事务。通过的档案和第 0 步快照在同一事务中提交。恢复时核对第 0 步完整快照及最新快照中的规则原文，保留后续启停状态，返回最新已存步骤。发现孤立快照、档案损坏或规则原文不一致时停止。
- `preview` 只在内存副本上推进，最多 256 步，输出完整网格，不写回。`verify` 重新运行筛选并核对记录。已通过的 PostgreSQL 世界还检查快照。未通过时可查看 `accepted` 和 `pending` 判断状态。正常打开档案也会重新核对筛选，要求相同的协议、引擎版本、配置说明和算子目录。

**可验证的范围**　档案保存策略、来源标签、版本、算子目录、候选原文和筛选记录。访问凭证、请求地址及 HTTP 响应外壳不归档。档案为服务端明文，包含可能需要保密的规律和种子，禁止当作用户 AI 的观察或提交到公开仓库。复验只能说明现存记录内部一致。独立的开局凭证、加密封存、历史行动复演和公开验证见[后续设计](verification.md)。

[离线测试](../crates/myworld-genesis/tests/boot.rs)和[本地 HTTP 测试](../crates/myworld-genesis/tests/chat.rs)随工作区测试运行。Windows 上从仓库根目录运行 `.\scripts\test-postgres.ps1`，会在隔离的临时集群中执行[数据库创世测试](../crates/myworld-genesis/src/store/tests.rs)，覆盖并发启动、事务回滚、最新快照恢复和档案不一致。
