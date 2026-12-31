# RD 1.0.0 发布验收

本次在 Intel Mac 上完成本机测试，并在本机临时虚拟机中进行跨平台验证。交付文件放在 `dist/`，校验清单为 `SHA256SUMS`。测试只向隔离的临时 Redis 写入样例。

## 发布前瘦身

四个包合计从 76.70 MiB 降至 37.58 MiB，减少 51.0%。下表采用 MiB，降幅按原始字节计算。可执行文件按解包后的文件计量，不代表运行内存。

| 平台 | 包体积变化 | 包降幅 | 主程序体积变化 | 主程序降幅 |
| --- | ---: | ---: | ---: | ---: |
| Windows x64 ZIP | 26.45 → 9.66 | 63.5% | 89.60 → 24.35 | 72.8% |
| macOS Intel DMG | 16.75 → 9.23 | 44.9% | 38.70 → 25.26 | 34.7% |
| macOS arm64 DMG | 16.33 → 8.33 | 49.0% | 41.26 → 25.26 | 38.8% |
| Linux amd64 DEB | 17.17 → 10.37 | 39.6% | 77.93 → 40.73 | 47.7% |

四个架构均使用 Rust release 的 `opt-level = "s"`、ThinLTO 和 `strip = "symbols"`。保留异常展开和完整功能。移除了桌面层未使用的直接依赖声明，会话层保留 async-channel。DMG 使用 ULMO，DEB 使用 XZ，ZIP 保留标准 Deflate 并提高到第 9 级。包体积变化包含编译和压缩两方面收益。

Mac 构建号已升至 24。Intel 版用构建 23 的隔离配置升级，验证偏好保留、SQLite 完整性、连接、DB 2 选库、扫描、读取类型和断线重连。Mac 工作区 114 项测试及 RedisJSON 和 SSH 测试通过。arm64 只读挂载并验证架构、签名、图标和版本。Linux 客户端与会话层 32 项测试通过。新版 DEB 在 Ubuntu 虚拟机完成安装、X11 与 Wayland 启动、读取与重连、同版重装和卸载。Windows 复用原版 GPUI 的 16 个已编译着色器，逐项核对内容、10 种规格图标、PE 架构和 ZIP 解压一致性，COFF 符号数量为零。未在 Windows 或 Apple Silicon 上运行新版。

### 构建 24 在 Intel Mac 上的核心功能复测

- 打包版同时连接八个 DB，强制断开 DB 2 后自动重连并重新扫描。随后连续检查 60 秒，各库样本值均符合预期，进程 RSS 起始 66,904 KiB、峰值 67,196 KiB、结束 66,924 KiB。
- 直接运行 `dist/RD.app`，在临时 Redis 中用控制台 Tab 补全 SELECT 切库。DB 0 的搜索条件和中文草稿在切回后保留。保存后用 redis-cli 核对两库的同名 Key，再通过操作记录核对并恢复，DB 0 回到 CNY，DB 1 始终为 USD。
- 单独断开 DB 0 的客户端连接，确认新连接回到原库，未保存草稿仍在编辑器中，服务端值保持 CNY。大 Key 检测检查 18 个 Key，命中 2 MiB 的字符串和 12,000 项的列表。
- `cargo test --release --locked --workspace -- --include-ignored` 的日志合计 114 项通过，含网络测试子进程。另用 release 测试程序运行 RedisJSON 和 SSH，两项均通过。
- `python3 tests/performance.py` 使用百万个字符串 Key、十万项 Hash 和十万项 List，每项采样 200 次。精确查找、筛选分页、Hash 分页、List 分页、八库读取的 P95 分别为 0.112、1.298、0.325、0.298 和 0.511 毫秒。数据来自本机客户端基准，不含桌面渲染时间。

## 瘦身前的安装包与验证范围

