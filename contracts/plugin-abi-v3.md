# 数据源插件 ABI v3

适用于 Go（`wazero`）与 Rust（`wasmi`）后端。运行时不依赖 Python 或 Node。API v2 的 Python ZIP 插件返回 `422 python_plugin_runtime_removed`。

## 包结构

ZIP 根目录包含 `manifest.json` 和入口文件。

```json
{
  "id": "netease",
  "name": "网易云音乐",
  "version": "0.1.1",
  "api_version": 3,
  "runtime": "wasm",
  "entrypoint": "plugin.wasm",
  "capabilities": ["metadata", "lyrics", "qr_login"],
  "network": { "allow_hosts": ["music.163.com", "interface.music.163.com"] },
  "request_pacing": true,
  "settings": [{ "key": "cookie", "label": "Cookie", "type": "secret", "required": false }]
}
```

- `runtime` 只能是 `wasm` 或 `native`。`native` 的入口是包内的 Linux x86_64 或 aarch64 可执行文件。
- `network.allow_hosts` 列出插件允许访问的主机名，必须精确匹配，不支持通配符。列表为空时插件不能联网。

## 调用约定

每次调用都新建一个实例。宿主把请求 JSON 写入 stdin，插件把结果 JSON 写入 stdout，然后退出。

请求：

```json
{ "method": "search", "value": "林声 北京", "config": {}, "secrets": {} }
```

响应二选一，stdout 最大 2 MiB：

```json
{ "value": [] }
{ "error": "source_plugin_rate_limited" }
```

| `method` | `value` 输入 | 返回 `value` |
| --- | --- | --- |
| `search` | 查询字符串 | 候选列表：`{ "id", "title", "artists": [], "album", "duration_ms", "release_id", "source_url" }` |
| `metadata` | `{ "candidates": [候选], "include_release": bool }` | 列表：候选字段，加上 `"fields": { "title", "artists", "album", "release_date"?, "track_number"?, "disc_number"? }`、`"cover_url"`、`"raw"` |
| `lyrics` | `search` 返回的单个候选 | `{ "format": "lrc" \| "yrc" \| "krc" \| "qrc", "original", "translation", "romanization" }`，或 `null` |
| `auth_qr_start` | `null` | 二维码、临时会话、有效秒数和扫码提示 |
| `auth_qr_poll` | `{ "session": { ... } }` | 当前授权状态，成功时携带 `secrets.cookie` |
| `ping` | `null` | `"pong"` |

本仓库的三个音源每次搜索最多返回 8 条候选。封面使用 HTTPS。Go 宿主单独抓取封面，插件的 `network.allow_hosts` 只约束通过 `http_fetch` 发起的请求。

`format` 描述原词。LRC 使用行时间，YRC 和可读 QRC 使用绝对词时间，KRC 使用相对于行首的词时间。译文和罗马音使用 LRC，缺失时为空字符串。插件把 `[offset:毫秒]` 应用到时间戳，正值提前，早于零的时间归零，宿主无需重复应用。

宿主只放行 `^source_plugin_[a-z_]+$` 和 `lyric_scan_paused` 两类错误码，其余一律归为 `source_plugin_worker_failed`。

上游无匹配时搜索返回 `[]`，没有可读歌词时返回 `null`。HTTP 或业务限流返回 `source_plugin_rate_limited`，登录失效返回 `source_plugin_auth_failed`，风控拦截和临时故障返回 `source_plugin_upstream_error`，无效 JSON 或缺少必要响应字段返回 `source_plugin_invalid_response`。宿主可据此区分失败和无匹配。

## 手机扫码登录

插件在 `capabilities` 中声明 `qr_login`，并保留 `cookie` 类型为 `secret` 的手动配置项。两种方法均使用上文的 `value` 或 `error` 响应结构。扫码登录不携带已保存的账号 Cookie。

`auth_qr_start` 返回的 `value` 示例如下。

```json
{
  "qr_url": "https://music.163.com/login?codekey=example",
  "session": { "unikey": "example" },
  "expires_in": 180,
  "hint": "请打开网易云音乐手机 App 扫码确认登录"
}
```

