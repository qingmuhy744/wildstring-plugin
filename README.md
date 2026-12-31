# WildString 数据源插件

面向 [WildString](https://github.com/qingmuhy744/wildstring) Go 服务端的独立 WASM 插件。每个 ZIP 只含 manifest.json 与 plugin.wasm。安装和运行插件不需要 Python、Node 或 Rust。

## 安装

在 [Releases](https://github.com/qingmuhy744/wildstring-plugin/releases) 选择带 `-api3-` 的 ZIP，校验 SHA256SUMS 后在管理中心的数据源页面导入并启用。迁移过来的旧插件需要先确认升级，再检查配置并重新启用。旧版 Python 服务端请下载 [v0.1.0 中的 v2 包](https://github.com/qingmuhy744/wildstring-plugin/releases/tag/v0.1.0)。此后不再构建或维护 Python 插件。

| 音源 | 标识 | 能力 |
| --- | --- | --- |
| 网易云音乐 | netease | 曲目搜索、元数据与歌词 |
| 酷狗音乐 | kugou | 曲目搜索、元数据与歌词 |
| QQ 音乐 | qqmusic | 曲目搜索、元数据与可读歌词，不解密受保护的 QRC |

三个音源均支持可选的手机扫码登录。在支持 `qr_login` 的宿主中，使用网易云音乐、酷狗音乐或手机 QQ 扫码并确认。确认后由宿主保存该音源的 Cookie。也可以手动填写 Cookie。

服务端根据 [ABI 契约](contracts/plugin-abi-v3.md) 检查网络目标和资源用量。可用性受上游接口、地区限制与账号权限影响。不要把个人凭据提交到仓库。

## 版本和发布

- 合集标签采用日期（如 `v2026.12.26`），与服务端独立。一天内的补发在日期后追加批次号。旧标签和历史附件保持不变。
- `api_version` 决定宿主兼容性。各音源按自己的 SemVer 独立升级，三个音源从 0.1.0 开始独立计数。仅首批网易云和酷狗曾将协议代数写入包版本，3.0.0 对应本次重编号前的版本。包名为 `wildstring-<id>-api<api_version>-<version>.zip`。
- `manifest-index.json` 列出每个文件的协议、运行时、版本与摘要。发布前确认测试通过，推送带 v 前缀的标签触发构建和发布。

## 开发

安装 Rust 与 wasm32-wasip1、Node 22、zip 和 unzip，运行 `make check`。测试使用合成数据和模拟网络。构建与打包说明见 [WASM 目录](plugins/wasm/README.md)。
