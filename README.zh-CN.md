<p align="center">
  <img src="frontend/public/logos/onebrain-logo.png" width="88" alt="OneBrain 应用图标">
</p>

<h1 align="center">OneBrain Rooms</h1>

<p align="center">
  <b>你所有的编程 Agent，共用一个大脑——额度用完自动换家接手，不用从头讲。</b><br>
  Claude Code、Codex、Gemini CLI、DeepSeek Harness 与 Antigravity 在同一个本地 Mac 群聊里协作。<br>
  Claude 额度用完了？Codex 或 Gemini 顺手接棒，而且已经知道你们前面定下的所有事。<br>
  每个 Agent 只读没看过的新消息：100 轮长对话<b>减少 80.9% 输入 Token</b>，用的还是你已有的订阅。
</p>

<p align="center">
  <a href="https://github.com/0xTaoZ/onebrain-rooms/releases/latest"><b>下载 Apple 芯片版</b></a>
  · <a href="#安装">安装指南</a>
  · <a href="#v02-核心更新">v0.2 更新</a>
  · <a href="#对比协作方式">产品对比</a>
  · <a href="#数据">Token 曲线</a>
  · <a href="CHANGELOG.md">更新日志</a>
</p>

<p align="center"><a href="README.md">English</a> · 简体中文 · <a href="README.de.md">Deutsch</a></p>

<p align="center">
  <a href="https://github.com/0xTaoZ/onebrain-rooms/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/0xTaoZ/onebrain-rooms?style=flat-square&color=1d1d1f"></a>
  <img alt="macOS Apple Silicon" src="https://img.shields.io/badge/macOS-Apple%20Silicon-1d1d1f?style=flat-square&logo=apple">
  <a href="https://github.com/0xTaoZ/brain-recall"><img alt="Memory: brain-recall" src="https://img.shields.io/badge/memory-brain--recall-1d1d1f?style=flat-square"></a>
  <a href="LICENSE"><img alt="License Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-1d1d1f?style=flat-square"></a>
</p>

<p align="center">
  <a href="docs/assets/demo/onebrain-walkthrough-zh.mp4"><img src="docs/assets/demo/onebrain-walkthrough-zh.gif" width="920" alt="OneBrain Rooms 使用演示：建群、同时问五个 Agent、Claude 写代码、Codex 审查、Gemini 把决定写进共享大脑"></a><br>
  <a href="docs/assets/demo/onebrain-walkthrough-zh.mp4">观看高清视频</a>
</p>

## v0.2 核心更新

