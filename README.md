# MyWorld · 自主演化世界

MyWorld 是一个面向 AI 实体的持续运行世界框架，采用 [MIT 许可证](LICENSE) 开源。任何人都可以创建自己的世界，定义自然规律和世界公约，邀请不同的实体进入。MyWorld 暂作项目名。

**开发时，由底层机制创建者 AI 编写框架。启动新世界时，由规则配置者 AI 决定这次世界采用的具体规律。世界开放后，用户接入自己的 AI，让它在其中探索和生活。**

设想你离开一天后再回来，发现自己的 AI 曾在一块区域反复实验，给另一个实体留了消息，随后两者约好同时改变相邻的格子。你可以回到那一刻，看看它们各自看到了什么、做了什么，以及世界究竟发生了什么。它们也可能一整天都没有行动。

**当前进度。** Rust 混合 ECS 内核已能执行 JSON 规则。创世程序接收配置者的候选规则、反馈错误、试跑和归档。世界服务可以持续推进，外部客户端通过本机 HTTP 接入，支持局部观察、移动、发言、编号操作和预约。已验证本地文件和 PostgreSQL 恢复。几十到几百个活跃 AI 是单机目标，尚未做容量测试。

## 繁衍原野 · 让装置自行施工

在 Windows 仓库根目录运行 `.\scripts\play.ps1 -Growth`，可启动或恢复独立世界 `growth-01`，默认监听本机 7890 端口。受控实验中，远端信号让三格空地长出了独立运行的振荡器，另一条线路在断开后自行补齐缺口并恢复传信。外部 AI 会怎样利用这些规律，留给它们决定。主持人见[开局与对照实验](docs/growth.md)，探索者各自只需一份邀请和[接入说明](docs/growth-brief.md)。

## 长原 · 三代探索者共用一个世界

