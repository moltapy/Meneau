# 自动化协议

当另一个进程需要驱动应用时，使用本地 JSON-RPC 客户端。客户端能看到语义节点和提交结果。开启 Feature 会提供 API，只有显式绑定后才开始监听。

<!-- anchor: transport -->
## 显式绑定私有管道

关闭默认项并开启 `automation`、`ui-testing` 和 `ui-editing` 运行此无窗口测试程序。由父进程使用私有标准输入输出管道启动它。只有显式传入 `--stdio` 才会启动服务。标准输出只用于协议响应。

<!-- example: advanced-rpc; profile: automation -->
```rust
use meneau::automation::{AutomationOptions, AutomationServer, AutomationTransport};
use meneau::{prelude::*, testing::TestSession};

struct Search(Entity<TextFieldModel>);
impl View for Search {
    fn view(&self, _: &Ui<Self>) -> Node {
        text_field(&self.0).key("editor").w_full().h(40.).into_node()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = TestSession::new()?;
    let id = session.open_view(|app| {
        let field = app.new_entity(|cx| TextFieldModel::new("", cx));
        app.new_entity(|_| Search(field))
    })?;
    if std::env::args().nth(1).as_deref() == Some("--stdio") {
        let options = AutomationOptions::new(AutomationTransport::Stdio);
        AutomationServer::bind(options)?.serve(&mut session, id)?;
    }
    Ok(())
}
```

标准输入和输出只要有一端是交互式终端，stdio 传输就会拒绝绑定。IPv4 本机回环使用 `AutomationTransport::Loopback { port: 0 }`。提供 `on_bound`，把所选地址和临时令牌交给可信父进程。每条回环连接的第一条 JSON-RPC 请求都必须调用 `authenticate`，传入 `params.token`。认证失败会关闭连接。参见[父进程管道示例](../../../crates/meneau/examples/automation_fixture.rs)。

> [!WARNING]
> 禁止把凭据放进日志或进程参数。不要向不可信进程暴露私有管道。响应可能包含文档内容和截图。

<!-- anchor: rpc -->
## 先定位，再操作

每行发送一个 UTF-8 对象并等待回复。每条请求含换行在内最多 1 MiB。提供数字或字符串 ID。可先调用 `protocol_info` 协商 `protocol_version`、支持的 `methods`、`host`（`"headless"` 或 `"desktop"`）与 `delivery_phases`；再查语义树（`query_semantic_tree` 同样返回 `protocol_version`），用稳定键或角色加可选名称定位目标。

```json
{"jsonrpc":"2.0","id":1,"method":"query_semantic_tree","params":{}}
```

```json
{"jsonrpc":"2.0","id":2,"method":"find","params":{"key":"editor"}}
```

将返回的 `generation` 带入后续定位参数以拒绝过期目标。用 `click` 聚焦输入框，再用 `type_ime` 插入文本。下面是受控测试中仅用唯一稳定键的基本顺序。

```json
{"jsonrpc":"2.0","id":3,"method":"click","params":{"key":"editor"}}
```

```json
{"jsonrpc":"2.0","id":4,"method":"type_ime","params":{"key":"editor","text":"hello"}}
```

```json
{"jsonrpc":"2.0","id":5,"method":"assert_text","params":{"key":"editor","expected":"hello"}}
```

检查第 3、4 条回复中的 `result.committed` 是否为 `true`，并可查看 `result.delivery` 投递阶段（`"dispatched"`、无头宿主的 `"committed"`，或桌面宿主的 `"unchanged"` / `"presented"`）。第 5 条回复的 `result` 应直接返回 `true`。如果输入框中已有文字，先重启测试程序再重放这组请求。

<!-- anchor: assertions -->
## 验证结果并处理错误

- `scroll` 接收定位参数和由 `x` 或 `y` 指定的非零像素位移。`key_chord` 解析 `chord` 字符串。
- `assert_text` 优先比较值，缺失时比较名称。`assert_frame_report` 比较 `expected` 指定的非空指标子集，包含结构化 `damage`（`{"kind":"none"}`、`{"kind":"full"}` 或 `{"kind":"partial","rects":[...]}`）。`screenshot_png` 在 `result.png` 中返回 base64 编码的 PNG。
- 按 ID 匹配回复。查看 `error.code` 区分多义定位（`-32004`）、过期节点（`-32005`）和断言失败（`-32009`）。界面变化后重查语义树。点击超时后先检查状态再重试，避免重复执行。

完整规则见[协议分发](../../../crates/meneau/src/automation/protocol.rs)和[传输实现](../../../crates/meneau/src/automation/transport.rs)。