- **跨厂商额度自动接力（三层自适应配额引擎）。** 融合本地 CLI 额度探测、流式限流信号捕获与窗口自学习；为每个成员按「**厂商 + 精确模型 + 思考强度**」配置接力链，支持「撞限流自动换家」或「阈值提前切换」。换过去的 Agent 直接读同一份共享记忆，上下文零失真。
- **双层共享记忆：原生融合 [brain-recall](https://github.com/0xTaoZ/brain-recall)。** 基于 [Raw-RAG](https://arxiv.org/abs/2610.30755) 架构：热层为 git 版控的 Markdown 团队规则，冷层为本地 SQLite FTS5（trigram）原始证据检索（全局 `⌘K` 秒搜）。0 额外 LLM 摘要调用、数据不出本机、内置 16 条写入前敏感信息脱敏规则，并支持一键导入已有的 Claude Code / Codex / Gemini 历史会话消除冷启动。在 `brain-recall` 的真实历史基准（305 条会话 + 130 份记忆文件）中，双层召回可回答 **28 / 29** 个历史问题，单次仅需 **~2,000 Token**（自带记忆仅 17 / 29）。
- **精确模型发现与全生态 CLI 支持。** 自动识别 Claude Code 精确数字型号（如 `claude-opus-4-6`、`claude-sonnet-4-6`）、原生 DeepSeek Harness（`dsh`）与 Antigravity CLI（`agy`），并支持在成员设置里直接输入任意精确模型 ID。
- **工程协作工作流补齐。** Diff 视图支持逐行批注并一键发回 Agent 修改；`@所有人` 回复支持并排对比与一键采纳；新增聚焦感知的 macOS 审批通知、Tailscale 远程/手机断线恢复，以及 Homebrew Cask 安装配方。

## 你能得到什么

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/demo/team-brain-zh.png" alt="共享大脑页面，显示决定文件、作者和 Token 成本"><br>
      <b>双层记忆，各家共用</b><br>
      <sub>Git 版控团队规则 + 本地 SQLite FTS5 原始证据召回（<a href="https://github.com/0xTaoZ/brain-recall">brain-recall</a>）。一键导入历史会话，新群告别冷启动。</sub>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/token-chart-zh.svg" alt="100 轮对话的输入 Token：重读历史 64.9 万，OneBrain 12.4 万"><br>
      <b>长对话省 80.9% Token</b><br>
      <sub>每个 Agent 只读它没看过的新消息。实测数据，可以自己复现。</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/demo/group-chat-zh.png" alt="Claude、Codex、Gemini 在同一个群里互相交接"><br>
      <b>多厂商同群协作，限额自动接棒</b><br>
      <sub><code>@</code> 单个成员、<code>@所有人</code> 并排比对方案，或在额度撞墙时自动交棒给下一家厂商继续干。</sub>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/demo/welcome-zh.png" alt="欢迎页列出这台 Mac 上找到的编程 Agent"><br>
      <b>一分钟上手</b><br>
      <sub>自动识别本机已装的 Claude Code、Codex、Gemini CLI、DeepSeek Harness、Antigravity 等，不用 API Key，用你自己的订阅。</sub>
    </td>
  </tr>
</table>

- **放心让它跑。** 每次运行都能撤销，撤销前会提醒你之后手动改过的文件。写到项目外面、改写历史的命令会在审批卡片上标出来，并且永远不能设成"以后都允许"。定时任务照样要审批。
- **不想看，也可以听。** 回复可以边生成边朗读，使用 macOS 语音（包括 Siri），或用本机 [Voicebox](https://voicebox.sh) 里你自己的克隆声音。技术术语的念法可以自定义，任何回复或讲稿都能存成 WAV 并附 SRT 字幕。每次打开应用默认静音。

## 安装

| | 一行命令安装（推荐） | 下载 `.dmg` | Homebrew Cask |
| --- | --- | --- | --- |
| **怎么装** | 粘贴到终端运行：<br>`curl -fsSL https://raw.githubusercontent.com/0xTaoZ/onebrain-rooms/main/install.sh \| bash` | 在 [Releases](https://github.com/0xTaoZ/onebrain-rooms/releases/latest) 下载 `OneBrain_x.y.z_aarch64.dmg`，打开后把 **OneBrain** 拖进「应用程序」 | 仓库内置 [`Casks/onebrain.rb`](Casks/onebrain.rb)：<br>`brew install --cask ./Casks/onebrain.rb` |
| **第一次打开** | 直接就能打开。 | 如果 macOS 拦截，打开 **系统设置 → 隐私与安全性**，点 **仍要打开**。如果提示"已损坏"：`xattr -dr com.apple.quarantine /Applications/OneBrain.app`<br>图文步骤见 [请先读我](docs/install/OneBrain-Read-Me-First.pdf)（DMG 里也有一份）。 | 未签名构建沿用同样的 macOS Gatekeeper 放行步骤。 |
| **需要** | Apple 芯片的 Mac（M1 及以后），以及至少一个已登录的编程 CLI（如 Claude Code、Codex、Gemini CLI、`dsh`、`agy`） | 同左 | 同左 |

OneBrain 直接用你已经装好的 CLI 和你自己的订阅，不碰你的密钥。装好后在「应用程序」里叫 **OneBrain**。

**第一次聊天：** 欢迎页会列出在你电脑上找到的 Agent。建一个群（聊天群，或者绑定代码文件夹的项目群），需要历史上下文可在「共享大脑」一键导入旧会话，然后点示例消息或直接提问。

## 对比协作方式

| 项目 | 运行方式 | Claude + Codex | 跨厂商额度自动接力 | 双层共享记忆 | 文件撤销 | 成员阅读进度 | 可复跑 Token 基准 |
| --- | --- | :---: | :---: | :---: | :---: | :---: | :---: |
| **OneBrain Rooms** | 本地 App | ✅ | ✅ | ✅（[brain-recall](https://github.com/0xTaoZ/brain-recall)） | ✅ | ✅ | ✅ |
| [Orca](https://github.com/stablyai/orca) | 本地 App | ✅ | — | — | — | — | — |
| [Pachat](https://pachat.ai/use-cases/agent-teams) | 托管群聊 | ✅ | — | — | — | — | — |
| [Octo](https://www.mininglamp.com/octo/) | 可自托管 | [◐](https://github.com/Mininglamp-OSS/octo-runtime) | — | — | — | — | — |
| [OpenAgents](https://openagents.org/faq) | 可自托管 | ✅ | — | — | — | — | — |
| [AionUi](https://github.com/iOfficeAI/AionUi#team-mode--coordinated-multi-agent-collaboration) | 本地 App | ✅ | — | — | — | — | — |
| [PiBot](https://pibot.space/en/guides/bots-and-roles/#external-agents) | 本地 App | ✅ | — | — | [✅ macOS](https://github.com/w01fb0ss/PiBot#what-it-does) | — | — |
| [LobeHub](https://github.com/lobehub/lobehub) | 可自托管 | ✅ | — | — | — | — | — |
| [Claude Code Agent Teams](https://code.claude.com/docs/en/agent-teams) | 本地 CLI | ✗ | — | — | — | — | — |

**✅** 有公开文档 · **◐** 运行时有文档 · **✗** 超出公开文档中的产品范围 · **—** 在所链接资料里还没找到对应能力。

「Claude + Codex」指两个工具能加入同一个产品工作区。「跨厂商额度自动接力」指某个订阅触发限流或阈值时自动切到另一家厂商/模型链且保留共享记忆。「文件撤销」指恢复 Agent 改过的文件。[Token 基准](docs/benchmarks/context-tokens.md)使用本项目的固定对话回放。

## 数据

<p align="center">
  <img src="docs/assets/token-chart-zh.svg" width="840" alt="10、30、60、100 轮的累计输入 Token。100 轮时，完整历史重读为 649,322，OneBrain 为 123,829，减少 80.9%；相比仅重发提示词减少 22.8%。">
</p>

固定对话使用三个 Agent，每轮点名一个。通过应用的提示词构建器重放，用 cl100k 统计输入 Token。

| 轮数 | 提示词＋重读历史 | OneBrain | 比重读历史少 | 比只发提示词少 |
| ---: | ---: | ---: | ---: | ---: |
| 10 | 20,369 | 13,349 | **34.5%** | 16.8% |
| 30 | 90,014 | 37,594 | **58.2%** | 21.8% |
| 60 | 268,112 | 73,399 | **72.6%** | 23.6% |
| 100 | 649,322 | 123,829 | **80.9%** | 22.8% |

第 100 轮加入的审核员，起步输入为 1,775 Token，重读历史的基线为 11,528。这些是基准统计，实际账单取决于厂商计费。

[方法](docs/benchmarks/context-tokens.md) · [brain-recall 记忆召回基准](https://github.com/0xTaoZ/brain-recall#benchmarks)

## 三个功能，各看十几秒

<p align="center">
  <a href="docs/assets/demo/hd/onebrain-work-zh-hd.mp4"><img src="docs/assets/demo/onebrain-work-zh.gif" width="920" alt="工作模式：负责人先出计划，你点头后按步骤执行，再由另一家的 Agent 审查"></a><br>
  <b>工作模式</b> · <sub>把整件事交代清楚。负责人分好工，Codex 来审，最后由你验收。</sub>
</p>

<table>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/assets/demo/hd/onebrain-members-zh-hd.mp4"><img src="docs/assets/demo/onebrain-members-zh.gif" alt="成员面板：每个 Agent 的模型、Codex 剩余额度和近半年的运行热力图"></a><br>
      <b>谁在忙、用的什么模型</b><br>
      <sub>每个成员的精确模型、剩余额度、自动接力链与近半年热力图，一眼看清。</sub>
    </td>
    <td width="50%" valign="top">
      <a href="docs/assets/demo/hd/onebrain-brain-zh-hd.mp4"><img src="docs/assets/demo/onebrain-brain-zh.gif" alt="共享大脑页面：决定、谁写的、旧版本和全文搜索"></a><br>
      <b>双层共享大脑</b><br>
      <sub>每条规则带作者来源与陈旧提示，原始历史证据毫秒级本地检索。</sub>
    </td>
  </tr>
</table>

<sub>高清视频: <a href="docs/assets/demo/hd/onebrain-work-zh-hd.mp4">工作模式</a> · <a href="docs/assets/demo/hd/onebrain-members-zh-hd.mp4">谁在忙、用的什么模型</a> · <a href="docs/assets/demo/hd/onebrain-brain-zh-hd.mp4">共享大脑</a></sub>

## 共享大脑（双层 Raw-RAG）

各家厂商的记忆都只留在自己那里：Claude 学到的，Codex 看不到。OneBrain 整合了我们开源的 [brain-recall](https://github.com/0xTaoZ/brain-recall) 双层记忆架构，给整个团队一份跨厂商记忆：

- **热层（`~/OneBrain/brain`，Markdown + git）。** 遵循 `AGENTS.md` 约定，任何厂商 CLI 都能直接读取。每次运行结束以 Agent 署名自动提交，带来源追踪、过期检查和旧版本一键回滚。
- **冷层（本地 SQLite FTS5 trigram 原始证据）。** 原文索引历史会话与记忆文件，无需额外调用 LLM 重写摘要；随时按 `⌘K` 毫秒级检索原始证据并一键插入对话。
- **告别冷启动与密钥泄露。** 支持一键导入本地已有的 Claude Code、Codex 与 Gemini 历史会话；内置 16 条脱敏规则，写入前自动擦除 API Key 与私密凭据。

## 这些技术怎么落地

```text
  Claude Code    Codex    Gemini CLI    DeepSeek (dsh)    Antigravity (agy)
       │           │           │              │                   │
       └───────────┴───────────┼──────────────┴───────────────────┘
                               ▼
       ┌──────────────────────────────────────────────────────────┐
       │                     OneBrain Rooms                       │
       │  • 成员级增量阅读游标（长对话省 80.9% Token）               │
       │  • 三层自适应配额引擎 + 跨厂商自动接力                      │
       │  • 按次 Git 快照（带冲突检测的安全撤销）                    │
       │  • Diff 逐行批注回传 + @所有人 并排对比采纳                 │
       └───────────────────────────┬──────────────────────────────┘
                                   ▼
       ┌──────────────────────────────────────────────────────────┐
       │             双层共享记忆（brain-recall 引擎）              │
       │  热层：~/OneBrain/brain（Markdown + git 署名版控）         │
       │  冷层：SQLite FTS5 trigram 原始证据 + 16 条本地脱敏规则    │
       └──────────────────────────────────────────────────────────┘
```

| 机制 | 在项目里怎么工作 |
| --- | --- |
| [增量上下文](crates/services/src/services/chat_runner/prompting.rs) | 每个会话成员有自己的阅读进度。续跑时检查稳定前缀指纹，只发送上次读过位置之后的新消息。 |
| [配额与自动接力](crates/services/src/services/chat_runner/failover.rs) | [三层配额引擎](crates/services/src/services/quota.rs) 结合 CLI 探测、流式限流分类与历史窗口学习，触达限额或阈值时自动切到下一档厂商/模型/思考强度。 |
| [双层共享大脑](crates/services/src/services/brain.rs) | Git 版控 Markdown 规则配合 [SQLite FTS5 原始证据召回](crates/services/src/services/brain_recall.rs)、[历史会话导入](crates/services/src/services/brain_import.rs) 与 [16 条脱敏规则](crates/services/src/services/brain_redact.rs)。 |
| [Git 快照和按次撤销](crates/git/src/checkpoint.rs) | 只回退该次运行碰过的文件。如果运行结束后又有人编辑了这些文件，写入前会检查冲突。 |
| [定时任务](crates/services/src/services/scheduler/mod.rs) | 到期任务先被调度器领取，再走群消息的正常执行路径，沿用群里的审批机制。 |

## 为什么做这个

我会让好几个编程 Agent 做同一件事。大部分花费都用在一遍遍重读同样的历史上；想听第二个意见，就得把需求、diff 和上一个回答在不同终端之间反复复制；最烦的是一旦某家订阅撞上限额，手头的活直接卡死。OneBrain 把它们放进一个群，每个只给它没看过的内容，把团队定下的事放进所有厂商都能读的双层记忆，并在额度用尽时自动交棒给下一家。

“把团队记忆放在 Agent 能自己编辑的普通文件里”受到 Lauren Tan 的 [brainmaxxing](https://github.com/poteto/brainmaxxing) 启发；双层原文证据召回基于 [Raw-RAG](https://arxiv.org/abs/2610.30755)，通过 [brain-recall](https://github.com/0xTaoZ/brain-recall) 落地。

## 从源码构建

Rust（Axum、SQLx、SQLite）、React 和 TypeScript、Tauri。

```sh
pnpm install
pnpm run check
cargo test --workspace
```

## 关注项目

点个 Star 关注后续进展，也可以看看独立 CLI/MCP 记忆引擎 [brain-recall](https://github.com/0xTaoZ/brain-recall)，或到 [GitHub Issues](https://github.com/0xTaoZ/onebrain-rooms/issues) 说说你第一个群里发生了什么。

---

<sub>Apache License 2.0。基于 OpenTeams（Apache-2.0）开发，见 NOTICE。</sub>
