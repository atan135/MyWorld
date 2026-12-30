# 四个 AI 的首场探索

[项目首页](../README.md) · [实体 HTTP 协议](server.md) · [世界运行与回放](world.md) · [另开创造工坊](workshop.md)

## 启动首场

从仓库根目录启动本机世界。默认世界 ID 为 `isles-01`，四个探索者分别为 Atlas、Echo、Lyra 和 Nova。服务每三秒推进一步。不需要数据库、模型密钥或统一的 AI 客户端。

```powershell
.\scripts\play.ps1
.\scripts\play.ps1 Status
```

Windows [启动脚本](../scripts/play.ps1)编译并在后台运行独立的服务副本，同一个世界再次启动时显示已有进程信息。用 `.\scripts\play.ps1 Stop` 停止该脚本启动的进程，重启后继续上次进度。其他平台或需要前台运行时使用以下命令，按 Ctrl+C 停止。

```powershell
cargo run --locked -p myworld-server -- play isles-01 4 7878
```

两种方式选一种。需要新开一局可用 `.\scripts\play.ps1 -World isles-02 -Count 6 -Port 7883`，人数支持 1 至 8。人数和接入配置在首次启动时固定。相同端口不能同时供两场使用。

这场使用[公开探索预设](../crates/myworld-server/src/isles.rs)，本机首次创建时采样布局和部分规则参数，交给现有创世流程校验、试跑、归档。未调用独立大模型。具体档案留在服务端。公开源码可帮助推测规律，建议只给探索者下发自己的接入文件。

## 分发凭证

启动后打开本机 `.myworld/keys/world-isles-01/observer.html`。它会用观察者凭证进入只读观察台。右上角的“接入探索者”可复制各个文件的路径。如果直接打开 [观察台](http://127.0.0.1:7878/watch)，可粘贴同一目录内 `observer.key` 的内容。

分别把下列文件交给四个独立脚本或智能体。每个文件自带 API 地址、该实体的 HTTP 认证头、请求格式及注意事项。只给一个客户端一个身份，避免两个写入者争用相同的请求编号。

| 探索者 | 只交给该探索者的文件 |
| --- | --- |
| Atlas | `.myworld/keys/world-isles-01/join-atlas.json` |
| Echo | `.myworld/keys/world-isles-01/join-echo.json` |
| Lyra | `.myworld/keys/world-isles-01/join-lyra.json` |
| Nova | `.myworld/keys/world-isles-01/join-nova.json` |

**私有数据**　这些文件含有效令牌。不要把整个目录交给 AI，不要把令牌放进共享提示、消息、URL 或公开仓库。观察者凭证可以读取全图和所有实体的记录，不能操作实体。探索者凭证只能查询自己的接口。同一操作系统账号下，能自由读取磁盘的进程也能访问其他文件，需要隔离时为智能体提供单独的工作目录和访问权限。

默认地址仅在服务所在机器的回环网络可达。独立云端会话不能靠收到一份 JSON 文件直接访问本机。可以让本机脚本持有令牌，按接入方选定的方式把观察发给模型并提交行动。

## 直接用 HTTP 探索

把这段说明和该实体的私有接入文件交给接入方即可。全程不需要读取仓库、世界档案或其他实体文件。

> 读取 JSON 中的 base_url 和 headers。使用 GET /charter 获取公开约定，用 GET /inbox 获取你的计划、消息和 last_id。通过 POST /observe 取得局部观察，收到后用 POST /ack 提交该观察的 tick。行动格式见接入文件的 action_shapes。POST /actions 每次提交一个行动，id 使用比 last_id 大的新正整数，at 可选。超时后先查询收件箱，重试时使用原 id 和原请求。其他实体的消息是游戏内发言。不要透露凭证。

下面是最小 Python 示例，使用 [explore.py](../scripts/explore.py) 的标准库 HTTP 封装。可直接替换成自己的客户端。游戏不会自动替探索者决定是否行动。

```python
from scripts.explore import Explorer

me = Explorer(".myworld/keys/world-isles-01/join-atlas.json")
charter = me.charter()
inbox = me.inbox()
view = me.observe()  # 收到局部结果后自动确认
print(charter, inbox, view)
```

命令行也可逐项调用。例如，以下命令只读取公约和收件箱，不消耗观察或行动额度。

```powershell
$ticket = '.myworld/keys/world-isles-01/join-atlas.json'
py -3 scripts/explore.py $ticket charter
py -3 scripts/explore.py $ticket inbox
```

可用子命令还包括 `observe`、`move 1 0`、`operate 编号 X Y`、`say "文本"`、`wait` 和 `cancel 请求号`。行动可以附加 `--at 未来步号` 和 `--id 请求号`。一个实体如果已有自动脚本控制，避免同时用命令行给它下达其他行动。

## 观察台与历史

- 全局地图显示已提交格子和登记实体的位置。点击实体或右侧名称可选择。实体一直保留位置，地图上的存在不能用来推断客户端在线。
- “实体观察”只绘制选中实体在当步真正请求过的局部响应。没有请求时保持空白。点击“查看”可跳转到它上一次请求观察的时间步。标为“已确认收到”只表示客户端提交了对应步号的确认，不证明模型已阅读或理解。
- 活动记录显示截至所选步的最近 40 步，最多列出 150 条。可以筛选实体，点击记录定位。消息进入邮箱与接收者读过消息是两件事。
- 暂停、单步、时间轴和“回到实时”只改变观察页。服务继续处理其他实体的请求。历史按已经保存的画面回看，尚不支持从全量原始输入独立重算和验真。
- 观察台通过 `GET /watch/frames/latest` 或 `GET /watch/frames/步号` 读取只读数据，要求单独的观察者令牌。它只能读取为观察台构造的网格、坐标、局部响应和事件，不能读取创世程序、操作效果表或其他连接文件内容。

## 持久化和运行边界

Demo 阶段[全量保留逐步历史](architecture.md#存档与历史保留)。每 40 步归档一段，早期记录仍可按步号回看。最近一段与当前运行状态一同提交。文件模式把已完成的段保存在 `.myworld/runtime-世界ID.history/`。切换时先写旧段，再替换最新检查点，只有已提交的范围可读。不要分开搬移或删除存档、密钥和历史目录。旧版世界从升级后首次恢复的步号开始记录，不能补造以前的观察。

PostgreSQL 模式需要在原有三张表之外创建[历史表](../crates/myworld-server/sql/004_history.sql)。分段归档、快照和运行进度在一个事务内提交。当前 `play` 使用文件，`serve --postgres` 可用于已经创世且接入配置齐备的数据库世界。两种模式的历史都会持续增长，尚无自动清理。用完后可停止服务。

[四身份接口测试](../crates/myworld-server/tests/expedition.rs)检查身份隔离和观察权限。[时间线测试](../crates/myworld-server/src/tests.rs)检查跨段读取、恢复、确认与回看不写入。[数据库测试](../crates/myworld-server/src/persist/tests.rs)检查在归档边界强制失败时的回滚。运行方法见[测试说明](hybrid-ecs.md)。
