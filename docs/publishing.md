# 发布 RD

[桌面构建工作流](../.github/workflows/desktop.yml) 在拉取请求和手动执行时运行检查并上传临时构建产物。只有推送形如 `v1.2.3` 的标签才会进入发布任务。发布任务使用仓库自带的 `GITHUB_TOKEN`，只有该任务获得写入权限。

## 发布前

1. 同步根目录 `Cargo.toml` 的工作区版本、`packaging/macos/Info.plist` 的短版本和 `packaging/windows/installer.iss` 的 AppVersion。递增 Mac 构建号，更新并提交 Cargo.lock。
2. 同步更新 `README.md` 和 `README.en.md` 的版本、下载链接和验收说明。可选的发布说明放在 `docs/releases/v1.2.3.md`，未提供时 GitHub 自动生成变更记录。
3. 在 Actions 中手动运行 Desktop checks and packages，检查各平台结果。Windows 托管任务验证原生编译、安装、覆盖安装、文件一致性与卸载。它使用 `-Offline`，不验证窗口与真实 Redis 的交互。完整测试请在有 Redis 工具的干净 Windows 桌面上运行 `./packaging/windows/package.ps1 -VerifyInstall`。
4. 确认当前提交已推送到主分支，并且没有相同的标签或 Release。下面以将来的版本为例。

```sh
git tag -a v1.2.3 -m "RD v1.2.3"
git push origin v1.2.3
```

## 发布检查

四个构建任务分别生成两种架构的 DMG、一个 DEB、Windows 安装程序与便携 ZIP。工作流等待所有任务通过，校验标签与工作区版本完全相同，检查五个文件的名称和非空状态，再生成并验证 `SHA256SUMS`，最后创建 GitHub Release。工作流不会覆盖已发布的版本。

网络等临时故障可在 Actions 中重试失败任务。若上传中断，先检查是否遗留同名草稿，核验已有文件后补齐缺失项。不要为修复源码重新指向已发布的标签，应递增版本。

## 在本机检查文件

原始打包脚本的输出文件名供本地验收使用。将同一版本的构建产物放入 `dist/` 后，可通过以下命令生成与发布流程一致的文件名。输出目录为 `dist/v版本号/`。

```sh
python3 packaging/release.py macos-arm64
python3 packaging/release.py macos-x86_64
python3 packaging/release.py linux-x86_64
python3 packaging/release.py windows-x86_64
python3 packaging/release.py verify
```

在下载目录执行 `shasum -a 256 文件名`，Linux 上使用 `sha256sum 文件名`，Windows PowerShell 使用 `Get-FileHash 文件名 -Algorithm SHA256`。对照发布页的校验清单，确认对应文件的摘要一致。
