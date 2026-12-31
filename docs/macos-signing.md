# RD 的 macOS 发布签名

在 GitHub 的 [macos-signing 环境](https://github.com/ideal-jun/RD/settings/environments) 中配置以下 Secrets。环境仅允许 main 分支和 v*.*.* 标签。限制可创建版本标签的人员，签名前核对提交和工作流。

| Secret | 内容 |
| --- | --- |
| MAC_CERT_P12_BASE64 | 从钥匙串导出的单个 Developer ID Application 证书和私钥，使用带密码的 PKCS#12，单行 Base64 |
| MAC_CERT_PASSWORD | 该文件的导出密码 |
| ASC_KEY_BASE64 | App Store Connect 团队 API 密钥 .p8，单行 Base64 |
| ASC_KEY_ID | 对应的 Key ID |
| ASC_ISSUER_ID | 同一团队的 Issuer ID |

证书和 API 密钥须属于同一开发者团队。Apple Development 证书不能用于此流程。凭据保存在仓库外，避免写入聊天、日志或命令历史。已登录 GitHub CLI 时可用以下命令配置。

```bash
base64 -i /path/to/identity.p12 | gh secret set MAC_CERT_P12_BASE64 --env macos-signing
gh secret set MAC_CERT_PASSWORD --env macos-signing
base64 -i /path/to/AuthKey.p8 | gh secret set ASC_KEY_BASE64 --env macos-signing
gh secret set ASC_KEY_ID --env macos-signing
gh secret set ASC_ISSUER_ID --env macos-signing
```

在 Desktop checks and packages 中选择 main，勾选 sign_macos 手动运行。检查两个架构的公证结果均为 Accepted，票据装订和 Gatekeeper 校验通过。此次运行仅上传构建产物。普通手动运行及 PR 继续使用临时签名。

新版本标签强制执行签名。构建和冒烟测试通过后，独立任务对 RD.app 启用 Hardened Runtime 并加时间戳签名，再签名和公证 DMG。仅装订后的 DMG 进入发布校验和清单。任一架构失败都会阻止自动发布。公证超时后先用提交 ID 核实 Apple 处理状态，再重跑失败任务。

[Apple 公证文档](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)