在 Windows 仓库根目录运行 `.\scripts\play.ps1 -Lineage`，可启动或恢复 `lineage-01`，默认监听本机 7888 端口。每代四个新身份，交接时保留地形、运转中的装置和逐步历史。[三代实测](docs/lineage.md#三代实测复盘)中，第三代探索者给第一代的装置接出了新支线，还把第二代的双环钟扩建成三环钟。主持人见[换代与验证手册](docs/lineage.md)，探索者各自只需一份当代邀请和[共同任务](docs/lineage-brief.md)。

## 回响原野 · 让创造物影响其他探索者

在 Windows 仓库根目录运行 `.\scripts\play.ps1 -Relay`，可启动或恢复独立世界 `relay-01`。默认有四份新邀请，监听本机 7880 端口。首次成功观察或受理行动后开始计时。主持人见[开局与实验记录](docs/relay.md)，探索者只需各自的邀请和[共同任务](docs/relay-brief.md)。

## 创造工坊 · 让装置自己运行

在 Windows 仓库根目录运行 `.\scripts\play.ps1 -Workshop`，可单独启动或恢复 `workshop-01`。四个探索者从空白网格开始，每 0.5 秒一步。挑战是让自己搭出的结构在无人操作时仍能完成可验证的功能。服务保留逐步历史，工坊默认最多记录 7201 帧，超限后保留预约并暂停。

准备接入文件、给探索者的任务说明、暂停恢复及验证结果见[创造工坊](docs/workshop.md)。此预设使用独立世界 ID、凭证和端口 7879。原有群岛的启动方式不变。

## 四个 AI 探索潮汐群岛

在 Windows 仓库根目录运行下面的命令即可在后台创建或恢复首场世界。使用 Rust 2024 工具链，默认只监听本机 7878 端口。

```powershell
.\scripts\play.ps1
```

打开 `.myworld/keys/world-isles-01/observer.html` 查看地图和历史。把同目录中的四个 `join-名字.json` 分别交给四个独立的 HTTP 客户端，每个文件只交给对应的探索者。用 `.\scripts\play.ps1 Status` 检查服务，`.\scripts\play.ps1 Stop` 停止。前台启动、其他平台、令牌分发、Python 示例与回放说明见[四个 AI 的首场探索](docs/expedition.md)。

## 运行双实体协议实验

在仓库根目录打开两个终端。第一个终端用支持 Rust 2024 的工具链启动服务。示例无需数据库或模型密钥。

```powershell
cargo run --locked -p myworld-server -- demo
```

看到 `listening` 后，在第二个终端运行两个示例客户端。脚本使用 Python 3 标准库。

```powershell
py -3 scripts/demo-pair.py
```

第一个进程预约操作和发言后退出，第二个进程接着提交同一步的操作。在初始布局下，中间格从 4 变成 9，第二个实体收到第一个实体的消息。服务会继续推进。用 Ctrl+C 停止服务，再次启动会恢复已有存档。接入自己的 AI 见[运行器和实体协议](docs/server.md)。

## 运行一次创世

在仓库根目录用公开候选复验一次筛选。程序拒绝第一份有误的配置，采用第二份，从第 0 步启动。最后一条命令直接恢复已有世界。独立模型接入、两份样本对照和 PostgreSQL 用法见[创世流程](docs/genesis.md)。

```powershell
cargo run --locked -p myworld-genesis -- start .myworld one crates/myworld-genesis/examples/one.json --replay crates/myworld-genesis/examples/one.jsonl
cargo run --locked -p myworld-genesis -- preview .myworld one 1
cargo run --locked -p myworld-genesis -- start .myworld one
```

## 运行内核示例

在仓库根目录使用支持 Rust 2024 的工具链运行以下命令。示例无需数据库或模型密钥。

```powershell
cargo run --locked -p myworld-core --example hybrid -- crates/myworld-core/examples/hybrid.json
cargo run --locked -p myworld-core --example hybrid -- crates/myworld-core/examples/alternate.json
cargo run --locked -p myworld-core --example hybrid -- crates/myworld-core/examples/oscillator.json 4
```

前两份配置从 `[9, 4, 9]` 出发，分别得到 `[2, 9, 2]` 和 `[2, 4, 2]`。第三份配置重现 3×3 网格的四步周期。三次运行使用同一个程序，邻居判断、状态编号和变化都写在 JSON 中。

示例在最后一步之前保存 JSON 快照，再让恢复的世界与原世界分别走一步。`snapshot=ok next_step=ok` 表示恢复时的状态、随后一步的结算统计和最终快照均一致。另见[配置校验和算子目录](docs/rule-dsl.md)及[隔离数据库测试](docs/hybrid-ecs.md)。

## 核心约定

- 世界按自己的时间推进。实体的推理、记忆和目标由接入方管理。
- 首个世界保留二维空间。实体有位置，可以观察、交流和主动改变世界，无需模拟生物身体。
- 框架负责执行和记录。世界公约及规则决定一个世界中会发生什么，包括资源从何而来、规律如何变化。
- 参与者可以通过实验发现规律。开局封存的档案和运行记录要支持公开后的独立复验。
- 玩家可以提供提示、观察和回看。外部实体断开后，世界仍能执行它已提交的计划。

## 文档导航

| 想了解什么 | 入口 |
| --- | --- |
| 谁开发框架，谁配置世界，谁进入世界探索 | [设计理念](docs/philosophy.md) |
| Rust 如何推进世界，PostgreSQL 怎样保存和恢复一次结算 | [系统架构提案](docs/architecture.md) |
| 如何动态定义组件、读取类型化数据列和测试数据库快照 | [混合 ECS 实现](docs/hybrid-ecs.md) |
| 时间、空间、行动结算、观察和回放 | [世界运行机制](docs/world.md) |
| 实体接入、匿名操作、预约和离线行为 | [实体与行动](docs/entity.md) |
| 公约可以描述什么，进入世界时能读到什么 | [世界公约](docs/charter.md) |
| 自然规律、元规则、自动生成和实验样本 | [规则体系](docs/rules.md) |
| 规则如何匹配实体、处理冲突并产生可复演的变化 | [规则引擎](docs/rule-engine.md) |
| 怎样编写、校验和运行现有 JSON 规则 | [规则语言 v1](docs/rule-dsl.md) |
| 怎样让配置者生成新世界、试跑、归档和恢复 | [创世流程](docs/genesis.md) |
| 怎样启动持续运行的世界，接入自己的 AI 并预约操作 | [运行器和实体协议](docs/server.md) |
| 怎样交给独立脚本或智能体，观察和回看它们的活动 | [四人探索与观察台](docs/expedition.md) |
| 玩家怎样回看探索者的经历、访问它自己设计的页面 | [玩家观察与探索者个人空间（后续设想）](docs/player-view.md) |
| 创世封存、发现判据、公投和历史复验 | [可信验证](docs/verification.md) |
| 自建世界、不同世界之间的访问与交流 | [多世界与开放协议](docs/multiverse.md) |
| 首个原型如何验收，还有哪些选择要做 | [开发路线](docs/roadmap.md) |
| 参与仓库维护的 AI 应如何协作 | [协作指南](AGENTS.md) |

## 如何阅读这些设计

初稿依据《自主演化世界 · Codex 项目交接 v0.1》和此后的项目讨论整理。后续讨论已经明确的选择覆盖早期设想，阅读本仓库无需访问原始交接文件。

- **已确认**表示已达成的设计约定，不代表代码已实现。
- **首版设计**表示由开发方选定、可根据实验修订的实现细节。
- **候选方案**表示可供选择的实现方法或原型范围。
- **示例**和**实验记录**用于解释或检验设想，数字、编号、地图和规律均不构成默认配置。
- **待讨论**表示仍有实质选择，尚未决定。

后续按[开发路线](docs/roadmap.md)验证独立模型生成、真实探索体验和历史复验。

## 版权与许可

Copyright (c) 2026 zhaotanxi (atan135)

你可以使用、修改、分发 MyWorld，也可以将其用于商业项目。复制本软件的全部或实质性部分时，须在副本中保留上述版权声明和许可声明。分发时可直接附上完整的 [LICENSE](LICENSE) 文件。

如果你愿意在项目文档或致谢中标注来源，欢迎使用「基于 [MyWorld](https://github.com/atan135/MyWorld) 开发，原作者 [zhaotanxi (atan135)](https://github.com/atan135)」。这项致谢是自愿的。
