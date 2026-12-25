# WildString 数据源插件

为 [WildString 撒野](https://github.com/qingmuhy744/wildstring) 提供可选的音乐元数据和歌词来源。安装时先按服务端支持的接口版本选包。同一个来源的 v2 和 v3 不能互换。

| 数据源 | Python 宿主 · API v2 | Go / Rust 宿主 · WASM v3 |
| --- | --- | --- |
| QQ 音乐 | 支持 | 暂无 |
| 酷狗音乐 | 支持 | 支持 |
| 网易云音乐 | 支持 | 支持 |

## 安装

1. 在 [Releases](https://github.com/qingmuhy744/wildstring-plugin/releases) 下载对应 ZIP，或下载 [构建任务](https://github.com/qingmuhy744/wildstring-plugin/actions/workflows/plugins.yml) 的 `source-plugins` 附件。使用构建附件时先解开外层归档，保留每个插件的 ZIP。
2. 对照 `SHA256SUMS` 核对文件。在 Web 管理中心打开「服务设置 → 数据源插件」，选择一个 ZIP 导入。升级已有来源时，从该来源的「版本与维护」入口确认升级。
3. 检查配置并手动启用。插件由服务端运行，仅安装来自可信来源的包。运行 Python 版酷狗或网易云插件需要 Node 22。运行 WASM 包无需安装 Python、Node 或 Rust。

## 本地开发

独立检出本仓库即可构建。选择要构建的接口版本，不需要同时安装两套工具链。

| 目标 | 依赖 | 命令 |
| --- | --- | --- |
| API v2 | Python 3.12、uv、Node 22.12+、npm | `make test-v2` |
| WASM v3 | Rust、`wasm32-wasip1`、zip、unzip、Node 22.12+（仅测试） | `make test-v3` |
| 全部测试、打包和校验清单 | 两套工具链、Make、sha256sum | `make check build` |

```sh
rustup target add wasm32-wasip1
make check build
(cd artifacts/source-plugins && sha256sum --check SHA256SUMS)
```

产物位于 `artifacts/source-plugins/`。`make audit` 检查锁定的 npm 依赖。`make source-providers-check` 单独核对固定版本的上游源码归档，需要访问对应的上游仓库。测试使用本地夹具与模拟响应，不要求平台账号或真实曲库。

- [API v2 的应用侧契约](https://github.com/qingmuhy744/wildstring/blob/main/docs/architecture/source-plugins.md) 由宿主维护。`sdk/` 是本仓库打包和测试使用的最小接口，安装时由宿主提供 `wildstring.plugin_api`。
- [WASM v3 契约](contracts/plugin-abi-v3.md) 和 [插件构建说明](plugins/wasm/README.md) 说明包格式、调用接口和运行限制。
- [Node 依赖与来源](plugins/node-runtime/README.md) 记录上游版本、许可证和生成方式。更新时一并核对来源、锁文件与 ZIP 内的许可声明。

## 发布

推送主分支和提交 PR 会生成测试过的构建附件。维护者推送 `v*` 标签时，工作流会校验同次构建的安装包并独立创建 GitHub Release。插件版本来自各自的 manifest，与主应用版本分开维护。

## 来源和许可

API v2 从 [WildString 主线](https://github.com/qingmuhy744/wildstring/tree/b588f6b0bcc1d1e9b2eed2f36f263c990bf723b5/plugins) 迁入，WASM v3 从 [Go 实现分支](https://github.com/qingmuhy744/wildstring/tree/c542f963bff6291d0b30f7e3a88680fa4c03be02/plugins/wasm) 迁入。更早的提交历史见原仓库。

感谢 [QQMusicApi](https://github.com/L-1124/QQMusicApi)、[KuGouMusicApi](https://github.com/MakcRe/KuGouMusicApi)、[NeteaseCloudMusicApiEnhanced](https://github.com/NeteaseCloudMusicApiEnhanced/api-enhanced)、[LDDC](https://github.com/chenmozhijin/LDDC) 和 [QQMusicDecoder](https://github.com/WXRIW/QQMusicDecoder) 社区。项目许可见 [LICENSE](LICENSE)，第三方代码保留各自的声明与许可证。
