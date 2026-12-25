# 构建数据源

在仓库根目录运行以下命令。

```bash
rustup target add wasm32-wasip1
make check
```

各目录的 build.sh 调用同一打包脚本。例如 `./plugins/wasm/netease/build.sh` 只构建网易云音乐。可用 CARGO_TARGET_DIR 和 DIST_DIR 指定输出位置。默认单包输出到对应目录的 dist，全套文件和索引写入 artifacts/source-plugins。打包读取 manifest.json，并通过 Cargo 元数据核对版本。

[宿主接口](../../contracts/plugin-abi-v3.md)使用 WASI 标准输入输出。测试加载生成的 ZIP，对搜索、详情、歌词与异常响应使用本地模拟数据。QQ 音乐支持可选的 Cookie，未提供凭据时执行匿名查询。
