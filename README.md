<p align="center">
  <img src="assets/redis-desk.png" width="96" height="96" alt="RD">
</p>
<h1 align="center">RD</h1>
<p align="center"><strong>简体中文</strong> · <a href="README.en.md" lang="en">English</a></p>
<p align="center"><strong>用 Rust 和 GPUI 构建的 Redis 桌面客户端</strong></p>
<p align="center">
  <a href="https://github.com/ideal-jun/RD/releases/latest">下载最新版</a> ·
  <a href="docs/guide.md">使用手册</a> ·
  <a href="docs/redis-learning.md">学习中心</a> ·
  <a href="https://github.com/ideal-jun/RD/issues">反馈问题</a> ·
  <a href="LICENSE">MIT</a>
</p>

在同一个窗口里查找 Key、编辑数据、调试消息和查看实例状态。切换连接或 DB 时，各自的标签页、搜索条件和草稿独立保留。没有 Redis 实例也能打开学习中心，直接练习命令。

RD 默认使用简体中文。点击首页右上角或工作区左下角的齿轮图标，在 **设置 → 界面语言** 中切换语言，重启后保留选择。

**RD 兼容 Redis 5.0 及以上版本。** 监控页显示节点版本，点击版本号可查看命令支持情况。旧版的复制、过期时间和恢复能力见[兼容性说明](docs/guide.md#redis-兼容性)。

![RD 数据工作区，左侧按目录浏览 Key，右侧查看和编辑 Hash 字段](docs/screenshots/editor.jpg)

## 下载 v1.3.0

从 v1.2.1 或更早版本升级，请先手动安装 v1.3.0。此后可从 **设置 → 软件更新** 检查并下载新版本。Windows 安装版支持一键重启更新。

| 平台 | 架构 | 下载 | 使用方式 |
| --- | --- | --- | --- |
| macOS | Apple Silicon | [DMG](https://github.com/ideal-jun/RD/releases/download/v1.3.0/RD-v1.3.0-macos-arm64.dmg) | 将 RD 拖入「应用程序」 |
| macOS | Intel | [DMG](https://github.com/ideal-jun/RD/releases/download/v1.3.0/RD-v1.3.0-macos-x86_64.dmg) | 将 RD 拖入「应用程序」 |
| Windows | x64 | [安装程序](https://github.com/ideal-jun/RD/releases/download/v1.3.0/RD-v1.3.0-windows-x86_64-setup.exe) · [便携 ZIP](https://github.com/ideal-jun/RD/releases/download/v1.3.0/RD-v1.3.0-windows-x86_64.zip) | 安装时默认创建桌面快捷方式，也可解压便携包后打开 `RD.exe` |
| Linux | x64 | [DEB](https://github.com/ideal-jun/RD/releases/download/v1.3.0/RD-v1.3.0-linux-x86_64.deb) | 在下载目录运行 `sudo apt install ./RD-v1.3.0-linux-x86_64.deb` |

[发布说明](https://github.com/ideal-jun/RD/releases/tag/v1.3.0) · [SHA-256 校验清单](https://github.com/ideal-jun/RD/releases/download/v1.3.0/SHA256SUMS) · [v1.0.0 平台验收记录](docs/release-v1.md)

macOS 发布版使用 Developer ID 签名并通过 Apple 公证。Windows 版未签名。系统可能提示无法验证发布者。Linux 版在 Ubuntu 24.04 上测试。

## 第一次使用

- **连接自己的 Redis**　在首页新建连接，填写地址和认证信息。支持单实例、Sentinel 和 Cluster，以及 TLS 和 SSH 隧道。生产连接默认只读，写入前需要临时解锁。
- **试用示例数据**　从源码运行下方的演示脚本。搜索 `order:*`，打开订单数据，再切到另一个 DB 查看同名 Key。
- **离线练习**　按 F1 打开学习中心。依次输入 `SET hello RD` 和 `GET hello`，每条命令按回车执行。练习数据与真实连接隔离。

## 功能截图

点击图片可以查看原图。所有截图均来自隔离的本地演示环境。

| 实时监控 | 大 Key 检测 |
| --- | --- |
| [![实时内存、客户端数和命令速率曲线](docs/screenshots/monitor.jpg)](docs/screenshots/monitor.jpg) | [![按内存占用与元素数量筛选大 Key](docs/screenshots/keys.jpg)](docs/screenshots/keys.jpg) |
| **内存分析** | **离线学习中心** |
| [![按数据类型查看内存分布](docs/screenshots/memory.jpg)](docs/screenshots/memory.jpg) | [![左侧命令目录、右侧说明与交互式练习终端](docs/screenshots/learn.jpg)](docs/screenshots/learn.jpg) |

### 数据编辑与保护

- 浏览 String、Hash、List、Set、ZSet、Stream 和 RedisJSON。按目录或平铺展示 Key，支持 TTL 筛选、批量粘贴、查找替换、导入导出和跨实例复制。
- 保存时检查并发修改。Key 已过期或被删除时保留草稿，由你决定是否重建。
- 在操作记录里核对写入结果。符合条件的操作可以从内存快照恢复，恢复前再次核对内容与过期时间。快照有时间和大小限制，重要数据请单独备份。

### 命令与消息调试

控制台支持 Tab 补全和历史记录。消息页可发布、订阅频道和匹配模式。打开 Stream 可以检查消费组、消费者和待确认消息。排查响应变慢时，可以结合慢查询、客户端列表和大 Key 检测缩小范围。

## 从源码运行

安装 Rust 稳定版和对应平台的构建工具。macOS 需要 Xcode 和 CMake，Windows 需要 MSVC 与 Windows SDK，Linux 系统依赖见[构建工作流](.github/workflows/desktop.yml)。

```sh
git clone https://github.com/ideal-jun/RD.git
cd RD
cargo run --locked
```

如果本机已有 Python 3、`redis-server` 和 `redis-cli`，可单独运行演示模式。脚本在随机本机端口启动临时 Redis，窗口关闭后自动清理。

```sh
python3 tests/demo.py --workspace --ops
```

## 开发与发布

[使用与开发手册](docs/guide.md) · [自动构建与发布](docs/publishing.md) · [MIT 许可证](LICENSE)

提交问题时请附上 RD 版本、操作系统和复现步骤。请先移除连接凭据、业务数据和私有地址。