| 系统 | 文件 | 本次验证 |
| --- | --- | --- |
| macOS 15.8.1 Intel | `RD.app`、`RD-x86_64.dmg` | 构建号 23。镜像校验、只读挂载、应用一致性、图标和临时签名通过。用 v0.11.0 建立隔离配置，替换为 v1.0.0 后偏好及 SQLite 完整性检查通过。已验证启动、断线重连和编辑保存。 |
| macOS Apple Silicon | `RD-arm64.dmg` | 从 Intel Mac 交叉编译。只读挂载后核对 Mach-O arm64、动态链接库、签名、图标、版本和镜像校验。未在 Apple Silicon 上运行。 |
| Ubuntu 24.04.5 amd64 | `RD-amd64.deb` | 本地虚拟机原生构建，要求 glibc ≥ 2.39。全新安装、从 v0.11.0 升级保留偏好、SQLite 完整性、同版重装和卸载通过。核对二进制、动态依赖、桌面入口和两种图标。Xvfb 提供 X11，嵌套 Weston 提供 Wayland。两者都验证了启动、DB 2 选库、读取类型、断线重连及重新扫描。 |
| Windows x64 | `RD-windows-x86_64.zip` | 从 Linux 交叉编译，内含单个 `RD.exe`。验证 PE32+ GUI、导入表、10 种规格的图标、16 个着色器与解压一致性。Wine 9 启动测试失败。未在 Windows 上运行，未生成 Inno Setup 安装包。 |

Mac 桌面读写测试使用同一发布二进制的隔离副本。在 DB 2 打开 `hello`，将 `before-edit` 改为 `verified-rd-1`，用 ⌘S 保存后刷新。独立 redis-cli 核对新值，DB 0 的同名 Key 仍为 `do-not-change`。

Linux 在 Redis 7.0.15 上通过客户端与会话层 28 项测试及 4 次网络子测试。核心写入、冲突与恢复由这组集成测试验证。虚拟显示环境使用软件渲染，日志有无硬件加速的提示。未逐项验证物理显卡、输入法、剪贴板或真实桌面上的编辑操作。

Intel Mac 和性能对照使用常规 release 构建。为控制本机并行构建的资源开销，arm64、Linux 和 Windows 验收包使用 `CARGO_PROFILE_RELEASE_OPT_LEVEL=1`。Windows 目标为 `x86_64-pc-windows-gnu`。在临时源码副本中调整 GPUI 的构建步骤，使用 D3DCompileFromFile 编译相同的 HLSL 入口，通过 windres 链入应用图标。项目依赖和原生 Windows 工作流仍使用上游构建步骤。仅在临时构建与测试环境中使用了本机 Windows 系统库，ZIP 未包含系统 DLL。

## 本地构建时的未验证项

