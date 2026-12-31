# 构建数据源

在仓库根目录运行以下命令。

```bash
rustup target add wasm32-wasip1
make check
```

各目录的 build.sh 调用同一打包脚本。例如 `./plugins/wasm/netease/build.sh` 只构建网易云音乐。可用 CARGO_TARGET_DIR 和 DIST_DIR 指定输出位置。默认单包输出到对应目录的 dist，全套文件和索引写入 artifacts/source-plugins。打包读取 manifest.json，并通过 Cargo 元数据核对版本。

[宿主接口](../../contracts/plugin-abi-v3.md)使用 WASI 标准输入输出。测试加载生成的 ZIP，对搜索、详情、歌词、扫码授权及异常响应使用本地模拟数据，不访问真实账号。

三个插件共用 [Rust SDK](../../sdk/src/lib.rs) 中的 WASI 入口、HTTP 响应处理和文本解析。构建使用 Rust 自带链接器压缩重定位信息。索引和 SHA256SUMS 只覆盖当前三个版本及索引本身，重新打包时保留已有的版本化 ZIP。

酷狗的查询参数、请求头和签名使用同一个 Unix 秒值。若 WASI 墙钟停在 2022-01-01，插件优先复用歌词搜索响应的 HTTP `Date`，否则向 `gateway.kugou.com` 发送一次无凭据的 HTTPS `HEAD`。该请求计入宿主限速。未获得有效时间时返回上游错误。
