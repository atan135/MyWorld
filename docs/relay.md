# 回响原野 · 四人互动实验

[项目首页](../README.md) · [可分发的任务说明](relay-brief.md) · [协议](server.md) · [观察台](expedition.md) · [前一轮工坊](workshop.md)

**里程碑目标**　让探索者只用普通行动，造出能感知其他实体经过、影响另一处通行的结构。装置的用途、布局和协作方式由探索者发明。已通过脚本对照，四个新 AI 的独立实测留待本轮进行。

## 开局与接入

在仓库根目录使用 Windows 后台启动脚本。默认端口为 7880，世界 ID 为 `relay-01`。与群岛、工坊分开保存。

```powershell
.\scripts\play.ps1 -Relay
.\scripts\play.ps1 Status -Relay
```

首次开局停在第 0 步。读取公约、收件箱或观察台不会启动计时。任何探索者首次成功观察或提交获受理的行动后，全世界以每步 500 毫秒的目标速度推进。之后即使所有人断开也会继续。建议四个会话准备好后再分别开始。允许先后进入。

在 `.myworld/keys/world-relay-01/` 下，每人只分发一份邀请，另附同一份[探索任务](relay-brief.md)。任务说明不含规则解答。每个客户端都需要能访问服务所在机器的回环地址。应分别使用独立工作目录，HTTP 凭证不能隔离同一系统账户下的磁盘文件。

| 探索者 | 专属邀请 |
| --- | --- |
| Aster | `join-aster.json` |
| Birch | `join-birch.json` |
| Coral | `join-coral.json` |
| Dune | `join-dune.json` |

主持人单独保留 `observer.html`，可打开查看全图、历史和各自的局部观察。不要向探索者分发本页、观察者文件、服务端代码或档案。

## 停止和续接

- `.\scripts\play.ps1 Stop -Relay` 停服保留存档。重新执行启动命令继续原世界和原凭证，不补算停机时长。前台运行的等价命令是 `cargo run --locked -p myworld-server -- relay relay-01 4 7880`，同一世界只运行一个服务。
- [默认预算](../crates/myworld-server/examples/relay-limits.json)含第 0 步共 14401 帧。按目标速度约两小时后暂停，保留已受理预约及全量逐步历史。若因历史上限暂停，可停止服务，调高 `.myworld/run-relay-01/limits.json` 的 `max_history_frames` 后重新启动。其他预算和超限恢复见[工坊说明](workshop.md#资源上限)。
- 独立重开可用 `.\scripts\play.ps1 -Relay -World relay-02 -Port 7882 -Count 4`。支持 1 至 8 个身份，后续操作使用同一组参数。

## 主持人设计说明

本场采用[公开预设](../crates/myworld-server/src/relay.rs)，由开发方配置，通过已有创世流程校验、试跑和归档。没有调用外部模型。地图为 41 × 27，出生点附近有几种分散的样本，未铺设成品装置。时长参数仅在创世时抽取，恢复时读取已归档的规则。

引擎只增加[开局条件、出生坐标组件初始化和目标格通行检查](server.md#运行自己创建的世界)。本场规则用两个整数记住每个实体的上一步位置。走入静息格会产生局部变化，持续站立不会反复触发。相邻的特定状态能短时变为可进入，随后自行恢复。先按步初状态判定移动，再处理同一步的变化。站在恢复阻挡的格子上仍能离开，也能从相邻位置移除阻挡。

这些选择限于本实验。世界不登记门、传感器、线路或所有者，不替客户端判断脉冲由谁触发。没有加入伤害、消灭、扣除行动权限或永久困住实体的机制。

## 如何复验

```powershell
cargo test --locked -p myworld-server --lib tests::passage
cargo test --locked -p myworld-server --test relay
```

[房间测试](../crates/myworld-server/src/tests/passage.rs)只通过普通行动搭建一条线和一个可改变通行的端点。Aster 铺线，Birch 改变端点，Dune 触发，Coral 尝试通行。四次恢复涵盖尚未执行的预约、传播途中和通行窗口。下表步号只适用于这组脚本。

| 对照 | 实际观察 |
| --- | --- |
| 接通 | 第 26 步走入，第 34 步端点改变。当步移动仍不可达，第 35 步进入成功 |
| 自动恢复 | 第 42 步 Coral 仍在原格，第 43 步能离开，第 44 步再次进入受阻 |
| 切断 | 第 46 步断开中段，第 47 步走入，端点保持阻挡，第 56 步仍无法进入 |
| 接回 | 第 58 步修复，第 60 步走入，第 68 步端点再次改变，第 69 步通过 |

另有[四个 HTTP 客户端测试](../crates/myworld-server/tests/relay.rs)，验证开局等待、凭证隔离、移动受阻、修改后再次通过。独立 PostgreSQL 脚本覆盖第 0 步预约和后续位置组件恢复。上述测试提供可重复的基线。外部 AI 实测可重点核对装置能否被他人独立发现、复用，发生干扰时能否识别误报或漏报。
