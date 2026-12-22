# Automation Protocol

Use a local JSON-RPC client when another process must drive your application. The client sees semantic nodes and committed results. A feature enables the API. Listening requires explicit binding.

<!-- anchor: transport -->
## Bind private pipes deliberately

Disable defaults and enable `automation`, `ui-testing` and `ui-editing` for this headless fixture. Start it as a child with private stdin and stdout pipes. Only the explicit `--stdio` argument starts the server. Reserve stdout for protocol responses.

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

The stdio transport rejects an interactive terminal on either input or output. For IPv4 localhost use `AutomationTransport::Loopback { port: 0 }`. Supply `on_bound` to hand the chosen address and ephemeral token to a trusted parent. The first JSON-RPC request on each loopback connection must call `authenticate` with `params.token`. Failed authentication closes the connection. See the [parent-pipe fixture](../../../crates/meneau/examples/automation_fixture.rs).

> [!WARNING]
> Keep credentials out of logs and process arguments. Never expose the private pipe to untrusted peers. Responses can contain document text and screenshots.

<!-- anchor: rpc -->
## Locate before acting

Send one UTF-8 object per line and wait for its reply. Keep each request within 1 MiB including the newline. Include a numeric or string ID. Call `protocol_info` to negotiate `protocol_version`, supported `methods`, `host` (`"headless"` or `"desktop"`), and `delivery_phases`. Then query the semantic tree (`query_semantic_tree` also returns `protocol_version`) and locate targets by a stable key or a role with an optional name.

```json
{"jsonrpc":"2.0","id":1,"method":"query_semantic_tree","params":{}}
```

```json
{"jsonrpc":"2.0","id":2,"method":"find","params":{"key":"editor"}}
```

Include the returned `generation` in subsequent locator parameters to reject stale targets. Focus the field with `click` and insert text with `type_ime`. This example uses a unique stable key in a controlled fixture.

```json
{"jsonrpc":"2.0","id":3,"method":"click","params":{"key":"editor"}}
```

```json
{"jsonrpc":"2.0","id":4,"method":"type_ime","params":{"key":"editor","text":"hello"}}
```

```json
{"jsonrpc":"2.0","id":5,"method":"assert_text","params":{"key":"editor","expected":"hello"}}
```

Check that replies 3 and 4 have `result.committed` set to `true` and inspect `result.delivery` (`"dispatched"`, `"committed"` on headless hosts, or `"unchanged"` / `"presented"` on desktop hosts). Reply 5 should return `true` directly in `result`. If the field already contained text, restart the fixture before replaying the sequence.

<!-- anchor: assertions -->
## Assert results and recover from errors

- `scroll` takes a locator and nonzero pixel motion via `x` or `y`. `key_chord` parses a `chord` string.
- `assert_text` compares value first, falling back to name. `assert_frame_report` compares a nonempty `expected` subset of counters, including structured `damage` (`{"kind":"none"}`, `{"kind":"full"}`, or `{"kind":"partial","rects":[...]}`). `screenshot_png` returns a base64 PNG in `result.png`.
- Match replies by ID. Inspect `error.code` for ambiguity (`-32004`), stale nodes (`-32005`) or failed assertions (`-32009`). Re-query the tree after changes. Check state before retrying a timed-out click to avoid duplicate side effects.

See the [protocol dispatcher](../../../crates/meneau/src/automation/protocol.rs) and [transport implementation](../../../crates/meneau/src/automation/transport.rs) for the exact boundaries.