- Windows 便携包仅供测试。Wine 9 最初缺少 ICU，补充测试运行库后，内置 DirectWrite 无法提供 GPUI 需要的字体集合接口。改用本机 DirectWrite 后，Wine 未实现 `NtAlpcConnectPort`，启动仍未通过。需用原生 Windows 验证便携版、MSVC 构建、安装、旧版升级、连接、读写、断线重连和卸载。
- Apple Silicon 需实机启动并验证编辑和升级。Linux 需补实体桌面交互。各平台仍需验证真实系统凭据跨版本保留、持续高负载和多日运行。
- Mac 使用本地临时签名，未做 Developer ID 签名和 Apple 公证。Windows 未签名。以上数据记录本地构建。托管构建见 [GitHub Actions](https://github.com/ideal-jun/RD/actions/workflows/desktop.yml)，下载与校验以 [GitHub Release](https://github.com/ideal-jun/RD/releases/tag/v1.0.0) 为准。

## 瘦身前的性能

使用 macOS 15.8.1 x86_64、Rust 1.100.0、Redis 8.10.1 和本地回环网络。每个版本运行两轮，顺序为 v0.11、v1.0、v1.0、v0.11。四轮共用同一个实例和数据集，每轮预热 10 次，采样 200 次。

下表每个单元格为单轮中位数 / P95，单位为微秒。最后一列按两个版本各自两轮中位数的平均值计算。测量范围为 Redis 客户端调用，未计入 GPUI 布局和绘制时间。

| 操作 | v0.11 第一轮 | v1.0 第一轮 | v1.0 第二轮 | v0.11 第二轮 | 中位耗时降幅 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 精确定位单个 Key | 148 / 231 | 135 / 207 | 133 / 248 | 165 / 325 | 14% |
| 按类型和永久有效条件筛选一页 | 2458 / 3217 | 1994 / 2503 | 1959 / 2639 | 2654 / 4179 | 23% |
| Hash 翻页 | 582 / 881 | 401 / 606 | 413 / 651 | 651 / 1135 | 34% |
| List 翻页 | 520 / 807 | 331 / 484 | 350 / 549 | 565 / 1012 | 37% |
| 8 个连接并发读同名 Key，等全部返回 | 655 / 1120 | 586 / 865 | 607 / 1122 | 812 / 1417 | 19% |

DB 0 包含 100 万个 `order:*` 字符串、10 万字段的 Hash 和 10 万元素的 List。DB 1 至 8 的同名 Key 分别写入对应库号，用于逐次核对读取结果。精确查询和并发读取的尾延迟有波动，尤其在同时编译时。这组数值只反映本机样本。

- 筛选页将每批 Key 的类型和所需的 TTL 放在同一条流水线，每批最多 512 个 Key。未启用过期筛选时不查询 TTL。
- Hash、Set、List 和有序集合将本页首批内容和总数一起读取。缺少计数权限时仍可查看内容。缺少必需的筛选或读取权限时会报告错误。
- 减少单实例路由、Key 和二进制预览的临时分配。按节点并发获取集群健康状态和监控信息。

## 瘦身前的稳定性

- 格式检查和 Clippy 零警告检查通过。Mac 工作区测试通过 110 项，另有 Cluster 路由、Cluster 切主、Sentinel 切主、双向 TLS 共 4 次网络子测试。RedisJSON 和 SSH 私钥连接两项可选测试另行通过。
- 3 主 1 从的 Cluster 切主后，原主节点仍能响应 PING。客户端现在同时检查 ROLE，发现降级后由会话重新发现主节点。实测重新连接后可核对切主前的快照，恢复原值，并拒绝再次恢复。账号不允许 ROLE 时仍可浏览，此时仅靠 PING 无法识别存活节点的降级。
- 隔离测试覆盖断线重连、生产会话重新锁定、提交后丢失回执、禁止自动重放、并发修改、跨库误操作和快照过期。30 分钟快照到期使用模拟时间验证。
- 客户端库连续运行 600 秒，8 个并发连接核对 262,464 次读取，未发现串库。基准进程 RSS 采样峰值为 5,580 KiB。
- 独立启动 Mac 桌面版，DB 0 至 7 分别建立连接并加载各 512 个同名样例。持续监控 600 秒，约每 5 秒核对一次在线连接，结束时抽查每库对应值。共 1,528 次 PING，失败和拒绝均为 0。应用进程 RSS 初始和峰值均为 62,040 KiB，末次 50,124 KiB。测试时另有编译任务运行，系统内存压缩和换页会影响 RSS。此测试未覆盖持续编辑、整夜监控和多日高负载。

## 复测方法

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace -- --include-ignored
cargo build --locked --release -p desk-redis-client --example latency
python3 tests/performance.py --seconds 600
# 传入两个版本的基准程序，可在同一个临时实例复测四轮
python3 tests/performance.py "$OLD" "$NEW" "$NEW" "$OLD"
```

基准脚本需要 Unix 环境、Python 3、Redis 7 及以上版本和 redis-cli。旧版基准使用同一份 `crates/redis_client/examples/latency.rs` 在 v0.11 源码上编译。集成测试另需支持 TLS 的 Redis 和 openssl。可选测试见 [开发说明](guide.md)。

```sh
# macOS 在临时目录中验证已安装副本。提供旧应用路径时追加升级测试
packaging/macos/bundle.sh release dmg
packaging/macos/verify.sh /path/to/previous/RD.app
python3 tests/installed.py dist/RD.app/Contents/MacOS/RD --soak 600
# 已安装对应 Rust 标准库和 Xcode 时，可从 Intel Mac 单独生成 arm64 镜像
packaging/macos/bundle.sh release dmg arm64

# Ubuntu 只在干净的临时机器上进行系统安装和卸载
cargo test --locked --release -p desk-session -p desk-redis-client -- --include-ignored
packaging/linux/package.sh
packaging/linux/verify.sh
packaging/linux/verify.sh /path/to/previous/RD-amd64.deb

# Windows 在已安装 Windows SDK、Inno Setup 6 及 Redis 测试工具的干净环境中运行
./packaging/windows/package.ps1 -VerifyInstall
```

安装验证用真实桌面进程连接本机随机端口的临时 Redis，从服务端核对连接名、DB 编号、SCAN 和 TYPE。断线测试只中断临时实例中 RD 自己的连接，要求出现新连接且重新扫描原库。提供旧版路径的 Mac 和 Linux 验收脚本还将检查偏好保留和 SQLite 完整性。Windows 脚本检查同版本覆盖安装和卸载。

各平台的构建依赖见 [工作流](../.github/workflows/desktop.yml)。打包后可执行 `python3 packaging/checksums.py` 生成文件清单，在 Mac 上用 `(cd dist && shasum -a 256 -c SHA256SUMS)` 复核。