网易云、酷狗提供 `qr_url`，由宿主编码为二维码。QQ 音乐提供 `qr_image_data_url`，值为 `data:image/png;base64,...`。宿主向用户展示二维码、有效期和提示，服务端暂存不透明的 `session` 对象。每次调用 `auth_qr_poll` 时传入 `{"session": ...}`，如果返回新的 `session` 则替换原值，否则沿用原会话。

| `status` | 含义 | 宿主操作 |
| --- | --- | --- |
| `waiting` | 等待扫码 | 保留会话 |
| `scanned` | 已扫码，等待手机确认 | 保留会话 |
| `authorized` | 已确认并取得凭据 | 保存 `secrets.cookie`，可展示 `account`，结束会话 |
| `expired` | 二维码失效 | 结束会话，重新登录需申请新码 |

授权成功时的 `value` 示例如下。其他状态不返回 `secrets`。仅服务端处理会话和密钥，不将这些值写入日志或回传到浏览器。

```json
{ "status": "authorized", "secrets": { "cookie": "token=example; userid=123" }, "account": "示例用户" }
```

## WASM 宿主导入

WASM 模块的目标是 `wasm32-wasip1`。宿主只提供 WASI stdin、stdout 和 stderr，不挂载文件系统，也不提供 socket。网络请求只能通过下面的导入函数完成：

```text
(import "wildstring" "http_fetch" (func (param i32 i32 i32 i32) (result i32)))
;; http_fetch(req_ptr, req_len, out_ptr_ptr, out_len_ptr) -> status
```

插件必须导出 `ws_alloc(len: i32) -> i32`，宿主用它在插件内存中分配响应缓冲区。

请求 JSON：

```json
{ "method": "GET", "url": "https://music.163.com/api/search/get", "headers": { "Referer": "https://music.163.com" }, "body_base64": "" }
```

`method` 支持 GET、POST 和 HEAD。可选布尔字段 `"no_redirect": true` 表示只发出当前请求，将 302 等跳转响应原样交给插件。省略或为 false 时沿用宿主的自动跳转规则。插件发起的下一次请求仍受 HTTPS、目标主机和次数限制。

响应 JSON：宿主先调用 `ws_alloc` 拿到缓冲区，写入响应，再把指针和长度写进 `out_ptr_ptr` 和 `out_len_ptr`。

```json
{ "status": 200, "headers": { "content-type": "application/json" }, "body_base64": "..." }
```

响应头名称使用小写。跳转目标保存在 `headers["location"]`。多个 Set-Cookie 响应头由 `headers["set-cookie-lines"]` 按原顺序以换行符 `\n` 连接，每行仅首个键值对是 Cookie。旧宿主仅提供以 `"; "` 连接的 `headers["set-cookie"]`，插件在缺少分行版本时兼容该字段。

返回值：

| 值 | 含义 |
| --- | --- |
| `0` | 成功（包括 HTTP 4xx 和 5xx，状态码在响应 JSON 里） |
| `-1` | 请求 JSON 无效 |
| `-2` | 主机不在 `allow_hosts` 中，或不是 `https` |
| `-3` | 网络错误或超时 |
| `-4` | 响应超过 4 MiB |
| `-5` | 触发宿主限速 |

## 宿主限制

| 项 | 限制 |
| --- | --- |
| 内存 | 每个实例最多 16 MiB（256 页） |
| 单次调用总时长 | 50 秒，计入网络等待 |
| 单次 `http_fetch` | 超时 15 秒，最多跟随 3 次重定向，每次重定向都重新检查 `allow_hosts` |
| 每次调用的 `http_fetch` 次数 | 最多 16 次 |
| 请求节奏 | 与 v2 相同：`request_pacing` 为 true 时，同一插件请求之间至少间隔 800 毫秒，扫描任务可调大间隔 |
| 代理 | 宿主按服务器的 `proxy_mode` 发起请求，插件不能自行指定代理 |
| 原生二进制 | 清空环境变量，工作目录设为插件私有状态目录，stdout 最大 2 MiB，超时规则同上；网络不由 `allow_hosts` 限制，只建议安装可信的二进制 |

## 参考插件

`plugins/wasm/netease/` 是用 Rust 编写、编译到 `wasm32-wasip1` 的网易云参考实现，Go 与 Rust 宿主都用它来验收。
